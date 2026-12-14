use std::collections::HashMap;

use glam::{IVec2, IVec3, UVec2, Vec3};
use rayon::prelude::*;

use super::bake::{Gathered, LUMINANCE, Tracer};

const STEPS: [i32; 4] = [1, 2, 4, 8];
const KERNEL: [f32; 3] = [0.375, 0.25, 0.0625];
const VARIANCE_KERNEL: [f32; 2] = [0.5, 0.25];
const SIGMA: f32 = 4.0;
const EPSILON: f32 = 1e-6;
const COPLANAR: f32 = 0.999;
const PLANE_GAP: f32 = 0.01;
const REACH: f32 = 0.75;
const SMOOTH: f32 = 0.9;
const STRETCH: f32 = 1.5;
const BEND: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surfel {
    pub point: Vec3,
    pub normal: Vec3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub corner: Vec3,
    pub u: Vec3,
    pub v: Vec3,
    pub normal: Vec3,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChartShape {
    Plane(Plane),
    Mesh(Vec<Option<Surfel>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub size: UVec2,
    pub shape: ChartShape,
}

impl Chart {
    pub fn surfel(&self, texel: IVec2) -> Option<Surfel> {
        match &self.shape {
            ChartShape::Plane(plane) => Some(Surfel {
                point:  plane.corner + plane.u * texel.x as f32 + plane.v * texel.y as f32,
                normal: plane.normal,
            }),
            ChartShape::Mesh(surfels) => self.contains(texel).then(|| surfels[self.index(texel)]).flatten(),
        }
    }

    pub fn area(&self) -> usize {
        self.size.element_product() as usize
    }

    pub fn texel(&self, index: usize) -> IVec2 {
        let width = self.size.x as usize;
        IVec2::new((index % width) as i32, (index / width) as i32)
    }

    fn contains(&self, texel: IVec2) -> bool {
        texel.cmpge(IVec2::ZERO).all() && texel.cmplt(self.size.as_ivec2()).all()
    }

    fn index(&self, texel: IVec2) -> usize {
        (texel.y * self.size.x as i32 + texel.x) as usize
    }
}

#[derive(Debug, Clone, Copy)]
struct TexelRef {
    chart: usize,
    texel: IVec2,
}

#[derive(Debug, Clone, Copy)]
struct Placed {
    at: TexelRef,
    surfel: Surfel,
}

struct Surface<'a> {
    charts: &'a [Chart],
    cell: f32,
    grid: HashMap<IVec3, Vec<Placed>>,
}

impl<'a> Surface<'a> {
    fn new(charts: &'a [Chart], cell: f32) -> Surface<'a> {
        let mut grid: HashMap<IVec3, Vec<Placed>> = HashMap::new();
        for (chart, shape) in charts.iter().enumerate() {
            for index in 0..shape.area() {
                let texel = shape.texel(index);
                let Some(surfel) = shape.surfel(texel) else {
                    continue;
                };
                grid.entry(cell_of(surfel.point, cell))
                    .or_default()
                    .push(Placed { at: TexelRef { chart, texel }, surfel });
            }
        }
        Surface { charts, cell, grid }
    }

    fn neighbour(&self, chart: usize, from: Surfel, centre: IVec2, texel: IVec2) -> Option<Placed> {
        let own = &self.charts[chart];
        let at = TexelRef { chart, texel };
        if own.contains(texel) {
            let surfel = own.surfel(texel)?;
            return match &own.shape {
                ChartShape::Plane(_) => Some(Placed { at, surfel }),
                ChartShape::Mesh(_) => {
                    let reach = (texel - centre).as_vec2().length() * self.cell * STRETCH;
                    let offset = surfel.point - from.point;
                    let attached = texel == centre
                        || (surfel.normal.dot(from.normal) >= SMOOTH
                            && offset.length() <= reach
                            && offset.dot(from.normal).abs() <= BEND * offset.length() + PLANE_GAP);
                    attached.then_some(Placed { at, surfel })
                }
            };
        }

        let ChartShape::Plane(plane) = &own.shape else {
            return None;
        };
        let point = own.surfel(texel)?.point;
        let home = cell_of(point, self.cell);
        let mut best = None;
        let mut nearest = (self.cell * REACH).powi(2);
        for z in -1..=1 {
            for y in -1..=1 {
                for x in -1..=1 {
                    let Some(entries) = self.grid.get(&(home + IVec3::new(x, y, z))) else {
                        continue;
                    };
                    for placed in entries {
                        let offset = placed.surfel.point - point;
                        if placed.at.chart == chart
                            || placed.surfel.normal.dot(plane.normal) < COPLANAR
                            || offset.dot(plane.normal).abs() > PLANE_GAP
                        {
                            continue;
                        }
                        let distance = offset.length_squared();
                        if distance < nearest {
                            nearest = distance;
                            best = Some(*placed);
                        }
                    }
                }
            }
        }
        best
    }

    fn filter(&self, texels: &[Vec<Gathered>], chart: usize, texel: IVec2, step: i32, tracer: &Tracer) -> Gathered {
        let value = |at: TexelRef| texels[at.chart][self.charts[at.chart].index(at.texel)];
        let own = TexelRef { chart, texel };
        let Some(centre) = self.charts[chart].surfel(texel) else {
            return value(own);
        };

        let mut spread = 0.0;
        let mut spread_weight = 0.0;
        for dy in -1..=1_i32 {
            for dx in -1..=1_i32 {
                if let Some(placed) = self.neighbour(chart, centre, texel, texel + IVec2::new(dx, dy)) {
                    let w = VARIANCE_KERNEL[dx.unsigned_abs() as usize] * VARIANCE_KERNEL[dy.unsigned_abs() as usize];
                    spread += value(placed.at).variance * w;
                    spread_weight += w;
                }
            }
        }
        let tolerance = SIGMA * (spread / spread_weight).sqrt() + EPSILON;

        let level = value(own).radiance.dot(LUMINANCE);
        let mut radiance = Vec3::ZERO;
        let mut variance = 0.0;
        let mut direction = Vec3::ZERO;
        let mut weight = 0.0;
        for dy in -2..=2_i32 {
            for dx in -2..=2_i32 {
                let offset = IVec2::new(dx, dy);
                let Some(placed) = self.neighbour(chart, centre, texel, texel + offset * step) else {
                    continue;
                };
                if offset != IVec2::ZERO && !tracer.connects(centre.point, placed.surfel.point, centre.normal) {
                    continue;
                }
                let sample = value(placed.at);
                let edge = (-(sample.radiance.dot(LUMINANCE) - level).abs() / tolerance).exp();
                let w = KERNEL[dx.unsigned_abs() as usize] * KERNEL[dy.unsigned_abs() as usize] * edge;
                radiance += sample.radiance * w;
                variance += sample.variance * w * w;
                direction += sample.direction * w;
                weight += w;
            }
        }
        Gathered {
            radiance:  radiance / weight,
            variance:  variance / (weight * weight),
            direction: direction / weight,
        }
    }
}

pub fn denoise(charts: &[Chart], texels: Vec<Vec<Gathered>>, cell: f32, tracer: &Tracer) -> Vec<Vec<Gathered>> {
    let surface = Surface::new(charts, cell);
    let mut current = texels;
    for step in STEPS {
        current = charts
            .par_iter()
            .enumerate()
            .map(|(chart, shape)| {
                (0..shape.area())
                    .map(|index| surface.filter(&current, chart, shape.texel(index), step, tracer))
                    .collect::<Vec<Gathered>>()
            })
            .collect();
    }
    current
}

fn cell_of(point: Vec3, cell: f32) -> IVec3 {
    (point / cell).floor().as_ivec3()
}
