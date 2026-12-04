mod archetypes;
mod builtin;
mod document;
#[cfg(feature = "app")]
mod render;
mod surfaces;
mod terrain;
mod value;
mod world;

pub use archetypes::{Archetypes, KebabModule, SceneIssues, SpawnContext, SpawnIssue, SpawnReport, spawn_scene};
pub use builtin::{
    KebabNodeInfo, KebabSceneRoot, ModelRef, PlayerStart, Trigger,
    PREFAB_REF, MODEL_REF, COLLIDER_BOX, COLLIDER_SPHERE, TRIGGER, NO_VOLUME, POINT_LIGHT, DIR_LIGHT, SPOT_LIGHT, SNAP_DISTANCE,
    PLAYER_START,
};
pub use document::{ArchetypeInstance, Greybox, GreyboxColor, GreyboxFace, GreyboxShape, KebabNode, KebabScene, SceneError};
pub use surfaces::{ROOM, Room, SceneSurfaces, Surface, SurfaceLibrary, face_surface};
#[cfg(feature = "app")]
pub use render::{
    GreyboxLook, GreyboxSpawned, KebabRenderModule, ModelCache, ModelSpawned, greybox_faces_mesh, greybox_looks, greybox_mesh,
    srgb_to_linear,
};
pub use terrain::{TERRAIN_NOISE, TERRAIN_PEAK, TERRAIN_PLATEAU, TERRAIN_RIDGE, TERRAIN_VALLEY};
pub use value::{ArchetypeError, color, parse_vec3, vec3};
pub use world::{LANDMARK, LOCATION, RIVER, ROAD};
