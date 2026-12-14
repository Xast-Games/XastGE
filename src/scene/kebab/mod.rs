mod archetypes;
mod builtin;
mod decal;
mod document;
#[cfg(feature = "app")]
mod render;
mod surfaces;
mod terrain;
mod value;
mod world;

pub use archetypes::{Archetypes, KebabModule, SceneIssues, SpawnContext, SpawnIssue, SpawnReport, spawn_scene};
pub use builtin::{
    Decal, KebabNodeInfo, KebabSceneRoot, ModelRef, PlayerStart, Trigger,
    PREFAB_REF, MODEL_REF, DECAL, COLLIDER_BOX, COLLIDER_SPHERE, TRIGGER, NO_VOLUME, POINT_LIGHT, DIR_LIGHT, SPOT_LIGHT, SNAP_DISTANCE,
    PLAYER_START,
};
pub use decal::{DECAL_LIFT, DECAL_REACH, DecalFit, decal_mesh, decal_on};
pub use document::{ArchetypeInstance, Greybox, GreyboxColor, GreyboxFace, GreyboxShape, KebabNode, KebabScene, SceneError};
pub use surfaces::{ROOM, Room, SURFACE_DEPTH, SceneSurfaces, Surface, SurfaceLibrary, Trim, face_surface, face_trim};
#[cfg(feature = "app")]
pub use render::{
    DecalPiece, DecalSpawned, GreyboxLook, GreyboxPart, GreyboxPiece, GreyboxSpawned, KebabRenderModule, ModelCache, ModelSpawned, WallBand, band_mesh,
    greybox_faces_mesh, greybox_mesh, greybox_pieces, library_of,
    srgb_to_linear,
};
pub use terrain::{TERRAIN_NOISE, TERRAIN_PEAK, TERRAIN_PLATEAU, TERRAIN_RIDGE, TERRAIN_VALLEY};
pub use value::{ArchetypeError, color, parse_vec3, vec3};
pub use world::{LANDMARK, LOCATION, RIVER, ROAD};
