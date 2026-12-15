mod bake;
mod denoise;
mod file;
mod layout;
mod scene;
mod sky;

use std::{collections::HashMap, path::PathBuf};

use flecs_ecs::prelude::*;
use glam::{UVec2, Vec3};

use crate::{
    RenderPostProcess, Update,
    app::RenderSlot,
    light::LightSource,
    math::GlobalTransform,
    render::{
        RenderDevice,
        draw_context::DrawContext,
        lighting::{EnvironmentUniform, GpuLight, LIGHTMAP_FACES, Lighting, LightingModule, LightmapSlot, SKY_VIEW_SIZE, SunUniform},
        material::LitMaterial,
        model::ModelPiece,
        readback::Readback,
        registry::RenderRegistry,
    },
    scene::kebab::{Decal, DecalPiece, Greybox, GreyboxSpawned, KebabRenderModule, KebabSceneRoot, ModelRef, Room},
    task::Task,
    unwrap::LightmapMesh,
};

pub use bake::{
    BakeScene, Baked, DetailOcclusion, Gathered, MeshReceiver, Occluder, Receiver, SUN_DIFFUSE, SunLight, Tracer, bake, cosine_direction,
    detail_ratios, fill_invalid, hammersley, with_gutter,
};
pub use denoise::{Chart, ChartShape, Plane, Surfel, denoise};
pub use file::{LIGHTMAP_VERSION, LightmapFiles, encode_directions, fingerprint, load, save};
pub use layout::{FaceRect, LightmapBox, LightmapLayout, LightmapSettings, face_record, mesh_record, mesh_texels};
pub use scene::{
    Albedo, GreyboxEntry, ModelEntry, PendingOccluder, SceneSnapshot, average_albedo, axis_scale, model_key, node_key, scene_fingerprint,
};
pub use sky::{SkyCapture, encode_rgba16f, sky_uv};

#[derive(Debug, Clone, PartialEq, Default)]
pub enum LightmapStatus {
    #[default]
    Missing,
    Capturing,
    Baking(f32),
    Ready { size: UVec2, stale: bool },
    Failed(String),
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightmapApplied {
    pub generation: u32,
}

struct Capture {
    sky: Readback,
    environment: Readback,
    snapshot: SceneSnapshot,
    sun: SunUniform,
}

enum Stage {
    Idle,
    Capturing(Box<Capture>),
    Baking(Task<Result<Baked, String>>),
}

struct Installed {
    size: UVec2,
    fingerprint: u64,
    slots: HashMap<String, u32>,
}

#[derive(Component)]
pub struct Lightmapper {
    pub settings: LightmapSettings,
    requested: bool,
    stage: Stage,
    scene: Option<PathBuf>,
    installed: Option<Installed>,
    generation: u32,
    stale: bool,
    error: Option<String>,
}

impl Default for Lightmapper {
    fn default() -> Self {
        Lightmapper {
            settings:   LightmapSettings::default(),
            requested:  false,
            stage:      Stage::Idle,
            scene:      None,
            installed:  None,
            generation: 0,
            stale:      false,
            error:      None,
        }
    }
}

impl Lightmapper {
    pub fn request_bake(&mut self) {
        self.requested = true;
        self.error = None;
    }

    pub fn status(&self) -> LightmapStatus {
        match &self.stage {
            Stage::Capturing(_) => LightmapStatus::Capturing,
            Stage::Baking(task) => LightmapStatus::Baking(task.progress()),
            Stage::Idle if self.requested => LightmapStatus::Capturing,
            Stage::Idle => match (&self.error, &self.installed) {
                (Some(error), _) => LightmapStatus::Failed(error.clone()),
                (None, Some(installed)) => LightmapStatus::Ready { size: installed.size, stale: self.stale },
                (None, None) => LightmapStatus::Missing,
            },
        }
    }

    fn install(&mut self, render_device: &RenderDevice, registry: &mut RenderRegistry, lighting: &mut Lighting, baked: &Baked) {
        let texture = Lighting::lightmap_texture(render_device, baked.size);
        texture.write_bytes(render_device, &encode_rgba16f(&baked.texels), 8);
        let directions = Lighting::lightmap_direction_texture(render_device, baked.size);
        directions.write_bytes(render_device, &encode_directions(&baked.directions), 4);
        let occlusion = Lighting::lightmap_occlusion_texture(render_device, baked.occlusion.size);
        occlusion.write_bytes(render_device, &baked.occlusion.texels, 1);
        lighting.set_lightmap(render_device, registry, texture, directions, occlusion, &baked.faces);

        self.installed = Some(Installed {
            size:        baked.size,
            fingerprint: baked.fingerprint,
            slots:       baked.keys
                .iter()
                .enumerate()
                .map(|(index, key)| (key.clone(), (index * LIGHTMAP_FACES) as u32))
                .collect(),
        });
        self.generation += 1;
        self.stale = false;
    }

