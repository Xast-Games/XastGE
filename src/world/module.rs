use std::path::PathBuf;

use flecs_ecs::prelude::*;

use crate::{
    Update,
    math::Transform,
    render::lighting::LightingModule,
    scene::kebab::{KebabModule, KebabScene, KebabSceneRoot, SceneIssues, SpawnIssue, spawn_scene},
    terrain::{TerrainModule, TerrainSettings, TerrainUnload},
};

#[derive(Component, Debug, Clone, PartialEq)]
pub struct WorldDefinition {
    pub name: String,
    pub scene: PathBuf,
    pub terrain: Option<TerrainSettings>,
    pub reload: bool,
}

impl WorldDefinition {
    pub fn new(name: impl Into<String>, scene: impl Into<PathBuf>) -> WorldDefinition {
        WorldDefinition {
            name:    name.into(),
            scene:   scene.into(),
            terrain: None,
            reload:  true,
        }
    }

    pub fn with_terrain(mut self, terrain: TerrainSettings) -> WorldDefinition {
        self.terrain = Some(terrain);
        self
    }
}

#[derive(Component)]
pub struct WorldPart;

#[derive(Component)]
pub struct WorldModule;

impl Module for WorldModule {
    fn module(world: &World) {
        world.import::<KebabModule>();
        world.import::<LightingModule>();
        world.import::<TerrainModule>();

        world.component::<WorldDefinition>().add_trait::<flecs::Singleton>();

        let w = world.clone();
        let parts = world.query::<Option<&TerrainSettings>>()
            .with(WorldPart::id())
            .build();
        
        world.system_named::<&mut WorldDefinition>("Load world")
            .kind(Update)
            .each(move |definition| {
                if !definition.reload {
                    return;
                }
                definition.reload = false;

                parts.each_entity(|part, terrain| match terrain {
                    Some(_) => {
                        part.add(TerrainUnload);
                    }
                    None => part.destruct(),
                });
                load(&w, definition);
            });
    }
}

fn load(world: &World, definition: &WorldDefinition) {
    if let Some(terrain) = &definition.terrain {
        world.entity()
            .set(terrain.clone())
            .add(WorldPart);
    }

    match KebabScene::load(&definition.scene) {
        Ok(scene) => {
            let report = spawn_scene(world, &scene, Transform::default());
            world.entity_from_id(report.root).add(WorldPart);
            for issue in &report.issues {
                log::warn!("{issue}");
            }
            log::info!("Loaded world `{}` with {} entities", definition.name, report.entities.len());
        }
        Err(e) => {
            log::error!("Cannot load the scene of `{}`: {e}", definition.name);
            let issue = SpawnIssue {
                scene:   definition.scene.clone(),
                node:    String::new(),
                message: e.to_string(),
            };
            world.entity()
                .set(KebabSceneRoot { path: definition.scene.clone() })
                .set(SceneIssues(vec![issue]))
                .add(WorldPart);
        }
    }
}
