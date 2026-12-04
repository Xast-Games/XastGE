use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use flecs_ecs::prelude::*;
use glam::{UVec3, Vec4};

use crate::{
    Render,
    app::RenderSlot,
    math::{GlobalTransform, Transform, TransformModule},
    mesh::{Mesh, MeshHandle, Vertex},
    render::{
        RenderDevice,
        material::{LitMaps, LitMaterial, LitMaterialModule, LitParams},
        model::{GltfModelPiece, load_model, spawn_pieces},
        registry::{RenderRegistry, RenderRegistryModule},
        texture::{Texture, TextureDescriptor, TextureHandle},
        types::*,
    },
};

use super::{
    builtin::ModelRef,
    document::{Greybox, GreyboxColor, GreyboxFace, GreyboxShape},
    surfaces::{Room, SceneSurfaces, Surface, SurfaceLibrary, face_surface},
};

#[derive(Component)]
pub struct ModelSpawned;

#[derive(Component)]
pub struct GreyboxSpawned;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GreyboxKey {
    pub shape: GreyboxShape,
    pub size_bits: UVec3,
    pub faces: [bool; 6],
}

impl GreyboxKey {
    pub fn new(greybox: &Greybox, faces: [bool; 6]) -> GreyboxKey {
        GreyboxKey {
            shape: greybox.shape,
            size_bits: UVec3::from_array(greybox.size.to_array().map(f32::to_bits)),
            faces,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GreyboxLook {
    Prototype(GreyboxColor),
    Surface(String),
}

#[derive(Component, Default)]
pub struct ModelCache {
    models: HashMap<PathBuf, Option<Arc<[GltfModelPiece]>>>,
    greybox_meshes: HashMap<GreyboxKey, MeshHandle<Vertex>>,
    greybox_materials: HashMap<GreyboxLook, Option<LitMaterial>>,
}

impl ModelCache {
    pub fn model(&mut self, path: &Path, render_device: &RenderDevice, registry: &mut RenderRegistry) -> Option<Arc<[GltfModelPiece]>> {
        self.models
            .entry(path.to_owned())
            .or_insert_with(|| match load_model(path, render_device, registry) {
                Ok(pieces) => Some(Arc::from(pieces)),
                Err(e) => {
                    log::error!("{e}");
                    None
                }
            })
            .clone()
    }

    pub fn greybox_mesh(
        &mut self,
        greybox: &Greybox,
        faces: [bool; 6],
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> MeshHandle<Vertex> {
        *self.greybox_meshes
            .entry(GreyboxKey::new(greybox, faces))
            .or_insert_with(|| MeshHandle::upload(&greybox_faces_mesh(greybox, faces), render_device, registry))
    }

    pub fn greybox_material(
        &mut self,
        look: &GreyboxLook,
        library: &SurfaceLibrary,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> Option<LitMaterial> {
        self.greybox_materials
            .entry(look.clone())
            .or_insert_with(|| match look {
                GreyboxLook::Prototype(color) => {
                    let albedo = registry.white_texture(render_device);
                    let params = LitParams::new(srgb_to_linear(color.swatch()), 0.9);
                    Some(LitMaterial::new(params, albedo, render_device, registry))
                }
                GreyboxLook::Surface(id) => {
                    let surface = library.get(id)?;
                    surface_material(surface, render_device, registry)
                        .inspect_err(|e| log::warn!("Surface `{id}`: {e}"))
                        .ok()
                }
            })
            .clone()
    }
}

pub fn srgb_to_linear(color: Vec4) -> Vec4 {
    let channel = |c: f32| {
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    Vec4::new(channel(color.x), channel(color.y), channel(color.z), color.w)
}

pub fn greybox_mesh(greybox: &Greybox) -> Mesh<Vertex> {
    greybox_faces_mesh(greybox, [true; 6])
}

pub fn greybox_faces_mesh(greybox: &Greybox, faces: [bool; 6]) -> Mesh<Vertex> {
    match greybox.shape {
        GreyboxShape::Box => Mesh::cuboid_faces(greybox.size, faces),
        GreyboxShape::Sphere => Mesh::ellipsoid(greybox.size, 24, 16),
    }
}

pub fn greybox_looks(
    greybox: &Greybox,
    placement: &GlobalTransform,
    rooms: &[(Room, GlobalTransform)],
    library: &SurfaceLibrary,
) -> Vec<(GreyboxLook, [bool; 6])> {
    let prototype = GreyboxLook::Prototype(greybox.color);
    let look = |id: Option<&str>| id.map_or(prototype.clone(), |id| GreyboxLook::Surface(id.to_owned()));

    if greybox.shape == GreyboxShape::Sphere {
        let surface = greybox.surface.as_deref().filter(|id| library.get(id).is_some());
        return vec![(look(surface), [true; 6])];
    }

    let mut groups: Vec<(GreyboxLook, [bool; 6])> = Vec::new();
    for face in GreyboxFace::ALL {
        let face_look = look(face_surface(greybox, face, placement, rooms, library));
        match groups.iter_mut().find(|(existing, _)| *existing == face_look) {
            Some((_, faces)) => faces[face as usize] = true,
            None => {
                let mut faces = [false; 6];
                faces[face as usize] = true;
                groups.push((face_look, faces));
            }
        }
    }
    groups
}

#[derive(Component)]
pub struct KebabRenderModule;

impl Module for KebabRenderModule {
    fn module(world: &World) {
        world.import::<TransformModule>();
        world.import::<RenderRegistryModule>();
        world.import::<LitMaterialModule>();

        world.component::<ModelCache>().add_trait::<flecs::Singleton>();
        world.set(ModelCache::default());

        let w = world.clone();
        let models = world.query::<&ModelRef>()
            .without(ModelSpawned::id())
            .build();
        let greyboxes = world.query::<(&Greybox, &GlobalTransform)>()
            .without(GreyboxSpawned::id())
            .without(ModelRef::id())
            .build();
        let rooms = world.query::<(&Room, &GlobalTransform)>().build();

        world.system_named::<(
            &RenderSlot,
            &mut RenderRegistry,
            &mut ModelCache,
        )>("Spawn models and greyboxes")
            .kind(Render)
            .each(move |(slot, registry, cache)| {
                let device = slot.device();

                models.each_entity(|entity, model_ref| {
                    if let Some(pieces) = cache.model(&model_ref.path, device, registry) {
                        spawn_pieces(&pieces, entity);
                    }
                    entity.add(ModelSpawned);
                });

                if greyboxes.count() == 0 {
                    return;
                }
                let mut placed_rooms = Vec::new();
                rooms.each(|(room, placement)| placed_rooms.push((room.clone(), *placement)));

                greyboxes.each_entity(|entity, (greybox, placement)| {
                    let library = library_of(entity).unwrap_or_default();
                    for (look, faces) in greybox_looks(greybox, placement, &placed_rooms, &library) {
                        let material = cache
                            .greybox_material(&look, &library, device, registry)
                            .or_else(|| cache.greybox_material(&GreyboxLook::Prototype(greybox.color), &library, device, registry));
                        let Some(material) = material else {
                            continue;
                        };
                        w.entity()
                            .child_of(entity)
                            .set(Transform::default())
                            .set(cache.greybox_mesh(greybox, faces, device, registry))
                            .set(material);
                    }
                    entity.add(GreyboxSpawned);
                });
            });
    }
}

fn library_of(entity: EntityView<'_>) -> Option<Arc<SurfaceLibrary>> {
    let mut current = Some(entity);
    while let Some(node) = current {
        if let Some(surfaces) = node.try_cloned::<&SceneSurfaces>() {
            return Some(surfaces.0);
        }
        current = node.parent();
    }
    None
}

fn surface_material(surface: &Surface, render_device: &RenderDevice, registry: &mut RenderRegistry) -> Result<LitMaterial, String> {
    let mut load = |path: &Path, format: TextureFormat| -> Result<TextureHandle, String> {
        let image = image::open(path)
            .map_err(|e| format!("cannot load `{}`: {e}", path.display()))?
            .to_rgba8();
        Ok(registry.new_texture_2d(render_device, &image, surface_texture(format)))
    };

    let albedo = load(&surface.color, Texture::DEFAULT_FORMAT)?;
    let normal = surface.normal.as_deref().map(|path| load(path, TextureFormat::Rgba8Unorm)).transpose()?;
    let roughness = surface.roughness.as_deref().map(|path| load(path, TextureFormat::Rgba8Unorm)).transpose()?;
    let occlusion = surface.occlusion.as_deref().map(|path| load(path, TextureFormat::Rgba8Unorm)).transpose()?;

    let plain = LitMaps::plain(albedo, render_device, registry);
    let maps = LitMaps {
        albedo,
        normal:    normal.unwrap_or(plain.normal),
        roughness: roughness.unwrap_or(plain.roughness),
        occlusion: occlusion.unwrap_or(plain.occlusion),
    };
    let params = LitParams::tiled(Vec4::ONE, 1.0, surface.tile);
    Ok(LitMaterial::with_maps(params, maps, render_device, registry))
}

fn surface_texture(format: TextureFormat) -> TextureDescriptor {
    TextureDescriptor {
        label:         "Surface".to_owned(),
        format,
        filter:        FilterMode::Linear,
        mipmap_filter: FilterMode::Linear,
        address_mode:  AddressMode::Repeat,
        anisotropy:    8,
        ..Default::default()
    }
}
