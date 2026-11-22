use std::{collections::HashSet, sync::Arc};

use flecs_ecs::prelude::*;
use glam::{Vec2, Vec3};

use crate::{
    Render, Update,
    app::RenderSlot,
    math::{GlobalTransform, Transform, TransformModule},
    mesh::{Mesh, MeshHandle, TerrainVertex},
    render::{
        camera::PerspectiveCamera,
        material::{TerrainMaterial, TerrainMaterialModule, TerrainTextures},
        registry::{RenderRegistry, RenderRegistryModule},
    },
    task::Task,
};

use super::{
    erosion::{BaseMap, BaseRegion, ErodedSource, build_base},
    mesh::tile_mesh,
    settings::TerrainSettings,
    shape::AuthoredSource,
    source::{HeightSource, LandscapeSource},
    tile::{TileCoord, TileData},
    anchor::{Anchor, TerrainAnchor},
};

#[derive(Component, Clone)]
pub struct TerrainBase {
    pub map: Arc<BaseMap>,
    pub source: Arc<ErodedSource>,
}

#[derive(Component, Debug, Clone, PartialEq)]
pub struct TerrainError(pub String);

#[derive(Component)]
pub struct TerrainUnload;

#[derive(Component)]
pub struct TerrainModule;

impl Module for TerrainModule {
    fn module(world: &World) {
        world.import::<TransformModule>();
        world.import::<RenderRegistryModule>();
        world.import::<TerrainMaterialModule>();

        let anchors = world.query::<&TerrainAnchor>().build();
        
        world.system_named::<&TerrainSettings>("Start base map")
            .kind(Update)
            .without(Task::<BaseMap>::id())
            .without(TerrainBase::id())
            .without(TerrainError::id())
            .each_entity(move |terrain, settings| {
                match settings.tiles.validate() {
                    Ok(_) => {
                        let mut list = Vec::new();
                        anchors.each(|anchor| list.push(anchor.0.clone()));
                        list.sort_by(|a, b| a.id().cmp(b.id()));
                        terrain.set(base_task(settings, list));
                    }
                    Err(e) => {
                        log::error!("Terrain settings are invalid: {e}");
                        terrain.set(TerrainError(e.to_string()));
                    }
                }
            });

        world.system_named::<(
            &Task<BaseMap>,
            &TerrainSettings,
        )>("Finish base map")
            .kind(Update)
            .each_entity(|terrain, (task, settings)| {
                let Some(map) = task.take() else {
                    return;
                };
                let map = Arc::new(map);
                let base = &settings.base;
                let source = ErodedSource::new(map.clone(), settings.tiles.seed, base.detail_amplitude, base.detail_wavelength);
                terrain
                    .set(TerrainBase { map, source: Arc::new(source) })
                    .remove(Task::<BaseMap>::id());
            });

        let w = world.clone();
        let tiles = world.query::<(&TileCoord, Option<&MeshHandle<TerrainVertex>>)>().build();
        let cameras = world.query::<&GlobalTransform>().with(PerspectiveCamera::id()).build();
        
        world.system_named::<(
            &TerrainSettings,
            &mut RenderRegistry,
        )>("Stream tiles around camera")
            .kind(Update)
            .with(TerrainBase::id())
            .without(TerrainUnload::id())
            .each_entity(move |terrain, (settings, registry)| {
                let config = &settings.tiles;
                let mut focus = Vec3::ZERO;
                cameras.each(|camera| focus = camera.translation());
                
                let center = TileCoord::containing(Vec2::new(focus.x, focus.z), config.tile_size);
                let limit = settings.world_radius as i32;
                let inside = |coord: TileCoord| coord.x.abs() <= limit && coord.y.abs() <= limit;

                let mut present = HashSet::new();
                tiles.each_entity(|tile, (coord, mesh)| {
                    if !owned_by(tile, terrain) {
                        return;
                    }
                    if inside(*coord) && coord.chebyshev_distance(center) <= config.unload_radius {
                        present.insert(*coord);
                        return;
                    }
                    if let Some(mesh) = mesh {
                        mesh.release(registry);
                    }
                    tile.destruct();
                });

                let load = config.load_radius as i32;
                for y in center.y - load..=center.y + load {
                    for x in center.x - load..=center.x + load {
                        let coord = TileCoord::new(x, y);
                        if inside(coord) && !present.contains(&coord) {
                            w.entity()
                                .child_of(terrain.id())
                                .set(coord)
                                .set(tile_transform(coord, config.tile_size));
                        }
                    }
                }
            });

        world.system_named::<(
            &TileCoord,
            &TerrainSettings,
            &TerrainBase,
        )>("Build tile meshes")
            .kind(Update)
            .term_at(1).parent()
            .term_at(2).parent()
            .without(Task::<Mesh<TerrainVertex>>::id())
            .without(MeshHandle::<TerrainVertex>::id())
            .each_entity(|tile, (coord, settings, base)| {
                let coord = *coord;
                let config = settings.tiles.clone();
                let rules = settings.splat.clone();
                let source = base.source.clone();
                tile.set(Task::spawn(move |context| {
                    let data = TileData::generate_with(&config, coord, source.as_ref(), &rules);
                    if context.is_cancelled() {
                        return None;
                    }
                    Some(tile_mesh(&config, &data))
                }));
            });

        let owned = world.query::<(&TileCoord, Option<&MeshHandle<TerrainVertex>>)>().build();
        world.system_named::<(
            Option<&TerrainMaterial>,
            &mut RenderRegistry,
        )>("Unload terrain")
            .kind(Update)
            .with(TerrainUnload::id())
            .each_entity(move |terrain, (material, registry)| {
                if let Some(material) = material {
                    material.release(registry);
                }
                owned.each_entity(|tile, (_, mesh)| {
                    if let Some(mesh) = mesh
                        && owned_by(tile, terrain)
                    {
                        mesh.release(registry);
                    }
                });
                terrain.destruct();
            });

        world.system_named::<(
            &TerrainSettings,
            &RenderSlot,
            &mut RenderRegistry,
        )>("Load terrain material")
            .kind(Render)
            .without(TerrainMaterial::id())
            .without(TerrainError::id())
            .without(TerrainUnload::id())
            .each_entity(|terrain, (settings, slot, registry)| {
                let device = slot.device();
                match TerrainTextures::load(&settings.layers, device, registry) {
                    Ok(textures) => {
                        terrain.set(TerrainMaterial::new(&settings.palette, textures, device, registry));
                    }
                    Err(e) => {
                        log::error!("Cannot load terrain textures: {e}");
                        terrain.set(TerrainError(e.to_string()));
                    }
                }
            });

        let finished = world.query::<(&Task<Mesh<TerrainVertex>>, &TerrainMaterial)>()
            .term_at(1).parent()
            .build();
        
        world.system_named::<(
            &RenderSlot,
            &mut RenderRegistry,
        )>("Upload finished tiles")
            .kind(Render)
            .each(move |(slot, registry)| {
                let device = slot.device();
                let mut budget = UPLOADS_PER_FRAME;
                finished.each_entity(|tile, (task, material)| {
                    if budget == 0 {
                        return;
                    }
                    let Some(mesh) = task.take() else {
                        return;
                    };
                    budget -= 1;
                    tile
                        .set(MeshHandle::upload(&mesh, device, registry))
                        .set(material.clone())
                        .remove(Task::<Mesh<TerrainVertex>>::id());
                });
            });
    }
}

