use std::ops::RangeInclusive;

use flecs_ecs::macros::Component;
use glam::{Vec2, Vec3};

use crate::{math::GlobalTransform, terrain::Footprint};

#[derive(Component, Debug, Clone, PartialEq)]
pub struct Location {
    pub footprint: Footprint,
    pub constraints: Constraints,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Constraints {
    pub max_slope_degrees: Option<f32>,
    pub elevation: Option<Elevation>,
    pub river_within: Option<f32>,
    pub road_access: bool,
}

pub type Elevation = RangeInclusive<f32>;

#[derive(Debug, Clone, PartialEq)]
pub struct WorldPath {
    pub points: Vec<Vec3>,
    pub width: f32,
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct Road(pub WorldPath);

#[derive(Component, Debug, Clone, PartialEq)]
pub struct River(pub WorldPath);

impl WorldPath {
    pub fn gap_to(&self, footprint: &Footprint, placement: &GlobalTransform) -> f32 {
        let local: Vec<Vec2> = self.points.iter().map(|p| placement.to_local_xz(Vec2::new(p.x, p.z))).collect();
        let centerline = match local.as_slice() {
            [] => f32::INFINITY,
            [only] => footprint.distance(*only),
            _ => local
                .windows(2)
                .map(|w| footprint.distance_to_segment(w[0], w[1]))
                .fold(f32::INFINITY, f32::min),
        };
        (centerline - self.width * 0.5).max(0.0)
    }
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct Landmark {
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Violation {
    TooSteep { degrees: f32, max: f32 },
    TooLow { elevation: f32, min: f32 },
    TooHigh { elevation: f32, max: f32 },
    NoRiverNearby { distance: f32, max: f32 },
    NoRoadAccess,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Violation::TooSteep { degrees, max } => write!(f, "slope {degrees:.1}° exceeds {max:.1}°"),
            Violation::TooLow { elevation, min } => write!(f, "elevation {elevation:.0} m is below {min:.0} m"),
            Violation::TooHigh { elevation, max } => write!(f, "elevation {elevation:.0} m is above {max:.0} m"),
            Violation::NoRiverNearby { distance, max } => write!(f, "nearest river is {distance:.0} m away (max {max:.0} m)"),
            Violation::NoRoadAccess => write!(f, "no road reaches the footprint"),
        }
    }
}

impl Location {
    pub fn sample_points(&self, placement: &GlobalTransform, step: f32) -> Vec<Vec2> {
        let r = self.footprint.radius();
        let step = step.max(0.5);
        let n = (r / step).ceil() as i32;
        let mut points = Vec::new();
        for j in -n..=n {
            for i in -n..=n {
                let local = Vec2::new(i as f32 * step, j as f32 * step);
                if self.footprint.contains(local) {
                    points.push(placement.to_world_xz(local));
                }
            }
        }
        if points.is_empty() {
            points.push(placement.to_world_xz(Vec2::ZERO));
        }
        points
    }

    pub fn check(
        &self,
        placement: &GlobalTransform,
        roads: &[WorldPath],
        rivers: &[WorldPath],
        step: f32,
        height: impl Fn(Vec2) -> f32,
    ) -> Vec<Violation> {
        let mut violations = Vec::new();
        let c = &self.constraints;
        let position = placement.translation();
        let center = Vec2::new(position.x, position.z);

        if let Some(max) = c.max_slope_degrees {
            let delta = step.max(0.5);
            let steepest = self
                .sample_points(placement, step)
                .into_iter()
                .map(|p| {
                    let dx = (height(p + Vec2::X * delta) - height(p - Vec2::X * delta)) / (2.0 * delta);
                    let dz = (height(p + Vec2::Y * delta) - height(p - Vec2::Y * delta)) / (2.0 * delta);
                    (dx * dx + dz * dz).sqrt().atan().to_degrees()
                })
                .fold(0.0, f32::max);
            if steepest > max {
                violations.push(Violation::TooSteep { degrees: steepest, max });
            }
        }

        if let Some(range) = &c.elevation {
            let elevation = height(center);
            if elevation < *range.start() {
                violations.push(Violation::TooLow { elevation, min: *range.start() });
            } else if elevation > *range.end() {
                violations.push(Violation::TooHigh { elevation, max: *range.end() });
            }
        }

        if let Some(max) = c.river_within {
            let distance = rivers
                .iter()
                .map(|river| river.gap_to(&self.footprint, placement))
                .fold(f32::INFINITY, f32::min);
            if distance > max {
                violations.push(Violation::NoRiverNearby { distance, max });
            }
        }

        if c.road_access {
            let reached = roads.iter().any(|road| road.gap_to(&self.footprint, placement) == 0.0);
            if !reached {
                violations.push(Violation::NoRoadAccess);
            }
        }

        violations
    }
}
