use flecs_ecs::macros::Component;
use glam::Vec3;

pub const SUN_RADIUS_DEGREES: f32 = 0.5;

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Sunlight {
    pub color: Vec3,
    pub strength: f32,
    pub shadows: bool,
    pub radius_degrees: f32,
}

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct LightSource {
    pub color: Vec3,
    pub intensity: f32,
    pub range: f32,
    pub cone: Option<Cone>,
    pub baked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cone {
    pub inner_degrees: f32,
    pub outer_degrees: f32,
}
