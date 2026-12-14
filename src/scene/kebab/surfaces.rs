use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use flecs_ecs::prelude::*;
use glam::{Vec2, Vec3};
use serde::Deserialize;

use crate::math::GlobalTransform;

use super::{
    archetypes::Archetypes,
    document::{Greybox, GreyboxFace, GreyboxShape, KebabNode},
    value::ArchetypeError,
};

pub const ROOM: &str = "room";

#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    pub id: String,
    pub name: String,
    pub tile: Vec2,
    pub color: PathBuf,
    pub normal: Option<PathBuf>,
    pub roughness: Option<PathBuf>,
    pub occlusion: Option<PathBuf>,
    pub height: Option<PathBuf>,
    pub depth: f32,
}

pub const SURFACE_DEPTH: f32 = 0.02;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SurfaceLibrary {
    surfaces: HashMap<String, Surface>,
}

impl SurfaceLibrary {
    pub fn for_scene(scene: &Path) -> Result<SurfaceLibrary, String> {
        let Some(project) = scene.ancestors().skip(1).map(|dir| dir.join("kebab-project.json")).find(|file| file.is_file()) else {
            return Ok(SurfaceLibrary::default());
        };
        let dir = project.parent().unwrap_or(Path::new(""));
        let text = std::fs::read_to_string(&project).map_err(|e| format!("cannot read {}: {e}", project.display()))?;
        let settings: ProjectFile = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", project.display()))?;

        let file = dir.join("surfaces.json");
        if !file.is_file() {
            return Ok(SurfaceLibrary::default());
        }
        let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
        SurfaceLibrary::parse(&text, &dir.join(settings.asset_root)).map_err(|e| format!("{}: {e}", file.display()))
    }

    pub fn parse(text: &str, asset_root: &Path) -> Result<SurfaceLibrary, String> {
        let file: SurfacesFile = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let resolve = |path: &str| asset_root.join(path);
        let surfaces = file.surfaces
            .into_iter()
            .map(|entry| {
                let surface = Surface {
                    name:      if entry.name.is_empty() { entry.id.clone() } else { entry.name },
                    tile:      Vec2::from_array(entry.tile),
                    color:     resolve(&entry.color),
                    normal:    entry.normal.as_deref().map(resolve),
                    roughness: entry.roughness.as_deref().map(resolve),
                    occlusion: entry.occlusion.as_deref().map(resolve),
                    height:    entry.height.as_deref().map(resolve),
                    depth:     entry.depth.max(0.0),
                    id:        entry.id,
                };
                (surface.id.clone(), surface)
            })
            .collect();
        Ok(SurfaceLibrary { surfaces })
    }

    pub fn get(&self, id: &str) -> Option<&Surface> {
        self.surfaces.get(id)
    }

    pub fn len(&self) -> usize {
        self.surfaces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.surfaces.is_empty()
    }
}

#[derive(Component, Debug, Clone)]
pub struct SceneSurfaces(pub Arc<SurfaceLibrary>);

#[derive(Component, Debug, Clone, PartialEq)]
pub struct Room {
    pub size: Vec3,
    pub walls: Option<String>,
    pub floor: Option<String>,
    pub ceiling: Option<String>,
    pub trim: Option<String>,
    pub trim_height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trim<'a> {
    pub surface: &'a str,
    pub walls: Option<&'a str>,
    pub top: f32,
    pub height: f32,
}

impl Room {
    pub fn contains(&self, placement: &GlobalTransform, point: Vec3) -> bool {
        let local = placement.matrix().inverse().transform_point3(point);
        (local.abs() - self.size * 0.5).max_element() <= 0.0
    }

    pub fn volume(&self, placement: &GlobalTransform) -> f32 {
        self.size.x * self.size.y * self.size.z * placement.scale().powi(3)
    }

    pub fn surface_facing(&self, normal: Vec3) -> Option<&str> {
        let part = if normal.y > WALL_LIMIT {
            &self.floor
        } else if normal.y < -WALL_LIMIT {
            &self.ceiling
        } else {
            &self.walls
        };
        part.as_deref()
    }
}

pub fn face_surface<'a>(
    greybox: &'a Greybox,
    face: GreyboxFace,
    placement: &GlobalTransform,
    rooms: &'a [(Room, GlobalTransform)],
    library: &SurfaceLibrary,
) -> Option<&'a str> {
    let known = |id: &&str| library.get(id).is_some();

    if let Some(id) = greybox.face_surface(face).filter(known) {
        return Some(id);
    }

    let normal = world_normal(face, placement);
    let room = enclosing_room(greybox, face, placement, rooms);
    if let Some(id) = room.and_then(|(room, _)| room.surface_facing(normal)).filter(known) {
        return Some(id);
    }

    greybox.surface.as_deref().filter(known)
}

