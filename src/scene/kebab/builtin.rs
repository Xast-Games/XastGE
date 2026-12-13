use std::path::PathBuf;

use flecs_ecs::prelude::*;
use glam::Vec3;
use serde::Deserialize;

#[cfg(feature = "physics")]
use crate::physics::components::{ColliderDescriptor, ColliderKind, RigidBodyDescriptor, RigidBodyKind};
use crate::light::{Cone, LightSource, SUN_RADIUS_DEGREES, Sunlight};

use super::{
    archetypes::Archetypes,
    surfaces,
    terrain,
    value::{ArchetypeError, color, vec3},
    world,
};

pub const PREFAB_REF:      &str = "prefab_ref";
pub const MODEL_REF:       &str = "model_ref";
pub const DECAL:           &str = "decal";
pub const COLLIDER_BOX:    &str = "collider_box";
pub const COLLIDER_SPHERE: &str = "collider_sphere";
pub const TRIGGER:         &str = "trigger";
pub const NO_VOLUME:       &str = "no_volume";
pub const POINT_LIGHT:     &str = "point_light";
pub const DIR_LIGHT:       &str = "dir_light";
pub const SPOT_LIGHT:      &str = "spot_light";
pub const SNAP_DISTANCE:   &str = "snap_distance";
pub const PLAYER_START:    &str = "player_start";

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(crate) struct RefPath {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct ModelParams {
    path: String,
    #[serde(default)]
    lightmap: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct DecalParams {
    #[serde(default)]
    surface: String,
    width: f32,
    height: f32,
    #[serde(default)]
    blend: bool,
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct KebabSceneRoot {
    pub path: PathBuf,
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct KebabNodeInfo {
    pub id: Option<String>,
    pub name: Option<String>,
}

impl KebabNodeInfo {
    pub fn label(&self) -> String {
        self.name.clone().or_else(|| self.id.clone()).unwrap_or_else(|| "<unnamed>".to_owned())
    }
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct ModelRef {
    pub path: PathBuf,
    pub lightmap: bool,
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct Decal {
    pub surface: String,
    pub width: f32,
    pub height: f32,
    pub blend: bool,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Trigger {
    #[serde(deserialize_with = "vec3")]
    pub size: Vec3,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct PlayerStart {
    pub run_speed: f32,
    pub jump_height: f32,
    pub gravity: f32,
    pub radius: f32,
    pub height: f32,
}

pub(crate) fn register(archetypes: &mut Archetypes) {
    archetypes
        .handler(MODEL_REF, |context, entity, instance| {
            let model = instance.params::<ModelParams>()?;
            if model.path.is_empty() {
                return Err(ArchetypeError::Invalid("model_ref has no path".to_owned()));
            }
            entity.set(ModelRef {
                path:     context.path(&model.path),
                lightmap: model.lightmap,
            });
            Ok(())
        })
        .handler(DECAL, |context, entity, instance| {
            let decal = instance.params::<DecalParams>()?;
            if decal.surface.is_empty() {
                return Err(ArchetypeError::Invalid("decal has no surface".to_owned()));
            }
            if context.surfaces.get(&decal.surface).is_none() {
                return Err(ArchetypeError::Invalid(format!("decal surface `{}` is unknown", decal.surface)));
            }
            if !(decal.width > 0.0 && decal.height > 0.0) {
                return Err(ArchetypeError::Invalid(format!("decal is {} x {}, both sides must be positive", decal.width, decal.height)));
            }
            entity.set(Decal {
                surface: decal.surface,
                width:   decal.width,
                height:  decal.height,
                blend:   decal.blend,
            });
            Ok(())
        })
        .handler(POINT_LIGHT, |_, entity, instance| {
            let light = instance.params::<PointParams>()?;
            entity.set(LightSource {
                color:     light.color,
                intensity: light.intensity,
                range:     light.range,
                cone:      None,
                baked:     light.baked,
            });
            Ok(())
        })
        .handler(SPOT_LIGHT, |_, entity, instance| {
            let light = instance.params::<SpotParams>()?;
            entity.set(LightSource {
                color:     light.color,
                intensity: light.intensity,
                range:     light.range,
                cone:      Some(Cone { inner_degrees: light.inner_angle, outer_degrees: light.outer_angle }),
                baked:     light.baked,
            });
            Ok(())
        })
        .handler(DIR_LIGHT, |_, entity, instance| {
            let light = instance.params::<SunParams>()?;
            entity.set(Sunlight {
                color:          light.color,
                strength:       light.intensity,
                shadows:        light.shadows,
                radius_degrees: light.radius_degrees,
            });
            Ok(())
        })
        .component::<Trigger>(TRIGGER)
        .component::<PlayerStart>(PLAYER_START)
        .ignore(NO_VOLUME)
        .ignore(SNAP_DISTANCE);

    colliders(archetypes);
    surfaces::register(archetypes);
    terrain::register(archetypes);
    world::register(archetypes);
}

#[derive(Deserialize)]
struct PointParams {
    #[serde(deserialize_with = "color")]
    color: Vec3,
    intensity: f32,
    range: f32,
    #[serde(default = "scene_lights_are_baked")]
    baked: bool,
}

#[derive(Deserialize)]
struct SpotParams {
    #[serde(deserialize_with = "color")]
    color: Vec3,
    intensity: f32,
    range: f32,
    inner_angle: f32,
    outer_angle: f32,
    #[serde(default = "scene_lights_are_baked")]
    baked: bool,
}

fn scene_lights_are_baked() -> bool {
    true
}

#[derive(Deserialize)]
struct SunParams {
    #[serde(deserialize_with = "color")]
    color: Vec3,
    intensity: f32,
    shadows: bool,
    #[serde(default = "sun_radius_degrees")]
    radius_degrees: f32,
}

fn sun_radius_degrees() -> f32 {
    SUN_RADIUS_DEGREES
}

#[cfg(feature = "physics")]
#[derive(Deserialize)]
struct BoxParams {
    #[serde(deserialize_with = "vec3")]
    size: Vec3,
}

#[cfg(feature = "physics")]
#[derive(Deserialize)]
struct SphereParams {
    radius: f32,
}

#[cfg(feature = "physics")]
fn colliders(archetypes: &mut Archetypes) {
    let fixed = || RigidBodyDescriptor { kind: RigidBodyKind::Static };

    archetypes
        .handler(COLLIDER_BOX, move |context, entity, instance| {
            let half = instance.params::<BoxParams>()?.size * context.global.scale() * 0.5;
            entity
                .set(ColliderDescriptor { kind: ColliderKind::Cuboid { width: half.x, height: half.y, depth: half.z } })
                .set(fixed());
            Ok(())
        })
        .handler(COLLIDER_SPHERE, move |context, entity, instance| {
            let radius = instance.params::<SphereParams>()?.radius * context.global.scale();
            entity
                .set(ColliderDescriptor { kind: ColliderKind::Ball { radius } })
                .set(fixed());
            Ok(())
        });
}

#[cfg(not(feature = "physics"))]
fn colliders(archetypes: &mut Archetypes) {
    archetypes
        .ignore(COLLIDER_BOX)
        .ignore(COLLIDER_SPHERE);
}