    fn start(&mut self, render_device: &RenderDevice, registry: &RenderRegistry, lighting: &Lighting, ctx: &mut DrawContext, snapshot: SceneSnapshot) -> Stage {
        let Some(environment) = registry.get_buffer(lighting.environment()) else {
            self.error = Some("Lighting has no environment buffer".to_owned());
            return Stage::Idle;
        };
        Stage::Capturing(Box::new(Capture {
            sky:         Readback::texture(render_device, ctx, lighting.sky_view(), 8),
            environment: Readback::buffer(render_device, ctx, environment),
            snapshot,
            sun:         *lighting.sun(),
        }))
    }

    fn capture(&mut self, render_device: &RenderDevice, mut capture: Box<Capture>) -> Stage {
        let ready = match (capture.sky.poll(render_device), capture.environment.poll(render_device)) {
            (Some(Err(e)), _) | (_, Some(Err(e))) => Some(Err(e)),
            (Some(Ok(sky)), Some(Ok(environment))) => Some(Ok(sky_and_sun(sky, environment, &capture.sun))),
            _ => None,
        };

        match ready {
            None => Stage::Capturing(capture),
            Some(Err(e)) | Some(Ok(Err(e))) => {
                self.error = Some(e);
                Stage::Idle
            }
            Some(Ok(Ok((sky, sun)))) => {
                let settings = self.settings;
                let Capture { snapshot, .. } = *capture;
                Stage::Baking(Task::spawn(move |ctx| {
                    let scene = snapshot.resolve(sun);
                    let result = bake(&scene, sky, &settings, ctx);
                    (!ctx.is_cancelled()).then_some(result)
                }))
            }
        }
    }

    fn finish(&mut self, render_device: &RenderDevice, registry: &mut RenderRegistry, lighting: &mut Lighting, task: Task<Result<Baked, String>>) -> Stage {
        match task.take() {
            None => Stage::Baking(task),
            Some(Err(e)) => {
                self.error = Some(e);
                Stage::Idle
            }
            Some(Ok(baked)) => {
                self.install(render_device, registry, lighting, &baked);
                if let Some(scene) = &self.scene
                    && let Err(e) = save(&LightmapFiles::beside(scene), &baked, self.settings.texel)
                {
                    self.error = Some(e);
                }
                Stage::Idle
            }
        }
    }