pub fn face_trim<'a>(
    greybox: &Greybox,
    face: GreyboxFace,
    placement: &GlobalTransform,
    rooms: &'a [(Room, GlobalTransform)],
    library: &SurfaceLibrary,
) -> Option<Trim<'a>> {
    let known = |id: &&str| library.get(id).is_some();
    if greybox.face_surface(face).filter(known).is_some() || world_normal(face, placement).y.abs() > WALL_LIMIT {
        return None;
    }
    let (room, at) = enclosing_room(greybox, face, placement, rooms)?;
    let surface = room.trim.as_deref().filter(known)?;
    if !(room.trim_height > 0.0) {
        return None;
    }
    Some(Trim {
        surface,
        walls:  room.walls.as_deref().filter(known),
        top:    at.matrix().transform_point3(Vec3::Y * room.size.y * 0.5).y,
        height: room.trim_height,
    })
}

fn world_normal(face: GreyboxFace, placement: &GlobalTransform) -> Vec3 {
    placement.matrix().transform_vector3(face.normal()).normalize_or_zero()
}

fn enclosing_room<'a>(
    greybox: &Greybox,
    face: GreyboxFace,
    placement: &GlobalTransform,
    rooms: &'a [(Room, GlobalTransform)],
) -> Option<&'a (Room, GlobalTransform)> {
    let center = placement.matrix().transform_point3(face.normal() * greybox.size * 0.5);
    let probe = center + world_normal(face, placement) * ROOM_PROBE;
    rooms
        .iter()
        .filter(|(room, at)| room.contains(at, probe))
        .min_by(|(a, at_a), (b, at_b)| a.volume(at_a).total_cmp(&b.volume(at_b)))
}

pub(crate) fn register(archetypes: &mut Archetypes) {
    archetypes.handler(ROOM, |context, entity, instance| {
        let params = instance.params::<RoomParams>()?;
        let Some(greybox) = context.node.greybox.as_ref().filter(|greybox| greybox.shape == GreyboxShape::Box) else {
            return Err(ArchetypeError::Invalid("room needs a box greybox as its volume".to_owned()));
        };
        let known = |id: &str| context.surfaces.get(id).map(|surface| surface.id.clone());
        entity.set(Room {
            size:        greybox.size,
            walls:       known(&params.walls),
            floor:       known(&params.floor),
            ceiling:     known(&params.ceiling),
            trim:        known(&params.trim),
            trim_height: params.trim_height.max(0.0),
        });
        Ok(())
    });
}

pub(crate) fn referenced(node: &KebabNode) -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(greybox) = &node.greybox {
        ids.extend(greybox.surface.iter().cloned());
        ids.extend(greybox.faces.iter().flatten().cloned());
    }
    if let Some(params) = node.archetype(ROOM).and_then(|room| room.params::<RoomParams>().ok()) {
        ids.extend(params.ids().into_iter().filter(|id| !id.is_empty()).map(str::to_owned));
    }
    ids
}

#[derive(Deserialize)]
pub(crate) struct RoomParams {
    #[serde(default)]
    pub walls: String,
    #[serde(default)]
    pub floor: String,
    #[serde(default)]
    pub ceiling: String,
    #[serde(default)]
    pub trim: String,
    #[serde(default)]
    pub trim_height: f32,
}

impl RoomParams {
    pub fn ids(&self) -> [&str; 4] {
        [&self.walls, &self.floor, &self.ceiling, &self.trim]
    }
}

const ROOM_PROBE: f32 = 0.05;
const WALL_LIMIT: f32 = 0.7;

#[derive(Deserialize)]
struct ProjectFile {
    #[serde(rename = "assetRoot", default = "here")]
    asset_root: String,
}

#[derive(Deserialize)]
struct SurfacesFile {
    surfaces: Vec<SurfaceEntry>,
}

#[derive(Deserialize)]
struct SurfaceEntry {
    id: String,
    #[serde(default)]
    name: String,
    tile: [f32; 2],
    color: String,
    normal: Option<String>,
    roughness: Option<String>,
    occlusion: Option<String>,
    height: Option<String>,
    #[serde(default = "surface_depth")]
    depth: f32,
}

fn surface_depth() -> f32 {
    SURFACE_DEPTH
}

fn here() -> String {
    ".".to_owned()
}
