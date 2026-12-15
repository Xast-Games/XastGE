use std::{
    f32::consts::TAU,
    ops::{Add, Div},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use glam::{IVec2, Mat4, UVec2, Vec2, Vec3};
use rapier3d::parry::{
    query::{Ray, RayCast},
    shape::{FeatureId, TriMesh},
};
use rayon::prelude::*;

use crate::{
    mesh::{CUBOID_FACES, Mesh, Vertex},
    render::lighting::{GpuLight, LightmapFace, encode_detail_occlusion},
    task::TaskContext,
    unwrap::Unwrapped,
};

use super::{
    denoise::{Chart, ChartShape, Plane, Surfel, denoise},
    layout::{FaceRect, LightmapBox, LightmapLayout, LightmapSettings, mesh_texels},
    sky::SkyCapture,
};

pub const SUN_DIFFUSE: f32 = 0.9;

const RAY_OFFSET: f32 = 0.002;
const COVER_EPSILON: f32 = 1e-3;
const LAMP_RADIUS: f32 = 0.05;
const REACH: f32 = 10_000.0;
const INVALID_SHARE: f32 = 0.25;
const ALBEDO_LIMIT: f32 = 0.95;
const OCCLUSION_FLOOR: f32 = 0.02;
const LIGHT_SHARE: f32 = 0.6;
const DENOISED: f32 = 0.65;
const OCCLUSION_SHARE: f32 = 0.33;
pub(super) const LUMINANCE: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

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
    pub direction: Vec3,
}

