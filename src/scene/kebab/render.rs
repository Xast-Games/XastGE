use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use flecs_ecs::prelude::*;
use glam::{UVec3, Vec2, Vec3, Vec4};

use crate::{
    Render,
    app::RenderSlot,
    math::{GlobalTransform, Transform, TransformModule},
    mesh::{Mesh, MeshHandle, SideBand, Vertex},
    render::{
        RenderDevice,
        material::{BlendedLitMaterial, BlendedLitMaterialModule, GlassMaterialModule, LitMaps, LitMaterial, LitMaterialModule, LitParams},
        model::{GltfModelPiece, load_model, spawn_pieces},
        registry::{RenderRegistry, RenderRegistryModule},
        texture::{Texture, TextureDescriptor, TextureHandle},
        types::*,
    },
};

use super::{
    builtin::{Decal, ModelRef},
    decal::{DecalFit, decal_mesh, decal_on},
    document::{Greybox, GreyboxColor, GreyboxFace, GreyboxShape},
    surfaces::{Room, SceneSurfaces, Surface, SurfaceLibrary, Trim, face_surface, face_trim},
};

#[derive(Component)]
pub struct ModelSpawned;

#[derive(Component)]
pub struct GreyboxSpawned;

#[derive(Component)]
pub struct DecalSpawned;

