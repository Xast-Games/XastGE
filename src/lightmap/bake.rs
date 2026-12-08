use std::{
    f32::consts::TAU,
    ops::{Add, Div},
    sync::atomic::{AtomicUsize, Ordering},
};

use glam::{Mat4, UVec2, Vec2, Vec3};
use rapier3d::parry::{
    query::{Ray, RayCast},
    shape::{FeatureId, TriMesh},
};
use rayon::prelude::*;

use crate::{
    mesh::{CUBOID_FACES, Mesh, Vertex},
    render::lighting::{GpuLight, LightmapFace},
    task::TaskContext,
};

use super::{
    layout::{FaceRect, LightmapBox, LightmapLayout, LightmapSettings},
    sky::SkyCapture,
};

pub const SUN_DIFFUSE: f32 = 0.9;

const RAY_OFFSET: f32 = 0.002;
const LAMP_RADIUS: f32 = 0.05;
const REACH: f32 = 10_000.0;
const INVALID_SHARE: f32 = 0.25;
const ALBEDO_LIMIT: f32 = 0.95;
const DENOISE_STEPS: [i32; 4] = [1, 2, 4, 8];
const DENOISE_KERNEL: [f32; 3] = [0.375, 0.25, 0.0625];
const VARIANCE_KERNEL: [f32; 2] = [0.5, 0.25];
const DENOISE_SIGMA: f32 = 4.0;
const DENOISE_EPSILON: f32 = 1e-6;
const LUMINANCE: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SunLight {
    pub direction: Vec3,
    pub radiance: Vec3,
}