    fn load(&mut self, render_device: &RenderDevice, registry: &mut RenderRegistry, lighting: &mut Lighting, scene: PathBuf) {
        match load(&LightmapFiles::beside(&scene)) {
            Ok(Some(baked)) => self.install(render_device, registry, lighting, &baked),
            Ok(None) => {}
            Err(e) => self.error = Some(e),
        }
        self.scene = Some(scene);
    }
}

fn sky_and_sun(sky: &[u8], environment: &[u8], sun: &SunUniform) -> Result<(SkyCapture, SunLight), String> {
    let size = size_of::<EnvironmentUniform>();
    if environment.len() < size {
        return Err("Environment readback is too short".to_owned());
    }
    let transmittance = bytemuck::pod_read_unaligned::<EnvironmentUniform>(&environment[..size]).sun.truncate();
    let light = SunLight {
        direction: sun.sun.truncate().normalize_or(Vec3::Y),
        radiance:  sun.color.truncate() * sun.sun.w * transmittance * SUN_DIFFUSE,
    };
    Ok((SkyCapture::from_rgba16f(SKY_VIEW_SIZE, sky), light))
}

#[derive(Component)]
pub struct LightmapModule;

impl Module for LightmapModule {
    fn module(world: &World) {
        world.import::<LightingModule>();
        world.import::<KebabRenderModule>();

        world.component::<LightmapSlot>();
        world.component::<LightmapApplied>();
        world.component::<ModelPiece>();
        world.component::<DecalPiece>();
        world.component::<LightmapMesh>();
        world.component::<Lightmapper>().add_trait::<flecs::Singleton>();
        world.set(Lightmapper::default());

        let roots = world.query::<&KebabSceneRoot>().build();
        let queries = SceneQueries::new(world);

        world.system_named::<(
            &mut RenderSlot,
            &mut RenderRegistry,
            &mut Lighting,
            &mut Lightmapper,
        )>("Bake lightmap")
            .kind(RenderPostProcess)
            .each(move |(slot, registry, lighting, lightmapper)| {
                let (device, _, ctx) = slot.parts_mut();

                let mut paths = Vec::new();
                roots.each(|root| paths.push(root.path.clone()));
                if let Some(scene) = paths.into_iter().min()
                    && lightmapper.scene.as_ref() != Some(&scene)
                {
                    lightmapper.load(device, registry, lighting, scene);
                }

                lightmapper.stage = match std::mem::replace(&mut lightmapper.stage, Stage::Idle) {
                    Stage::Idle if lightmapper.requested => {
                        lightmapper.requested = false;
                        if lightmapper.scene.is_none() {
                            lightmapper.error = Some("No Kebab scene to bake".to_owned());
                            Stage::Idle
                        } else {
                            let snapshot = queries.snapshot(lighting);
                            lightmapper.start(device, registry, lighting, ctx, snapshot)
                        }
                    }
                    Stage::Idle => Stage::Idle,
                    Stage::Capturing(capture) => lightmapper.capture(device, capture),
                    Stage::Baking(task) => lightmapper.finish(device, registry, lighting, task),
                };
            });

        let spawned = world.query::<Option<&LightmapApplied>>()
            .with(GreyboxSpawned::id())
            .without(ModelRef::id())
            .without(Decal::id())
            .build();
        let decals = world.query::<Option<&LightmapApplied>>()
            .with(DecalPiece::id())
            .build();
        let pieces = world.query::<(&ModelPiece, Option<&LightmapApplied>)>()
            .with(LightmapMesh::id())
            .build();
        let queries = SceneQueries::new(world);

        world.system_named::<(
            &mut Lightmapper,
            &Lighting,
        )>("Apply lightmap slots")
            .kind(Update)
            .each(move |(lightmapper, lighting)| {
                let generation = lightmapper.generation;
                let slots = lightmapper.installed.as_ref().map(|installed| &installed.slots);
                let mut fresh = false;
                spawned.each_entity(|entity, applied| {
                    if applied.is_some_and(|applied| applied.generation == generation) {
                        return;
                    }
                    fresh = true;
                    let base = slots.and_then(|slots| node_key(entity).and_then(|key| slots.get(&key).copied()));
                    entity.each_child(|child| {
                        if !child.has(LitMaterial::id()) {
                            return;
                        }
                        match base {
                            Some(base) => {
                                child.set(LightmapSlot { base });
                            }
                            None => {
                                child.remove(LightmapSlot::id());
                            }
                        }
                    });
                    entity.set(LightmapApplied { generation });
                });
                pieces.each_entity(|entity, (piece, applied)| {
                    if applied.is_some_and(|applied| applied.generation == generation) {
                        return;
                    }
                    fresh = true;
                    match slots.and_then(|slots| model_key(entity, piece).and_then(|key| slots.get(&key).copied())) {
                        Some(base) => {
                            entity.set(LightmapSlot { base });
                        }
                        None => {
                            entity.remove(LightmapSlot::id());
                        }
                    }
                    entity.set(LightmapApplied { generation });
                });
                decals.each_entity(|entity, applied| {
                    if applied.is_some_and(|applied| applied.generation == generation) {
                        return;
                    }
                    match slots.and_then(|slots| entity.parent().and_then(node_key).and_then(|key| slots.get(&key).copied())) {
                        Some(base) => {
                            entity.set(LightmapSlot { base });
                        }
                        None => {
                            entity.remove(LightmapSlot::id());
                        }
                    }
                    entity.set(LightmapApplied { generation });
                });

                if fresh && let Some(installed) = &lightmapper.installed {
                    let fingerprint = queries.snapshot(lighting).fingerprint;
                    lightmapper.stale = fingerprint != installed.fingerprint;
                }
            });
    }
}

struct SceneQueries {
    greyboxes: Query<(&'static Greybox, &'static GlobalTransform)>,
    models: Query<(&'static ModelPiece, &'static LightmapMesh, &'static GlobalTransform)>,
    rooms: Query<(&'static Room, &'static GlobalTransform)>,
    lamps: Query<(&'static LightSource, &'static GlobalTransform)>,
}

impl SceneQueries {
    fn new(world: &World) -> SceneQueries {
        SceneQueries {
            greyboxes: world.query::<(&Greybox, &GlobalTransform)>()
                .with(GreyboxSpawned::id())
                .without(ModelRef::id())
                .without(Decal::id())
                .build(),
            models:    world.query::<(&ModelPiece, &LightmapMesh, &GlobalTransform)>().build(),
            rooms:     world.query::<(&Room, &GlobalTransform)>().build(),
            lamps:     world.query::<(&LightSource, &GlobalTransform)>().build(),
        }
    }

    fn snapshot(&self, lighting: &Lighting) -> SceneSnapshot {
        let mut entries = Vec::new();
        self.greyboxes.each_entity(|entity, (greybox, placement)| entries.extend(GreyboxEntry::of(entity, greybox, placement)));
        let mut models = Vec::new();
        self.models.each_entity(|entity, (piece, lightmap, placement)| models.extend(ModelEntry::of(entity, piece, lightmap, placement)));
        let mut rooms = Vec::new();
        self.rooms.each(|(room, placement)| rooms.push((room.clone(), *placement)));
        let mut lamps = Vec::new();
        self.lamps.each(|(lamp, placement)| {
            if lamp.baked && lamp.range > 0.0 && lamp.intensity > 0.0 {
                lamps.push(GpuLight::new(lamp, placement));
            }
        });
        SceneSnapshot::new(entries, models, &rooms, lighting.sun().sun.truncate(), lamps)
    }
}
