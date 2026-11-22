use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use flecs_ecs::prelude::*;
use glam::{UVec3, UVec4, Vec4};

use crate::{
    Render,
    app::RenderSlot,
    math::TransformModule,
    mesh::{Mesh, MeshHandle, Vertex},
    render::{
        RenderDevice,
        material::{LitMaterial, LitMaterialModule, LitParams},
        model::{GltfModelPiece, load_model, spawn_pieces},
        registry::{RenderRegistry, RenderRegistryModule},
    },
};

use super::{
    builtin::ModelRef,
    document::{Greybox, GreyboxShape},
};

#[derive(Component)]
pub struct ModelSpawned;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GreyboxKey {
    pub shape: GreyboxShape,
    pub size_bits: UVec3,
}

impl GreyboxKey {
    pub fn new(greybox: &Greybox) -> GreyboxKey {
        GreyboxKey {
            shape: greybox.shape,
            size_bits: UVec3::from_array(greybox.size.to_array().map(f32::to_bits)),
        }
    }
}

#[derive(Component, Default)]
pub struct ModelCache {
    models: HashMap<PathBuf, Option<Arc<[GltfModelPiece]>>>,
    greybox_meshes: HashMap<GreyboxKey, MeshHandle<Vertex>>,
    greybox_materials: HashMap<UVec4, LitMaterial>,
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

    pub fn greybox(
        &mut self,
        greybox: &Greybox,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> (MeshHandle<Vertex>, LitMaterial) {
        let mesh = *self.greybox_meshes
            .entry(GreyboxKey::new(greybox))
            .or_insert_with(|| MeshHandle::upload(&greybox_mesh(greybox), render_device, registry));

        let material = self.greybox_materials
            .entry(UVec4::from_array(greybox.color.to_array().map(f32::to_bits)))
            .or_insert_with(|| {
                let albedo = registry.white_texture(render_device);
                let params = LitParams::new(srgb_to_linear(greybox.color), 0.9);
                LitMaterial::new(params, albedo, render_device, registry)
            })
            .clone();

        (mesh, material)
    }
}

pub fn srgb_to_linear(color: Vec4) -> Vec4 {
    let channel = |c: f32| {
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    Vec4::new(channel(color.x), channel(color.y), channel(color.z), color.w)
}

pub fn greybox_mesh(greybox: &Greybox) -> Mesh<Vertex> {
    match greybox.shape {
        GreyboxShape::Box => Mesh::cuboid(greybox.size),
        GreyboxShape::Sphere => Mesh::ellipsoid(greybox.size, 24, 16),
    }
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

        let models = world.query::<&ModelRef>().without(ModelSpawned::id()).build();
        let greyboxes = world.query::<&Greybox>().without(MeshHandle::<Vertex>::id()).without(ModelRef::id()).build();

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
                greyboxes.each_entity(|entity, greybox| {
                    let (mesh, material) = cache.greybox(greybox, device, registry);
                    entity.set(mesh).set(material);
                });
            });
    }
}