#[derive(Component)]
pub struct DecalPiece;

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
    Anchored(String),
    Trim(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallBand {
    pub face: GreyboxFace,
    pub band: SideBand,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GreyboxPart {
    Faces([bool; 6]),
    Band(WallBand),
}

#[derive(Debug, Clone, PartialEq)]
pub struct GreyboxPiece {
    pub look: GreyboxLook,
    pub part: GreyboxPart,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ModelKey {
    path: PathBuf,
    lightmapped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DecalLook {
    surface: String,
    blend: bool,
}

#[derive(Component, Default)]
pub struct ModelCache {
    models: HashMap<ModelKey, Option<Arc<[GltfModelPiece]>>>,
    greybox_meshes: HashMap<GreyboxKey, MeshHandle<Vertex>>,
    greybox_materials: HashMap<GreyboxLook, Option<LitMaterial>>,
    decal_materials: HashMap<DecalLook, Option<LitMaterial>>,
}

impl ModelCache {
    pub fn model(
        &mut self,
        path: &Path,
        lightmapped: bool,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> Option<Arc<[GltfModelPiece]>> {
        self.models
            .entry(ModelKey { path: path.to_owned(), lightmapped })
            .or_insert_with(|| match load_model(path, lightmapped, render_device, registry) {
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
                    let params = LitParams::tiled(Vec4::ONE, 1.0, surface.tile);
                    surface_material(surface, params, AddressMode::Repeat, AddressMode::Repeat, render_device, registry)
                        .inspect_err(|e| log::warn!("Surface `{id}`: {e}"))
                        .ok()
                }
                GreyboxLook::Anchored(id) => {
                    let surface = library.get(id)?;
                    let params = LitParams::tiled(Vec4::ONE, 1.0, Vec2::new(surface.tile.x, 0.0));
                    surface_material(surface, params, AddressMode::Repeat, AddressMode::Repeat, render_device, registry)
                        .inspect_err(|e| log::warn!("Surface `{id}`: {e}"))
                        .ok()
                }
                GreyboxLook::Trim(id) => {
                    let surface = library.get(id)?;
                    let params = LitParams::tiled(Vec4::ONE, 1.0, Vec2::new(surface.tile.x, 0.0));
                    surface_material(surface, params, AddressMode::Repeat, AddressMode::ClampToEdge, render_device, registry)
                        .inspect_err(|e| log::warn!("Surface `{id}`: {e}"))
                        .ok()
                }
            })
            .clone()
    }

    pub fn decal_material(
        &mut self,
        decal: &Decal,
        library: &SurfaceLibrary,
        render_device: &RenderDevice,
        registry: &mut RenderRegistry,
    ) -> Option<LitMaterial> {
        let id = decal.surface.as_str();
        self.decal_materials
            .entry(DecalLook { surface: id.to_owned(), blend: decal.blend })
            .or_insert_with(|| {
                let surface = library.get(id)?;
                let cutout = if decal.blend { 0.0 } else { DECAL_CUTOUT };
                let params = LitParams::cut_out(Vec4::ONE, 1.0, cutout);
                surface_material(surface, params, AddressMode::ClampToEdge, AddressMode::ClampToEdge, render_device, registry)
                    .inspect_err(|e| log::warn!("Decal surface `{id}`: {e}"))
                    .ok()
            })
            .clone()
    }
}

const DECAL_CUTOUT: f32 = 0.5;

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

pub fn band_mesh(greybox: &Greybox, band: &WallBand) -> Mesh<Vertex> {
    Mesh::cuboid_side_band(greybox.size, band.face as usize, band.band)
}

pub fn greybox_pieces(
    greybox: &Greybox,
    placement: &GlobalTransform,
    rooms: &[(Room, GlobalTransform)],
    library: &SurfaceLibrary,
) -> Vec<GreyboxPiece> {
    let prototype = GreyboxLook::Prototype(greybox.color);
    let look = |id: Option<&str>| id.map_or(prototype.clone(), |id| GreyboxLook::Surface(id.to_owned()));

    if greybox.shape == GreyboxShape::Sphere {
        let surface = greybox.surface.as_deref().filter(|id| library.get(id).is_some());
        return vec![GreyboxPiece { look: look(surface), part: GreyboxPart::Faces([true; 6]) }];
    }

    let mut groups: Vec<GreyboxPiece> = Vec::new();
    let mut bands: Vec<GreyboxPiece> = Vec::new();
    for face in GreyboxFace::ALL {
        let face_look = look(face_surface(greybox, face, placement, rooms, library));
        if let Some(trim) = face_trim(greybox, face, placement, rooms, library)
            && let Some(pieces) = trimmed_face(greybox, face, placement, &trim, library, &face_look)
        {
            bands.extend(pieces);
            continue;
        }
        let group = groups
            .iter_mut()
            .find(|piece| piece.look == face_look)
            .and_then(|piece| match &mut piece.part {
                GreyboxPart::Faces(faces) => Some(faces),
                GreyboxPart::Band(_) => None,
            });
        match group {
            Some(faces) => faces[face as usize] = true,
            None => {
                let mut faces = [false; 6];
                faces[face as usize] = true;
                groups.push(GreyboxPiece { look: face_look, part: GreyboxPart::Faces(faces) });
            }
        }
    }
    groups.extend(bands);
    groups
}

fn trimmed_face(
    greybox: &Greybox,
    face: GreyboxFace,
    placement: &GlobalTransform,
    trim: &Trim<'_>,
    library: &SurfaceLibrary,
    fallback: &GreyboxLook,
) -> Option<Vec<GreyboxPiece>> {
    let matrix = placement.matrix();
    let on_face = face.normal() * greybox.size * 0.5;
    let base = matrix.transform_point3(on_face).y;
    let rise = matrix.transform_point3(on_face + Vec3::Y).y - base;
    if rise <= 1e-6 {
        return None;
    }
    let world_y = |local: f32| base + rise * local;
    let local_y = |world: f32| (world - base) / rise;

    let half = greybox.size.y * 0.5;
    let split = local_y(trim.top - trim.height);
    if split >= half {
        return None;
    }

    let mut pieces = Vec::new();
    if split > -half {
        let tile = trim.walls.and_then(|id| library.get(id)).map(|surface| surface.tile.y).filter(|tile| *tile > 0.0);
        let (look, v_of) = match (trim.walls, tile) {
            (Some(id), Some(tile)) => (GreyboxLook::Anchored(id.to_owned()), Some(tile)),
            _ => (fallback.clone(), None),
        };
        let v = |local: f32| v_of.map_or(0.0, |tile| (trim.top - trim.height - world_y(local)) / tile);
        pieces.push(GreyboxPiece {
            look,
            part: GreyboxPart::Band(WallBand {
                face,
                band: SideBand { bottom: -half, top: split, v_bottom: v(-half), v_top: v(split) },
            }),
        });
    }

    let bottom = split.max(-half);
    let v = |local: f32| (trim.top - world_y(local)) / trim.height;
    pieces.push(GreyboxPiece {
        look: GreyboxLook::Trim(trim.surface.to_owned()),
        part: GreyboxPart::Band(WallBand {
            face,
            band: SideBand { bottom, top: half, v_bottom: v(bottom), v_top: v(half) },
        }),
    });
    Some(pieces)
}

#[derive(Component)]
pub struct KebabRenderModule;

impl Module for KebabRenderModule {
    fn module(world: &World) {
        world.import::<TransformModule>();
        world.import::<RenderRegistryModule>();
        world.import::<LitMaterialModule>();
        world.import::<BlendedLitMaterialModule>();
        world.import::<GlassMaterialModule>();

        world.component::<ModelCache>().add_trait::<flecs::Singleton>();
        world.set(ModelCache::default());

        let w = world.clone();
        let models = world.query::<&ModelRef>()
            .without(ModelSpawned::id())
            .build();
        let greyboxes = world.query::<(&Greybox, &GlobalTransform)>()
            .without(GreyboxSpawned::id())
            .without(ModelRef::id())
            .without(Decal::id())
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
                    if let Some(pieces) = cache.model(&model_ref.path, model_ref.lightmap, device, registry) {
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
                    for piece in greybox_pieces(greybox, placement, &placed_rooms, &library) {
                        let material = cache
                            .greybox_material(&piece.look, &library, device, registry)
                            .or_else(|| cache.greybox_material(&GreyboxLook::Prototype(greybox.color), &library, device, registry));
                        let Some(material) = material else {
                            continue;
                        };
                        let mesh = match &piece.part {
                            GreyboxPart::Faces(faces) => cache.greybox_mesh(greybox, *faces, device, registry),
                            GreyboxPart::Band(band) => MeshHandle::upload(&band_mesh(greybox, band), device, registry),
                        };
                        w.entity()
                            .child_of(entity)
                            .set(Transform::default())
                            .set(mesh)
                            .set(material);
                    }
                    entity.add(GreyboxSpawned);
                });
            });

        let w = world.clone();
        let decals = world.query::<(&Decal, &GlobalTransform)>()
            .without(DecalSpawned::id())
            .build();
        let walls = world.query::<(&Greybox, &GlobalTransform)>()
            .without(ModelRef::id())
            .without(Decal::id())
            .build();

        world.system_named::<(
            &RenderSlot,
            &mut RenderRegistry,
            &mut ModelCache,
        )>("Spawn decals")
            .kind(Render)
            .each(move |(slot, registry, cache)| {
                let device = slot.device();

                decals.each_entity(|entity, (decal, placement)| {
                    entity.add(DecalSpawned);
                    let library = library_of(entity).unwrap_or_default();
                    let Some(material) = cache.decal_material(decal, &library, device, registry) else {
                        return;
                    };

                    let mut best: Option<WallFit> = None;
                    walls.each_entity(|wall, (greybox, frame)| {
                        if let Some(fit) = decal_on(decal, placement.matrix(), greybox, frame.matrix())
                            && best.as_ref().is_none_or(|held| fit.gap < held.fit.gap)
                        {
                            best = Some(WallFit { wall: wall.id(), fit });
                        }
                    });

                    let piece = match best {
                        Some(found) => w.entity()
                            .child_of(found.wall)
                            .set(MeshHandle::upload(&found.fit.mesh, device, registry))
                            .add(DecalPiece),
                        None => w.entity()
                            .child_of(entity)
                            .set(MeshHandle::upload(&decal_mesh(decal), device, registry)),
                    };
                    piece.set(Transform::default());
                    if decal.blend {
                        piece.set(BlendedLitMaterial { lit: material });
                    } else {
                        piece.set(material);
                    }
                });
            });
    }
}

struct WallFit {
    wall: Entity,
    fit: DecalFit,
}

pub fn library_of(entity: EntityView<'_>) -> Option<Arc<SurfaceLibrary>> {
    let mut current = Some(entity);
    while let Some(node) = current {
        if let Some(surfaces) = node.try_cloned::<&SceneSurfaces>() {
            return Some(surfaces.0);
        }
        current = node.parent();
    }
    None
}

fn surface_material(
    surface: &Surface,
    params: LitParams,
    columns: AddressMode,
    rows: AddressMode,
    render_device: &RenderDevice,
    registry: &mut RenderRegistry,
) -> Result<LitMaterial, String> {
    let mut load = |path: &Path, format: TextureFormat| -> Result<TextureHandle, String> {
        let image = image::open(path)
            .map_err(|e| format!("cannot load `{}`: {e}", path.display()))?
            .to_rgba8();
        Ok(registry.new_texture_2d(render_device, &image, surface_texture(format, columns, rows)))
    };

    let albedo = load(&surface.color, Texture::DEFAULT_FORMAT)?;
    let normal = surface.normal.as_deref().map(|path| load(path, TextureFormat::Rgba8Unorm)).transpose()?;
    let roughness = surface.roughness.as_deref().map(|path| load(path, TextureFormat::Rgba8Unorm)).transpose()?;
    let occlusion = surface.occlusion.as_deref().map(|path| load(path, TextureFormat::Rgba8Unorm)).transpose()?;
    let height = surface.height.as_deref().map(|path| load(path, TextureFormat::Rgba8Unorm)).transpose()?;

    let plain = LitMaps::plain(albedo, render_device, registry);
    let maps = LitMaps {
        albedo,
        normal:    normal.unwrap_or(plain.normal),
        roughness: roughness.unwrap_or(plain.roughness),
        occlusion: occlusion.unwrap_or(plain.occlusion),
        height:    height.unwrap_or(plain.height),
        emissive:  plain.emissive,
    };
    let depth = if height.is_some() { surface.depth } else { 0.0 };
    Ok(LitMaterial::with_maps(LitParams { depth, ..params }, maps, render_device, registry))
}

fn surface_texture(format: TextureFormat, columns: AddressMode, rows: AddressMode) -> TextureDescriptor {
    TextureDescriptor {
        label:          "Surface".to_owned(),
        format,
        filter:         FilterMode::Linear,
        mipmap_filter:  MipmapFilterMode::Linear,
        address_mode_u: columns,
        address_mode_v: rows,
        anisotropy:     8,
        ..Default::default()
    }
}
