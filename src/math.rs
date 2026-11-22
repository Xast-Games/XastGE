use flecs_ecs::prelude::*;
use glam::{Mat4, Quat, Vec2, Vec3};

use crate::{Render, Update};

#[cfg(feature = "render")]
use crate::render::InstanceData;

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Transform {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }
}

impl Transform {
    pub fn from_matrix(matrix: Mat4) -> Transform {
        let (scale, rotation, translation) = matrix.to_scale_rotation_translation();
        Transform { translation, rotation, scale }
    }

    pub fn to_matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct GlobalTransform(pub Mat4);

impl Default for GlobalTransform {
    fn default() -> Self {
        GlobalTransform(Mat4::IDENTITY)
    }
}

impl GlobalTransform {
    pub fn matrix(&self) -> Mat4 {
        self.0
    }

    pub fn translation(&self) -> Vec3 {
        self.0.w_axis.truncate()
    }

    pub fn rotation(&self) -> Quat {
        self.0.to_scale_rotation_translation().1
    }

    pub fn scale(&self) -> f32 {
        self.0.x_axis.truncate().length()
    }

    pub fn yaw_degrees(&self) -> f32 {
        let x = self.0.x_axis.truncate();
        x.z.atan2(x.x).to_degrees()
    }

    pub fn to_transform(&self) -> Transform {
        Transform::from_matrix(self.0)
    }

    pub fn to_world_xz(&self, local: Vec2) -> Vec2 {
        world_xz(self.translation(), self.yaw_degrees(), local)
    }

    pub fn to_local_xz(&self, world: Vec2) -> Vec2 {
        local_xz(self.translation(), self.yaw_degrees(), world)
    }
}

pub fn world_xz(origin: Vec3, yaw_degrees: f32, local: Vec2) -> Vec2 {
    let (s, c) = yaw_degrees.to_radians().sin_cos();
    Vec2::new(origin.x, origin.z) + Vec2::new(local.x * c - local.y * s, local.x * s + local.y * c)
}

pub fn local_xz(origin: Vec3, yaw_degrees: f32, world: Vec2) -> Vec2 {
    let (s, c) = yaw_degrees.to_radians().sin_cos();
    let d = world - Vec2::new(origin.x, origin.z);
    Vec2::new(d.x * c + d.y * s, -d.x * s + d.y * c)
}

pub fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let length = ab.length_squared();
    let t = if length > 0.0 { ((p - a).dot(ab) / length).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t).distance(p)
}

#[cfg(feature = "render")]
impl InstanceData for GlobalTransform {
    type UniformData = Mat4;

    fn uniform_data(&self) -> Self::UniformData {
        self.0
    }
}

pub fn propagate(local: &Transform, parent: Option<&GlobalTransform>, global: &mut GlobalTransform) {
    let matrix = local.to_matrix();
    global.0 = match parent {
        Some(parent) => parent.0 * matrix,
        None => matrix,
    };
}

#[derive(Component)]
pub struct TransformModule;

impl Module for TransformModule {
    fn module(world: &World) {
        world.component::<GlobalTransform>();
        world.component::<Transform>().add_trait::<(flecs::With, GlobalTransform)>();

        world.system_named::<(
            &Transform,
            Option<&GlobalTransform>,
            &mut GlobalTransform,
        )>("Propagate transforms for update")
            .kind(Update)
            .term_at(1).parent().cascade()
            .set_cached()
            .each(|(local, parent, global)| propagate(local, parent, global));

        world.system_named::<(
            &Transform,
            Option<&GlobalTransform>,
            &mut GlobalTransform,
        )>("Propagate transforms for render")
            .kind(Render)
            .term_at(1).parent().cascade()
            .set_cached()
            .each(|(local, parent, global)| propagate(local, parent, global));
    }
}
