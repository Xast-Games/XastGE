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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chart {
    pub size: UVec2,
    pub corner: Vec3,
    pub u: Vec3,
    pub v: Vec3,
    pub normal: Vec3,
}

impl Chart {
    pub fn point(&self, texel: IVec2) -> Vec3 {
        self.corner + self.u * texel.x as f32 + self.v * texel.y as f32
    }

    pub fn area(&self) -> usize {
        self.size.element_product() as usize
    }

    fn contains(&self, texel: IVec2) -> bool {
        texel.cmpge(IVec2::ZERO).all() && texel.cmplt(self.size.as_ivec2()).all()
    }

    fn texel(&self, index: usize) -> IVec2 {
        let width = self.size.x as usize;
        IVec2::new((index % width) as i32, (index / width) as i32)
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
    point: Vec3,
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
                let point = shape.point(texel);
                grid.entry(cell_of(point, cell))
                    .or_default()
                    .push(Placed { at: TexelRef { chart, texel }, point });
            }
        }
        Surface { charts, cell, grid }
    }

    fn point(&self, at: TexelRef) -> Vec3 {
        self.charts[at.chart].point(at.texel)
    }

    fn neighbour(&self, chart: usize, texel: IVec2) -> Option<TexelRef> {
        let own = &self.charts[chart];
        if own.contains(texel) {
            return Some(TexelRef { chart, texel });
        }

        let point = own.point(texel);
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
                        let offset = placed.point - point;
                        if placed.at.chart == chart
                            || self.charts[placed.at.chart].normal.dot(own.normal) < COPLANAR
                            || offset.dot(own.normal).abs() > PLANE_GAP
                        {
                            continue;
                        }
                        let distance = offset.length_squared();
                        if distance < nearest {
                            nearest = distance;
                            best = Some(placed.at);
                        }
                    }
                }
            }
        }
        best
    }

    fn filter(&self, texels: &[Vec<Gathered>], chart: usize, texel: IVec2, step: i32, tracer: &Tracer) -> Gathered {
        let value = |at: TexelRef| texels[at.chart][self.charts[at.chart].index(at.texel)];
        let shape = &self.charts[chart];
        let point = shape.point(texel);

        let mut spread = 0.0;
        let mut spread_weight = 0.0;
        for dy in -1..=1_i32 {
            for dx in -1..=1_i32 {
                if let Some(at) = self.neighbour(chart, texel + IVec2::new(dx, dy)) {
                    let w = VARIANCE_KERNEL[dx.unsigned_abs() as usize] * VARIANCE_KERNEL[dy.unsigned_abs() as usize];
                    spread += value(at).variance * w;
                    spread_weight += w;
                }
            }
        }
        let tolerance = SIGMA * (spread / spread_weight).sqrt() + EPSILON;

        let level = value(TexelRef { chart, texel }).radiance.dot(LUMINANCE);
        let mut radiance = Vec3::ZERO;
        let mut variance = 0.0;
        let mut weight = 0.0;
        for dy in -2..=2_i32 {
            for dx in -2..=2_i32 {
                let offset = IVec2::new(dx, dy);
                let Some(at) = self.neighbour(chart, texel + offset * step) else {
                    continue;
                };
                if offset != IVec2::ZERO && !tracer.connects(point, self.point(at), shape.normal) {
                    continue;
                }
                let sample = value(at);
                let edge = (-(sample.radiance.dot(LUMINANCE) - level).abs() / tolerance).exp();
                let w = KERNEL[dx.unsigned_abs() as usize] * KERNEL[dy.unsigned_abs() as usize] * edge;
                radiance += sample.radiance * w;
                variance += sample.variance * w * w;
                weight += w;
            }
        }
        Gathered {
            radiance: radiance / weight,
            variance: variance / (weight * weight),
        }
    }
}

pub fn denoise(charts: &[Chart], texels: Vec<Vec<Gathered>>, cell: f32, tracer: &Tracer) -> Vec<Vec<Vec3>> {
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
        .into_iter()
        .map(|chart| chart.into_iter().map(|texel| texel.radiance).collect())
        .collect()
}

fn cell_of(point: Vec3, cell: f32) -> IVec3 {
    (point / cell).floor().as_ivec3()
}
