use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use flecs_ecs::prelude::*;
use glam::{Mat4, Vec3, Vec4};

use crate::{
    math::GlobalTransform,
    mesh::{Mesh, Vertex},
    render::{lighting::GpuLight, model::ModelPiece},
    unwrap::LightmapMesh,
    scene::kebab::{
        Greybox, GreyboxLook, GreyboxPart, GreyboxShape, KebabNodeInfo, KebabSceneRoot, Room, SurfaceLibrary, band_mesh,
        greybox_faces_mesh, greybox_pieces, library_of, srgb_to_linear,
    },
};

use super::{
    bake::{BakeScene, MeshReceiver, Occluder, Receiver, SunLight},
    file::fingerprint,
    layout::LightmapBox,
};

#[derive(Debug, Clone)]
pub struct GreyboxEntry {
    pub key: String,
    pub greybox: Greybox,
    pub placement: GlobalTransform,
    pub library: Arc<SurfaceLibrary>,
}

impl GreyboxEntry {
    pub fn of(entity: EntityView<'_>, greybox: &Greybox, placement: &GlobalTransform) -> Option<GreyboxEntry> {
        Some(GreyboxEntry {
            key:       node_key(entity)?,
            greybox:   greybox.clone(),
            placement: *placement,
            library:   library_of(entity).unwrap_or_default(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct ModelEntry {
    pub key: String,
    pub placement: GlobalTransform,
    pub lightmap: LightmapMesh,
}

impl ModelEntry {
    pub fn of(entity: EntityView<'_>, piece: &ModelPiece, lightmap: &LightmapMesh, placement: &GlobalTransform) -> Option<ModelEntry> {
        Some(ModelEntry {
            key:       model_key(entity, piece)?,
            placement: *placement,
            lightmap:  lightmap.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Albedo {
    Linear(Vec3),
    Image(PathBuf),
}

#[derive(Debug, Clone)]
pub struct PendingOccluder {
    pub mesh: Mesh<Vertex>,
    pub matrix: Mat4,
    pub albedo: Albedo,
}

#[derive(Debug, Clone)]
pub struct SceneSnapshot {
    pub receivers: Vec<Receiver>,
    pub meshes: Vec<MeshReceiver>,
    pub occluders: Vec<PendingOccluder>,
    pub lamps: Vec<GpuLight>,
    pub fingerprint: u64,
}

impl SceneSnapshot {
    pub fn new(
        entries: Vec<GreyboxEntry>,
        models: Vec<ModelEntry>,
        rooms: &[(Room, GlobalTransform)],
        sun_direction: Vec3,
        lamps: Vec<GpuLight>,
    ) -> SceneSnapshot {
        let mut receivers = Vec::new();
        let mut meshes = Vec::new();
        let mut occluders = Vec::new();
        let mut keys = HashSet::new();
        for entry in entries {
            let matrix = entry.placement.matrix();
            let prototype = srgb_to_linear(entry.greybox.color.swatch()).truncate();
            let mut faces = [false; 6];
            for piece in greybox_pieces(&entry.greybox, &entry.placement, rooms, &entry.library) {
                let (mesh, visible) = match &piece.part {
                    GreyboxPart::Faces(visible) => (greybox_faces_mesh(&entry.greybox, *visible), *visible),
                    GreyboxPart::Band(band) => {
                        let mut visible = [false; 6];
                        visible[band.face as usize] = true;
                        (band_mesh(&entry.greybox, band), visible)
                    }
                };
                for (face, shown) in faces.iter_mut().zip(visible) {
                    *face |= shown;
                }
                occluders.push(PendingOccluder {
                    mesh,
                    matrix,
                    albedo: albedo_of(&piece.look, &entry.library, prototype),
                });
            }

            if entry.greybox.shape != GreyboxShape::Box {
                continue;
            }
            if !keys.insert(entry.key.clone()) {
                log::warn!("Lightmap: duplicate node key `{}`, only the first one is baked", entry.key);
                continue;
            }
            receivers.push(Receiver {
                key:   entry.key,
                matrix,
                shape: LightmapBox {
                    size:  entry.greybox.size,
                    scale: axis_scale(matrix),
                    faces,
                },
            });
        }

        for model in models {
            let matrix = model.placement.matrix();
            occluders.push(PendingOccluder {
                mesh:   model.lightmap.unwrapped.mesh.clone(),
                matrix,
                albedo: Albedo::Linear(model.lightmap.albedo),
            });
            if !keys.insert(model.key.clone()) {
                log::warn!("Lightmap: duplicate model key `{}`, only the first one is baked", model.key);
                continue;
            }
            meshes.push(MeshReceiver {
                key:       model.key,
                matrix,
                unwrapped: model.lightmap.unwrapped,
            });
        }

        let fingerprint = scene_fingerprint(&receivers, &meshes, sun_direction, &lamps);
        SceneSnapshot { receivers, meshes, occluders, lamps, fingerprint }
    }

    pub fn resolve(self, sun: SunLight) -> BakeScene {
        let mut averages: HashMap<PathBuf, Vec3> = HashMap::new();
        let occluders = self.occluders
            .into_iter()
            .map(|occluder| {
                let albedo = match occluder.albedo {
                    Albedo::Linear(color) => color,
                    Albedo::Image(path) => *averages.entry(path).or_insert_with_key(|path| average_albedo(path)),
                };
                Occluder {
                    mesh:   occluder.mesh,
                    matrix: occluder.matrix,
                    albedo,
                }
            })
            .collect();

        BakeScene {
            receivers:   self.receivers,
            meshes:      self.meshes,
            occluders,
            sun,
            lamps:       self.lamps,
            fingerprint: self.fingerprint,
        }
    }
}

pub fn node_key(entity: EntityView<'_>) -> Option<String> {
    let mut parts = Vec::new();
    let mut current = Some(entity);
    while let Some(node) = current {
        if let Some(root) = node.try_cloned::<&KebabSceneRoot>() {
            parts.push(root.path.file_name()?.to_string_lossy().into_owned());
            parts.reverse();
            return Some(parts.join("/"));
        }
        let info = node.try_cloned::<&KebabNodeInfo>()?;
        parts.push(info.id.or(info.name)?);
        current = node.parent();
    }
    None
}

pub fn model_key(entity: EntityView<'_>, piece: &ModelPiece) -> Option<String> {
    Some(format!("{}#{}", node_key(entity.parent()?)?, piece.index))
}

pub fn axis_scale(matrix: Mat4) -> Vec3 {
    Vec3::new(
        matrix.x_axis.truncate().length(),
        matrix.y_axis.truncate().length(),
        matrix.z_axis.truncate().length(),
    )
}

pub fn scene_fingerprint(receivers: &[Receiver], meshes: &[MeshReceiver], sun_direction: Vec3, lamps: &[GpuLight]) -> u64 {
    let mut parts = Vec::new();
    for receiver in receivers {
        parts.extend(receiver.key.bytes().map(u32::from));
        parts.extend(receiver.matrix.to_cols_array().map(f32::to_bits));
        parts.extend(receiver.shape.size.to_array().map(f32::to_bits));
        parts.extend(receiver.shape.faces.map(u32::from));
    }
    for mesh in meshes {
        parts.extend(mesh.key.bytes().map(u32::from));
        parts.extend(mesh.matrix.to_cols_array().map(f32::to_bits));
        parts.extend(mesh.unwrapped.size.to_array());
        parts.extend(mesh.unwrapped.mesh.vertices.iter().flat_map(|vertex| vertex.lightmap.to_array().map(f32::to_bits)));
        parts.extend(mesh.unwrapped.mesh.indices.iter().copied());
    }
    parts.extend((sun_direction * 1000.0).round().as_ivec3().to_array().map(|value| value as u32));
    for lamp in lamps {
        for value in [lamp.position, lamp.color, lamp.direction, lamp.cone] {
            parts.extend(value.to_array().map(f32::to_bits));
        }
    }
    fingerprint(parts)
}

pub fn average_albedo(path: &Path) -> Vec3 {
    let image = match image::open(path) {
        Ok(image) => image.to_rgb8(),
        Err(e) => {
            log::warn!("Lightmap albedo `{}`: {e}", path.display());
            return Vec3::splat(0.5);
        }
    };
    let count = (image.width() * image.height()).max(1) as f32;
    let sum: Vec3 = image
        .pixels()
        .map(|pixel| srgb_to_linear(Vec4::new(pixel[0] as f32, pixel[1] as f32, pixel[2] as f32, 255.0) / 255.0).truncate())
        .sum();
    sum / count
}

fn albedo_of(look: &GreyboxLook, library: &SurfaceLibrary, prototype: Vec3) -> Albedo {
    match look {
        GreyboxLook::Prototype(color) => Albedo::Linear(srgb_to_linear(color.swatch()).truncate()),
        GreyboxLook::Surface(id) | GreyboxLook::Anchored(id) | GreyboxLook::Trim(id) => library
            .get(id)
            .map_or(Albedo::Linear(prototype), |surface| Albedo::Image(surface.color.clone())),
    }
}
