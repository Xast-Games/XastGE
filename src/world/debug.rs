use flecs_ecs::prelude::*;
use glam::Vec2;

use crate::{
    Update,
    light::Sunlight,
    math::GlobalTransform,
    scene::kebab::{KebabNodeInfo, KebabSceneRoot},
    terrain::{TerrainBase, TerrainUnload},
};

use super::{
    layout::{Location, River, Road, Violation},
    module::{WorldModule, WorldPart},
};

#[derive(Component, Debug, Clone, Default, PartialEq)]
pub struct WorldChecks {
    pub issues: Vec<String>,
    pub locations: Vec<LocationCheck>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocationCheck {
    pub name: String,
    pub violations: Vec<Violation>,
}

#[derive(Component)]
pub struct WorldDebugModule;

impl Module for WorldDebugModule {
    fn module(world: &World) {
        world.import::<WorldModule>();

        world.component::<WorldChecks>().add_trait::<flecs::Singleton>();
        world.set(WorldChecks::default());

        let suns = world.query::<&Sunlight>().build();
        world.system_named::<(
            &KebabSceneRoot,
            &mut WorldChecks,
        )>("Check world lights")
            .kind(Update)
            .with(WorldPart::id())
            .without(LightsChecked::id())
            .each_entity(move |root, (_, checks)| {
                root.add(LightsChecked);
                checks.locations.clear();

                let mut count = 0;
                suns.each(|_| count += 1);
                checks.issues = match count {
                    0 => vec!["the scene has no dir_light, only ambient light is lit".to_owned()],
                    1 => Vec::new(),
                    n => vec![format!("the scene has {n} dir_lights, only the first one shines")],
                };
                for issue in &checks.issues {
                    log::warn!("{issue}");
                }
            });

        let locations = world.query::<(&Location, &GlobalTransform, &KebabNodeInfo)>().build();
        let roads = world.query::<&Road>().build();
        let rivers = world.query::<&River>().build();
        world.system_named::<(
            &TerrainBase,
            &mut WorldChecks,
        )>("Check locations")
            .kind(Update)
            .without(LocationsChecked::id())
            .without(TerrainUnload::id())
            .each_entity(move |terrain, (base, checks)| {
                terrain.add(LocationsChecked);

                let mut road_paths = Vec::new();
                roads.each(|road| road_paths.push(road.0.clone()));
                let mut river_paths = Vec::new();
                rivers.each(|river| river_paths.push(river.0.clone()));

                let step = base.map.region.spacing;
                let height = |p: Vec2| base.map.sample(p.x as f64, p.y as f64);
                let mut found = Vec::new();
                locations.each(|(location, placement, info)| {
                    found.push(LocationCheck {
                        name:       info.label(),
                        violations: location.check(placement, &road_paths, &river_paths, step, height),
                    });
                });
                found.sort_by(|a, b| a.name.cmp(&b.name));

                for check in &found {
                    for violation in &check.violations {
                        log::warn!("{}: {violation}", check.name);
                    }
                }
                checks.locations = found;
            });
    }
}

#[derive(Component)]
struct LightsChecked;

#[derive(Component)]
struct LocationsChecked;