impl SunLight {
    pub fn none() -> SunLight {
        SunLight {
            direction: Vec3::Y,
            radiance:  Vec3::ZERO,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Gathered {
    pub radiance: Vec3,
    pub variance: f32,
}

impl Add for Gathered {
    type Output = Gathered;

    fn add(self, other: Gathered) -> Gathered {
        Gathered {
            radiance: self.radiance + other.radiance,
            variance: self.variance + other.variance,
        }
    }
}

impl Div<f32> for Gathered {
    type Output = Gathered;

    fn div(self, count: f32) -> Gathered {
        Gathered {
            radiance: self.radiance / count,
            variance: self.variance / count,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Receiver {
    pub key: String,
    pub matrix: Mat4,
    pub shape: LightmapBox,
}

#[derive(Debug, Clone)]
pub struct Occluder {
    pub mesh: Mesh<Vertex>,
    pub matrix: Mat4,
    pub albedo: Vec3,
}

#[derive(Debug, Clone)]
pub struct BakeScene {
    pub receivers: Vec<Receiver>,
    pub occluders: Vec<Occluder>,
    pub sun: SunLight,
    pub lamps: Vec<GpuLight>,
    pub fingerprint: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Baked {
    pub size: UVec2,
    pub texels: Vec<Vec3>,
    pub keys: Vec<String>,
    pub faces: Vec<LightmapFace>,
    pub fingerprint: u64,
}

#[derive(Debug, Clone, Copy)]
struct Triangle {
    normal: Vec3,
    albedo: Vec3,
}

#[derive(Debug, Clone, Copy)]
struct Hit {
    point: Vec3,
    normal: Vec3,
    albedo: Vec3,
}

enum Trace {
    Sky,
    Back,
    Surface(Hit),
}

pub struct Tracer {
    mesh: Option<TriMesh>,
    triangles: Vec<Triangle>,
    sky: SkyCapture,
    sun: SunLight,
    lamps: Vec<GpuLight>,
}

impl Tracer {
    pub fn new(occluders: &[Occluder], sky: SkyCapture, sun: SunLight, lamps: &[GpuLight]) -> Tracer {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut triangles = Vec::new();
        for occluder in occluders {
            let normals = occluder.matrix.inverse().transpose();
            let base = vertices.len() as u32;
            vertices.extend(occluder.mesh.vertices.iter().map(|vertex| occluder.matrix.transform_point3(vertex.position)));
            for corners in occluder.mesh.indices.chunks_exact(3) {
                let [a, b, c] = [corners[0], corners[1], corners[2]].map(|i| vertices[(base + i) as usize]);
                let mut normal = (b - a).cross(c - a).normalize_or_zero();
                if normal == Vec3::ZERO {
                    continue;
                }
                let shading: Vec3 = corners.iter().map(|&i| occluder.mesh.vertices[i as usize].normal).sum();
                if normal.dot(normals.transform_vector3(shading)) < 0.0 {
                    normal = -normal;
                }
                indices.push([base + corners[0], base + corners[1], base + corners[2]]);
                triangles.push(Triangle {
                    normal,
                    albedo: occluder.albedo.clamp(Vec3::ZERO, Vec3::splat(ALBEDO_LIMIT)),
                });
            }
        }

        Tracer {
            mesh: TriMesh::new(vertices, indices).ok(),
            triangles,
            sky,
            sun,
            lamps: lamps.to_vec(),
        }
    }

    pub fn gather(&self, point: Vec3, normal: Vec3, settings: &LightmapSettings, seed: u32) -> Option<Gathered> {
        let samples = settings.samples.max(1);
        let mut rng = Pcg::new(seed);
        let rotation = Vec2::new(rng.next(), rng.next());
        let origin = point + normal * RAY_OFFSET;

        let mut sum = Vec3::ZERO;
        let mut squares = 0.0;
        let mut back = 0;
        for i in 0..samples {
            let xi = (hammersley(i, samples) + rotation).fract();
            match self.path(origin, cosine_direction(xi, normal), settings.bounces, &mut rng) {
                Some(bounced) => {
                    let radiance = bounced + self.lamps(origin, normal, &mut rng);
                    sum += radiance;
                    squares += radiance.dot(LUMINANCE).powi(2);
                }
                None => back += 1,
            }
        }

        let count = samples as f32;
        if back as f32 > count * INVALID_SHARE {
            return None;
        }
        let mean = sum / count;
        let spread = (squares / count - mean.dot(LUMINANCE).powi(2)).max(0.0);
        Some(Gathered {
            radiance: mean,
            variance: spread / count,
        })
    }

    fn path(&self, origin: Vec3, dir: Vec3, bounces: u32, rng: &mut Pcg) -> Option<Vec3> {
        let mut origin = origin;
        let mut dir = dir;
        let mut through = Vec3::ONE;
        let mut radiance = Vec3::ZERO;
        let mut hits = 0;
        loop {
            match self.trace(origin, dir) {
                Trace::Sky => return Some(radiance + through * self.sky.radiance(dir)),
                Trace::Back => return (hits > 0).then_some(radiance),
                Trace::Surface(hit) => {
                    if hits == bounces {
                        return Some(radiance);
                    }
                    hits += 1;
                    through *= hit.albedo;
                    radiance += through * self.direct(hit.point, hit.normal, rng);
                    origin = hit.point + hit.normal * RAY_OFFSET;
                    dir = cosine_direction(Vec2::new(rng.next(), rng.next()), hit.normal);
                }
            }
        }
    }

    fn trace(&self, origin: Vec3, dir: Vec3) -> Trace {
        let Some(mesh) = &self.mesh else {
            return Trace::Sky;
        };
        let Some(hit) = mesh.cast_local_ray_and_get_normal(&Ray::new(origin, dir), REACH, false) else {
            return Trace::Sky;
        };
        let FeatureId::Face(face) = hit.feature else {
            return Trace::Back;
        };
        let triangle = self.triangles[face as usize % self.triangles.len()];
        if triangle.normal.dot(dir) >= 0.0 {
            return Trace::Back;
        }
        Trace::Surface(Hit {
            point:  origin + dir * hit.time_of_impact,
            normal: triangle.normal,
            albedo: triangle.albedo,
        })
    }

    fn direct(&self, point: Vec3, normal: Vec3, rng: &mut Pcg) -> Vec3 {
        let origin = point + normal * RAY_OFFSET;
        self.sunlight(origin, normal) + self.lamps(origin, normal, rng)
    }

    fn sunlight(&self, origin: Vec3, normal: Vec3) -> Vec3 {
        let cosine = normal.dot(self.sun.direction);
        if cosine <= 0.0 || self.sun.radiance == Vec3::ZERO {
            return Vec3::ZERO;
        }
        if self.blocked(&Ray::new(origin, self.sun.direction), REACH) {
            return Vec3::ZERO;
        }
        self.sun.radiance * cosine
    }

    fn lamps(&self, origin: Vec3, normal: Vec3, rng: &mut Pcg) -> Vec3 {
        let mut total = Vec3::ZERO;
        for lamp in &self.lamps {
            let irradiance = lamp.irradiance(origin, normal);
            if irradiance == Vec3::ZERO {
                continue;
            }
            let offset = lamp.position.truncate() + rng.ball() * LAMP_RADIUS - origin;
            let distance = offset.length();
            if distance > 1e-4 && self.blocked(&Ray::new(origin, offset / distance), distance) {
                continue;
            }
            total += irradiance;
        }
        total
    }

    fn blocked(&self, ray: &Ray, distance: f32) -> bool {
        self.mesh.as_ref().is_some_and(|mesh| mesh.intersects_local_ray(ray, distance))
    }
}

#[derive(Debug, Clone, Copy)]
struct FaceJob {
    owner: usize,
    face: usize,
    rect: FaceRect,
}

pub fn bake(scene: &BakeScene, sky: SkyCapture, settings: &LightmapSettings, ctx: &TaskContext<'_>) -> Result<Baked, String> {
    let shapes: Vec<LightmapBox> = scene.receivers.iter().map(|receiver| receiver.shape).collect();
    let layout = LightmapLayout::pack(&shapes, settings)
        .ok_or_else(|| format!("Lightmap does not fit into {0}x{0}", settings.max_size))?;
    let tracer = Tracer::new(&scene.occluders, sky, scene.sun, &scene.lamps);

    let jobs: Vec<FaceJob> = layout.rects
        .iter()
        .enumerate()
        .flat_map(|(owner, rects)| {
            rects.iter()
                .enumerate()
                .filter_map(move |(face, rect)| rect.map(|rect| FaceJob { owner, face, rect }))
        })
        .collect();
    let total: usize = jobs.iter().map(|job| job.rect.size.element_product() as usize).sum::<usize>().max(1);
    let done = AtomicUsize::new(0);

    let blocks: Vec<Option<Vec<Vec3>>> = jobs
        .par_iter()
        .map(|job| {
            if ctx.is_cancelled() {
                return None;
            }
            let receiver = &scene.receivers[job.owner];
            let [normal, _, _] = CUBOID_FACES[job.face];
            let normal = receiver.matrix.inverse().transpose().transform_vector3(normal).normalize_or(normal);

            let size = job.rect.size;
            let mut texels = Vec::with_capacity(size.element_product() as usize);
            for y in 0..size.y {
                for x in 0..size.x {
                    let texel = UVec2::new(x, y);
                    let point = receiver.matrix.transform_point3(receiver.shape.texel_point(job.face, job.rect, texel));
                    let at = job.rect.origin + texel;
                    texels.push(tracer.gather(point, normal, settings, at.y * layout.size.x + at.x));
                }
            }

            let area = texels.len();
            let finished = done.fetch_add(area, Ordering::Relaxed) + area;
            ctx.report(finished as f32 / total as f32 * 0.99);
            Some(finish_face(size, texels, settings.gutter))
        })
        .collect();

    if ctx.is_cancelled() {
        return Err("Lightmap bake was cancelled".to_owned());
    }

    let mut atlas = vec![Vec3::ZERO; layout.size.element_product() as usize];
    for (job, block) in jobs.iter().zip(blocks) {
        let Some(block) = block else {
            continue;
        };
        let padded = job.rect.size + UVec2::splat(2 * settings.gutter);
        let corner = job.rect.origin - UVec2::splat(settings.gutter);
        for y in 0..padded.y {
            let row = ((corner.y + y) * layout.size.x + corner.x) as usize;
            let source = (y * padded.x) as usize;
            atlas[row..row + padded.x as usize].copy_from_slice(&block[source..source + padded.x as usize]);
        }
    }

    Ok(Baked {
        size:        layout.size,
        texels:      atlas,
        keys:        scene.receivers.iter().map(|receiver| receiver.key.clone()).collect(),
        faces:       layout.faces(&shapes),
        fingerprint: scene.fingerprint,
    })
}

pub fn finish_face(size: UVec2, texels: Vec<Option<Gathered>>, gutter: u32) -> Vec<Vec3> {
    let filled = fill_invalid(size, texels);
    let smooth = denoise(size, filled);

    let padded = size + UVec2::splat(2 * gutter);
    let mut block = Vec::with_capacity(padded.element_product() as usize);
    for y in 0..padded.y {
        for x in 0..padded.x {
            let inner = (UVec2::new(x, y).as_ivec2() - gutter as i32).clamp(glam::IVec2::ZERO, size.as_ivec2() - 1);
            block.push(smooth[(inner.y * size.x as i32 + inner.x) as usize]);
        }
    }
    block
}

pub fn fill_invalid<T>(size: UVec2, texels: Vec<Option<T>>) -> Vec<T>
where
    T: Copy + Default + Add<Output = T> + Div<f32, Output = T>,
{
    let width = size.x as i32;
    let height = size.y as i32;
    let mut current = texels;
    while current.iter().any(Option::is_none) {
        let mut next = current.clone();
        let mut changed = false;
        for y in 0..height {
            for x in 0..width {
                let index = (y * width + x) as usize;
                if current[index].is_some() {
                    continue;
                }
                let mut sum = T::default();
                let mut count = 0;
                for (dx, dy) in NEIGHBOURS {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= width || ny >= height {
                        continue;
                    }
                    if let Some(value) = current[(ny * width + nx) as usize] {
                        sum = sum + value;
                        count += 1;
                    }
                }
                if count > 0 {
                    next[index] = Some(sum / count as f32);
                    changed = true;
                }
            }
        }
        current = next;
        if !changed {
            break;
        }
    }
    current.into_iter().map(Option::unwrap_or_default).collect()
}

const NEIGHBOURS: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];

pub fn denoise(size: UVec2, texels: Vec<Gathered>) -> Vec<Vec3> {
    let width = size.x as i32;
    let height = size.y as i32;
    let inside = |x: i32, y: i32| x >= 0 && y >= 0 && x < width && y < height;
    let index = |x: i32, y: i32| (y * width + x) as usize;

    let mut current = texels;
    for step in DENOISE_STEPS {
        let mut next = current.clone();
        for y in 0..height {
            for x in 0..width {
                let mut spread = 0.0;
                let mut spread_weight = 0.0;
                for dy in -1..=1_i32 {
                    for dx in -1..=1_i32 {
                        if inside(x + dx, y + dy) {
                            let w = VARIANCE_KERNEL[dx.unsigned_abs() as usize] * VARIANCE_KERNEL[dy.unsigned_abs() as usize];
                            spread += current[index(x + dx, y + dy)].variance * w;
                            spread_weight += w;
                        }
                    }
                }
                let tolerance = DENOISE_SIGMA * (spread / spread_weight).sqrt() + DENOISE_EPSILON;

                let level = current[index(x, y)].radiance.dot(LUMINANCE);
                let mut radiance = Vec3::ZERO;
                let mut variance = 0.0;
                let mut weight = 0.0;
                for dy in -2..=2_i32 {
                    for dx in -2..=2_i32 {
                        let (nx, ny) = (x + dx * step, y + dy * step);
                        if !inside(nx, ny) {
                            continue;
                        }
                        let sample = current[index(nx, ny)];
                        let edge = (-(sample.radiance.dot(LUMINANCE) - level).abs() / tolerance).exp();
                        let w = DENOISE_KERNEL[dx.unsigned_abs() as usize] * DENOISE_KERNEL[dy.unsigned_abs() as usize] * edge;
                        radiance += sample.radiance * w;
                        variance += sample.variance * w * w;
                        weight += w;
                    }
                }
                next[index(x, y)] = Gathered {
                    radiance: radiance / weight,
                    variance: variance / (weight * weight),
                };
            }
        }
        current = next;
    }
    current.into_iter().map(|texel| texel.radiance).collect()
}

pub fn hammersley(index: u32, count: u32) -> Vec2 {
    Vec2::new(index as f32 / count as f32, index.reverse_bits() as f32 * 2.328_306_4e-10)
}

pub fn cosine_direction(xi: Vec2, normal: Vec3) -> Vec3 {
    let (tangent, bitangent) = normal.any_orthonormal_pair();
    let radius = xi.x.sqrt();
    let angle = TAU * xi.y;
    (tangent * radius * angle.cos() + bitangent * radius * angle.sin() + normal * (1.0 - xi.x).max(0.0).sqrt()).normalize()
}

struct Pcg(u64);

impl Pcg {
    fn new(seed: u32) -> Pcg {
        let mut rng = Pcg((seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x853C_49E6_748F_EA9B);
        rng.next_u32();
        rng
    }

    fn next_u32(&mut self) -> u32 {
        let old = self.0;
        self.0 = old.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let shifted = (((old >> 18) ^ old) >> 27) as u32;
        shifted.rotate_right((old >> 59) as u32)
    }

    fn next(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    fn ball(&mut self) -> Vec3 {
        loop {
            let point = Vec3::new(self.next(), self.next(), self.next()) * 2.0 - 1.0;
            if point.length_squared() <= 1.0 {
                return point;
            }
        }
    }
}