impl Gathered {
    pub fn toward(&self) -> Vec3 {
        let level = self.radiance.dot(LUMINANCE);
        if level <= 1e-6 {
            return Vec3::ZERO;
        }
        (self.direction / level).clamp_length_max(1.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Incoming {
    light: Vec3,
    direction: Vec3,
}

impl Add for Gathered {
    type Output = Gathered;

    fn add(self, other: Gathered) -> Gathered {
        Gathered {
            radiance:  self.radiance + other.radiance,
            variance:  self.variance + other.variance,
            direction: self.direction + other.direction,
        }
    }
}

impl Div<f32> for Gathered {
    type Output = Gathered;

    fn div(self, count: f32) -> Gathered {
        Gathered {
            radiance:  self.radiance / count,
            variance:  self.variance / count,
            direction: self.direction / count,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Receiver {
    pub key: String,
    pub matrix: Mat4,
    pub shape: LightmapBox,
}

impl Receiver {
    pub fn chart(&self, face: usize, size: UVec2) -> Chart {
        let rect = FaceRect { origin: UVec2::ZERO, size };
        let at = |texel: UVec2| self.matrix.transform_point3(self.shape.texel_point(face, rect, texel));
        let corner = at(UVec2::ZERO);
        let [normal, _, _] = CUBOID_FACES[face];
        Chart {
            size,
            shape: ChartShape::Plane(Plane {
                corner,
                u:      at(UVec2::X) - corner,
                v:      at(UVec2::Y) - corner,
                normal: self.matrix.inverse().transpose().transform_vector3(normal).normalize_or(normal),
            }),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MeshReceiver {
    pub key: String,
    pub matrix: Mat4,
    pub unwrapped: Arc<Unwrapped>,
}

impl MeshReceiver {
    pub fn chart(&self, size: UVec2) -> Chart {
        let mesh = &self.unwrapped.mesh;
        let scale = size.as_vec2();
        let normals = self.matrix.inverse().transpose();
        let mut surfels = vec![None; size.element_product() as usize];

        for corners in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [corners[0], corners[1], corners[2]].map(|i| mesh.vertices[i as usize]);
            let [ta, tb, tc] = [a, b, c].map(|vertex| vertex.lightmap * scale);
            let [pa, pb, pc] = [a, b, c].map(|vertex| self.matrix.transform_point3(vertex.position));
            let [na, nb, nc] = [a, b, c].map(|vertex| normals.transform_vector3(vertex.normal).normalize_or_zero());
            let area = (tb - ta).perp_dot(tc - ta);
            let mut normal = (pb - pa).cross(pc - pa).normalize_or_zero();
            if area.abs() < 1e-8 || normal == Vec3::ZERO {
                continue;
            }
            if normal.dot(na + nb + nc) < 0.0 {
                normal = -normal;
            }

            let low = ta.min(tb).min(tc).floor().max(Vec2::ZERO).as_uvec2();
            let high = ta.max(tb).max(tc).ceil().min(scale).as_uvec2();
            for y in low.y..high.y {
                for x in low.x..high.x {
                    let centre = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let wa = (tb - centre).perp_dot(tc - centre) / area;
                    let wb = (tc - centre).perp_dot(ta - centre) / area;
                    let wc = 1.0 - wa - wb;
                    if wa.min(wb).min(wc) < -COVER_EPSILON {
                        continue;
                    }
                    let slot = &mut surfels[(y * size.x + x) as usize];
                    if slot.is_none() {
                        let weights = [wa, wb, wc];
                        let smooth = (na * wa + nb * wb + nc * wc).normalize_or_zero();
                        *slot = Some(Surfel {
                            point:  lift(pa * wa + pb * wb + pc * wc, [pa, pb, pc], [na, nb, nc], weights),
                            normal: if smooth.dot(normal) > 0.0 { smooth } else { normal },
                        });
                    }
                }
            }
        }

        Chart {
            size,
            shape: ChartShape::Mesh(surfels),
        }
    }
}

fn lift(point: Vec3, corners: [Vec3; 3], normals: [Vec3; 3], weights: [f32; 3]) -> Vec3 {
    let mut lifted = point;
    for i in 0..3 {
        let depth = (point - corners[i]).dot(normals[i]).min(0.0);
        lifted -= normals[i] * depth * weights[i].max(0.0);
    }
    lifted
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
    pub meshes: Vec<MeshReceiver>,
    pub occluders: Vec<Occluder>,
    pub sun: SunLight,
    pub lamps: Vec<GpuLight>,
    pub fingerprint: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DetailOcclusion {
    pub size: UVec2,
    pub texels: Vec<u8>,
}

impl DetailOcclusion {
    pub fn neutral() -> DetailOcclusion {
        DetailOcclusion {
            size:   UVec2::ONE,
            texels: vec![encode_detail_occlusion(1.0)],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Baked {
    pub size: UVec2,
    pub texels: Vec<Vec3>,
    pub directions: Vec<Vec3>,
    pub occlusion: DetailOcclusion,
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
        let mut direction = Vec3::ZERO;
        let mut back = 0;
        for i in 0..samples {
            let xi = (hammersley(i, samples) + rotation).fract();
            let towards = cosine_direction(xi, normal);
            match self.path(origin, towards, settings.bounces, &mut rng) {
                Some(bounced) => {
                    let lamps = self.lamps(origin, normal, &mut rng);
                    let radiance = bounced + lamps.light;
                    sum += radiance;
                    squares += radiance.dot(LUMINANCE).powi(2);
                    direction += towards * bounced.dot(LUMINANCE) + lamps.direction;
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
            radiance:  mean,
            variance:  spread / count,
            direction: direction / count,
        })
    }

    fn path(&self, origin: Vec3, dir: Vec3, bounces: u32, rng: &mut Pcg) -> Option<Vec3> {
        let mut origin = origin;
        let mut dir = dir;
        let mut through = Vec3::ONE;
        let mut radiance = Vec3::ZERO;
        let mut hits = 0;
        loop {
            match self.trace(origin, dir, REACH) {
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

    pub fn openness(&self, point: Vec3, normal: Vec3, settings: &LightmapSettings, seed: u32) -> Option<f32> {
        let samples = settings.occlusion_samples.max(1);
        let radius = settings.occlusion_radius.max(1e-3);
        let mut rng = Pcg::new(seed);
        let rotation = Vec2::new(rng.next(), rng.next());
        let origin = point + normal * RAY_OFFSET;

        let mut open = 0.0;
        let mut back = 0;
        for i in 0..samples {
            let towards = cosine_direction((hammersley(i, samples) + rotation).fract(), normal);
            match self.trace(origin, towards, radius) {
                Trace::Sky => open += 1.0,
                Trace::Surface(hit) => open += (hit.point.distance(origin) / radius).min(1.0),
                Trace::Back => back += 1,
            }
        }

        let count = samples as f32;
        (back as f32 <= count * INVALID_SHARE).then(|| open / (samples - back) as f32)
    }

    fn trace(&self, origin: Vec3, dir: Vec3, reach: f32) -> Trace {
        let Some(mesh) = &self.mesh else {
            return Trace::Sky;
        };
        let Some(hit) = mesh.cast_local_ray_and_get_normal(&Ray::new(origin, dir), reach, false) else {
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
        self.sunlight(origin, normal) + self.lamps(origin, normal, rng).light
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

    fn lamps(&self, origin: Vec3, normal: Vec3, rng: &mut Pcg) -> Incoming {
        let mut total = Incoming::default();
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
            total.light += irradiance;
            total.direction += offset.normalize_or_zero() * irradiance.dot(LUMINANCE);
        }
        total
    }

    pub fn connects(&self, from: Vec3, to: Vec3, normal: Vec3) -> bool {
        let offset = to - from;
        let distance = offset.length();
        distance < 1e-4 || !self.blocked(&Ray::new(from + normal * RAY_OFFSET, offset / distance), distance)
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
    let meshes: Vec<UVec2> = scene.meshes
        .iter()
        .map(|mesh| mesh_texels(mesh.unwrapped.size, mesh.matrix, settings))
        .collect();
    let layout = LightmapLayout::pack(&shapes, &meshes, settings)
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

    let charts: Vec<Chart> = jobs
        .iter()
        .map(|job| match scene.receivers.get(job.owner) {
            Some(receiver) => receiver.chart(job.face, job.rect.size),
            None => scene.meshes[job.owner - scene.receivers.len()].chart(job.rect.size),
        })
        .collect();

    let gathered: Option<Vec<Vec<Gathered>>> = jobs
        .par_iter()
        .zip(&charts)
        .map(|(job, chart)| {
            if ctx.is_cancelled() {
                return None;
            }
            let size = job.rect.size;
            let mut texels = Vec::with_capacity(chart.area());
            for y in 0..size.y {
                for x in 0..size.x {
                    let texel = UVec2::new(x, y);
                    let at = job.rect.origin + texel;
                    let seed = at.y * layout.size.x + at.x;
                    texels.push(
                        chart.surfel(texel.as_ivec2())
                            .and_then(|surfel| tracer.gather(surfel.point, surfel.normal, settings, seed)),
                    );
                }
            }

            let area = texels.len();
            let finished = done.fetch_add(area, Ordering::Relaxed) + area;
            ctx.report(finished as f32 / total as f32 * LIGHT_SHARE);
            Some(fill_invalid(size, texels))
        })
        .collect();
    let Some(gathered) = gathered.filter(|_| !ctx.is_cancelled()) else {
        return Err("Lightmap bake was cancelled".to_owned());
    };
    let smooth = denoise(&charts, gathered, settings.texel, &tracer);
    ctx.report(DENOISED);

    let mut atlas = vec![Gathered::default(); layout.size.element_product() as usize];
    for ((job, chart), texels) in jobs.iter().zip(&charts).zip(smooth) {
        let texels = regrow(chart, texels);
        let block = with_gutter(job.rect.size, &texels, settings.gutter);
        place(&mut atlas, layout.size.x, job.rect, settings.gutter, &block);
    }

    let Some(occlusion) = detail_occlusion(scene, &tracer, &layout, &jobs, settings, ctx) else {
        return Err("Lightmap bake was cancelled".to_owned());
    };

    Ok(Baked {
        size:        layout.size,
        texels:      atlas.iter().map(|texel| texel.radiance).collect(),
        directions:  atlas.iter().map(Gathered::toward).collect(),
        occlusion,
        keys:        scene.receivers
            .iter()
            .map(|receiver| receiver.key.clone())
            .chain(scene.meshes.iter().map(|mesh| mesh.key.clone()))
            .collect(),
        faces:       layout.faces(&shapes),
        fingerprint: scene.fingerprint,
    })
}

fn detail_occlusion(
    scene: &BakeScene,
    tracer: &Tracer,
    layout: &LightmapLayout,
    jobs: &[FaceJob],
    settings: &LightmapSettings,
    ctx: &TaskContext<'_>,
) -> Option<DetailOcclusion> {
    let scale = (settings.max_size / layout.size.max_element().max(1)).clamp(1, settings.occlusion_scale.max(1));
    let size = layout.size * scale;
    let gutter = settings.gutter * scale;
    let total: usize = jobs.iter().map(|job| (job.rect.size * scale).element_product() as usize).sum::<usize>().max(1);
    let done = AtomicUsize::new(0);

    let blocks: Option<Vec<Vec<u8>>> = jobs
        .par_iter()
        .map(|job| {
            if ctx.is_cancelled() {
                return None;
            }
            let fine = job.rect.size * scale;
            let chart = match scene.receivers.get(job.owner) {
                Some(receiver) => receiver.chart(job.face, fine),
                None => scene.meshes[job.owner - scene.receivers.len()].chart(fine),
            };
            let mut open = Vec::with_capacity(chart.area());
            for y in 0..fine.y {
                for x in 0..fine.x {
                    let at = job.rect.origin * scale + UVec2::new(x, y);
                    let seed = at.y * size.x + at.x;
                    open.push(
                        chart.surfel(IVec2::new(x as i32, y as i32))
                            .and_then(|surfel| tracer.openness(surfel.point, surfel.normal, settings, seed)),
                    );
                }
            }

            let area = open.len();
            let finished = done.fetch_add(area, Ordering::Relaxed) + area;
            ctx.report(DENOISED + finished as f32 / total as f32 * OCCLUSION_SHARE);
            let ratios = detail_ratios(fine, scale, &fill_invalid(fine, open));
            Some(with_gutter(fine, &ratios, gutter).into_iter().map(encode_detail_occlusion).collect())
        })
        .collect();
    let blocks = blocks.filter(|_| !ctx.is_cancelled())?;

    let mut texels = vec![encode_detail_occlusion(1.0); size.element_product() as usize];
    for (job, block) in jobs.iter().zip(blocks) {
        let rect = FaceRect {
            origin: job.rect.origin * scale,
            size:   job.rect.size * scale,
        };
        place(&mut texels, size.x, rect, gutter, &block);
    }
    Some(DetailOcclusion { size, texels })
}

pub fn detail_ratios(size: UVec2, scale: u32, open: &[f32]) -> Vec<f32> {
    let coarse_size = (size / scale).max(UVec2::ONE);
    let mut coarse = vec![0.0; coarse_size.element_product() as usize];
    for y in 0..size.y {
        for x in 0..size.x {
            let cell = (y / scale).min(coarse_size.y - 1) * coarse_size.x + (x / scale).min(coarse_size.x - 1);
            coarse[cell as usize] += open[(y * size.x + x) as usize];
        }
    }
    let block = (scale * scale) as f32;
    coarse.iter_mut().for_each(|value| *value /= block);

    let mut ratios = Vec::with_capacity(open.len());
    for y in 0..size.y {
        for x in 0..size.x {
            let at = (Vec2::new(x as f32, y as f32) + 0.5) / scale as f32 - 0.5;
            let smeared = bilinear(&coarse, coarse_size, at);
            ratios.push(open[(y * size.x + x) as usize] / smeared.max(OCCLUSION_FLOOR));
        }
    }
    ratios
}

fn bilinear(values: &[f32], size: UVec2, at: Vec2) -> f32 {
    let at = at.clamp(Vec2::ZERO, (size - 1).as_vec2());
    let low = at.floor();
    let f = at - low;
    let low = low.as_uvec2();
    let high = (low + 1).min(size - 1);
    let value = |x: u32, y: u32| values[(y * size.x + x) as usize];
    let upper = value(low.x, low.y) * (1.0 - f.x) + value(high.x, low.y) * f.x;
    let lower = value(low.x, high.y) * (1.0 - f.x) + value(high.x, high.y) * f.x;
    upper * (1.0 - f.y) + lower * f.y
}

fn place<T: Copy>(atlas: &mut [T], width: u32, rect: FaceRect, gutter: u32, block: &[T]) {
    let padded = rect.size + UVec2::splat(2 * gutter);
    let corner = rect.origin - UVec2::splat(gutter);
    for y in 0..padded.y {
        let row = ((corner.y + y) * width + corner.x) as usize;
        let source = (y * padded.x) as usize;
        atlas[row..row + padded.x as usize].copy_from_slice(&block[source..source + padded.x as usize]);
    }
}

fn regrow(chart: &Chart, texels: Vec<Gathered>) -> Vec<Gathered> {
    match &chart.shape {
        ChartShape::Plane(_) => texels,
        ChartShape::Mesh(surfels) => fill_invalid(
            chart.size,
            texels.into_iter().zip(surfels).map(|(texel, surfel)| surfel.map(|_| texel)).collect(),
        ),
    }
}

pub fn with_gutter<T: Copy>(size: UVec2, texels: &[T], gutter: u32) -> Vec<T> {
    let padded = size + UVec2::splat(2 * gutter);
    let mut block = Vec::with_capacity(padded.element_product() as usize);
    for y in 0..padded.y {
        for x in 0..padded.x {
            let inner = (UVec2::new(x, y).as_ivec2() - gutter as i32).clamp(IVec2::ZERO, size.as_ivec2() - 1);
            block.push(texels[(inner.y * size.x as i32 + inner.x) as usize]);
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