const UPLOADS_PER_FRAME: usize = 4;

fn base_task(settings: &TerrainSettings, anchors: Vec<Anchor>) -> Task<BaseMap> {
    let tile_size = settings.tiles.tile_size;
    let seed = settings.tiles.seed;
    let tiles = 2.0 * settings.world_radius as f32 + 1.0;
    let extent = tiles * tile_size + 2.0 * settings.base.margin;
    let region = BaseRegion::covering(Vec2::splat(tile_size * 0.5), extent, settings.base.spacing);

    let source: Arc<dyn HeightSource> = if anchors.is_empty() {
        Arc::new(LandscapeSource::new(seed, &settings.landscape))
    } else {
        Arc::new(AuthoredSource::new(settings.baseline, &anchors, seed, &settings.landscape, &settings.shape))
    };
    let erosion = settings.erosion.clone();

    Task::spawn(move |context| {
        let keep_going = |fraction: f32| {
            context.report(fraction);
            !context.is_cancelled()
        };
        build_base(region, source.as_ref(), &erosion, seed, keep_going)
    })
}

fn owned_by(tile: EntityView<'_>, terrain: EntityView<'_>) -> bool {
    tile.parent().is_some_and(|parent| parent.id() == terrain.id())
}

fn tile_transform(coord: TileCoord, tile_size: f32) -> Transform {
    let origin = coord.origin(tile_size);
    Transform { translation: Vec3::new(origin.x, 0.0, origin.y), ..Default::default() }
}
