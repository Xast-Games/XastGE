use flecs_ecs::macros::Component;
use glam::{Vec2, Vec3};

use crate::math::segment_distance;

#[derive(Debug, Clone, PartialEq)]
pub enum Anchor {
    Peak {
        id: String,
        position: Vec3,
        radius: f32,
        sharpness: f32,
    },
    Ridge {
        id: String,
        points: Vec<Vec3>,
        width: f32,
        sharpness: f32,
    },
    Valley {
        id: String,
        points: Vec<Vec3>,
        width: f32,
    },
    Plateau {
        id: String,
        position: Vec3,
        yaw_degrees: f32,
        footprint: Footprint,
        falloff: f32,
    },
    Detail {
        id: String,
        position: Vec3,
        radius: f32,
        amount: f32,
    },
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct TerrainAnchor(pub Anchor);

impl Anchor {
    pub fn id(&self) -> &str {
        match self {
            Anchor::Peak { id, .. }
            | Anchor::Ridge { id, .. }
            | Anchor::Valley { id, .. }
            | Anchor::Plateau { id, .. }
            | Anchor::Detail { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Footprint {
    Rect { width: f32, depth: f32 },
    Circle { radius: f32 },
}

impl Footprint {
    pub fn contains(&self, local: Vec2) -> bool {
        match self {
            Footprint::Rect { width, depth } => local.x.abs() <= width * 0.5 && local.y.abs() <= depth * 0.5,
            Footprint::Circle { radius } => local.length() <= *radius,
        }
    }

    pub fn distance(&self, local: Vec2) -> f32 {
        match self {
            Footprint::Rect { width, depth } => {
                Vec2::new((local.x.abs() - width * 0.5).max(0.0), (local.y.abs() - depth * 0.5).max(0.0)).length()
            }
            Footprint::Circle { radius } => (local.length() - radius).max(0.0),
        }
    }

    pub fn radius(&self) -> f32 {
        match self {
            Footprint::Rect { width, depth } => Vec2::new(*width, *depth).length() * 0.5,
            Footprint::Circle { radius } => *radius,
        }
    }

    pub fn distance_to_segment(&self, a: Vec2, b: Vec2) -> f32 {
        match self {
            Footprint::Circle { radius } => (segment_distance(Vec2::ZERO, a, b) - radius).max(0.0),
            Footprint::Rect { width, depth } => {
                let half = Vec2::new(width * 0.5, depth * 0.5);
                if segment_hits_box(a, b, half) {
                    return 0.0;
                }
                let corners = [
                    Vec2::new(-half.x, -half.y),
                    Vec2::new(half.x, -half.y),
                    Vec2::new(half.x, half.y),
                    Vec2::new(-half.x, half.y),
                ];
                corners
                    .iter()
                    .map(|&corner| segment_distance(corner, a, b))
                    .fold(self.distance(a).min(self.distance(b)), f32::min)
            }
        }
    }
}

fn segment_hits_box(a: Vec2, b: Vec2, half: Vec2) -> bool {
    let d = b - a;
    let (mut enter, mut exit) = (0.0_f32, 1.0_f32);
    for axis in 0..2 {
        let (start, step, bound) = (a[axis], d[axis], half[axis]);
        if step.abs() < 1e-9 {
            if start.abs() > bound {
                return false;
            }
            continue;
        }
        let (near, far) = ((-bound - start) / step, (bound - start) / step);
        enter = enter.max(near.min(far));
        exit = exit.min(near.max(far));
        if enter > exit {
            return false;
        }
    }
    true
}
