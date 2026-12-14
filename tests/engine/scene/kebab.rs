use std::path::PathBuf;

use flecs_ecs::prelude::*;
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use serde::Deserialize;
use serde_json::{Value, json};
#[cfg(feature = "physics")]
use xastge::physics::components::{ColliderDescriptor, ColliderKind, RigidBodyDescriptor, RigidBodyKind};
use xastge::{
    Update,
    light::{Cone, LightSource, SUN_RADIUS_DEGREES, Sunlight},
    math::{GlobalTransform, Transform},
    scene::kebab::*,
    terrain::{Anchor, Footprint, TerrainAnchor},
    world::{Landmark, Location, River, Road, WorldPath},
};

fn document(roots: Value, nodes: Value) -> String {
    json!({ "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": roots }], "nodes": nodes }).to_string()
}

fn scene(roots: Value, nodes: Value) -> KebabScene {
    KebabScene::parse(&document(roots, nodes), "test/scene.gltf").expect("scene parses")
}

fn kebab(id: &str, archetypes: Value) -> Value {
    json!({ "extras": { "kebab": { "id": id, "archetypes": archetypes } } })
}

fn node(id: &str, translation: [f32; 3], archetypes: Value) -> Value {
    let mut n = kebab(id, archetypes);
    n["name"] = json!(id);
    n["translation"] = json!(translation);
    n
}

fn world() -> World {
    let world = World::new();
    world.import::<KebabModule>();
    world
}

fn propagate(world: &World) {
    let pipeline = world
        .pipeline()
        .with(flecs::system::System)
        .with(Update)
        .build()
        .id();
    world.run_pipeline_time(pipeline, 0.0);
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("xastge-kebab-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

#[test]
fn vec3_uses_the_editor_text_format() {
    assert_eq!(parse_vec3("(1.0, 2.5, -3.0E-4)"), Some(Vec3::new(1.0, 2.5, -3.0e-4)));
    assert_eq!(parse_vec3("(1.0, 2.0)"), None);
    assert_eq!(parse_vec3("1.0, 2.0, 3.0"), None);
}

#[test]
fn params_deserialize_into_structs() {
    #[derive(Deserialize, PartialEq, Debug)]
    struct Lamp {
        #[serde(deserialize_with = "color")]
        color: Vec3,
        #[serde(deserialize_with = "vec3")]
        offset: Vec3,
        intensity: f32,
        target: Option<String>,
    }

    let instance = ArchetypeInstance::new("lamp")
        .with("color", "(2.0, 0.5, -1.0)")
        .with("offset", "(0.0, 1.5, 0.0)")
        .with("intensity", 2.0)
        .with("target", Value::Null);

    assert_eq!(
        instance.params::<Lamp>().unwrap(),
        Lamp { color: Vec3::new(1.0, 0.5, 0.0), offset: Vec3::new(0.0, 1.5, 0.0), intensity: 2.0, target: None }
    );
    assert!(ArchetypeInstance::new("lamp").with("intensity", 2.0).params::<Lamp>().is_err());
}

#[test]
fn scene_reads_hierarchy_and_world_matrices() {
    let mut parent = node("parent", [10.0, 0.0, 0.0], json!([]));
    parent["scale"] = json!([2.0, 2.0, 2.0]);
    parent["children"] = json!([1]);
    let child = node("child", [1.0, 0.0, 0.0], json!([]));

    let scene = scene(json!([0]), json!([parent, child]));

    assert_eq!(scene.roots, vec![0]);
    assert_eq!(scene.nodes[0].children, vec![1]);
    assert_eq!(scene.nodes[1].parent, Some(0));
    assert_eq!(scene.nodes[1].world.transform_point3(Vec3::ZERO), Vec3::new(12.0, 0.0, 0.0));
    assert_eq!(scene.find("child"), Some(1));
}

#[test]
fn scene_rejects_what_the_editor_rejects() {
    let parse = |nodes: Value, roots: Value| KebabScene::parse(&document(roots, nodes), "bad.gltf");

    assert!(parse(json!([{ "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1] }]), json!([0])).is_err());
    assert!(parse(json!([{ "scale": [1.0, 2.0, 1.0] }]), json!([0])).is_err());
    assert!(parse(json!([{ "children": [1] }, {}]), json!([0, 1])).is_err());
    assert!(parse(json!([{}]), json!([3])).is_err());
    assert!(parse(json!([{ "extras": { "kebab": { "archetypes": [{ "params": {} }] } } }]), json!([0])).is_err());
}

#[test]
fn scene_without_scenes_is_empty() {
    let scene = KebabScene::parse(r#"{ "asset": { "version": "2.0" } }"#, "empty.gltf").unwrap();
    assert!(scene.nodes.is_empty());
}

#[test]
fn greybox_is_read_and_malformed_ones_are_dropped() {
    let mut boxed = kebab("a", json!([]));
    boxed["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "size": [2.0, 1.0, 3.0] });
    let mut broken = kebab("b", json!([]));
    broken["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "size": [2.0, 1.0] });

    let scene = scene(json!([0, 1]), json!([boxed, broken]));
    let greybox = scene.nodes[0].greybox.clone().expect("greybox is read");

    assert_eq!(greybox.shape, GreyboxShape::Box);
    assert_eq!(greybox.size, Vec3::new(2.0, 1.0, 3.0));
    assert_eq!(greybox.color, GreyboxColor::Orange);
    assert!(scene.nodes[0].greybox_issue.is_none());
    assert!(scene.nodes[1].greybox.is_none());
    assert!(scene.nodes[1].greybox_issue.as_deref().is_some_and(|issue| issue.contains("size")));

    let report = spawn_scene(&world(), &scene, Transform::default());
    assert!(report.issues.iter().any(|issue| issue.node == "b" && issue.message.contains("size")));
}

#[test]
fn greybox_colors_use_the_editor_names() {
    let colored = |color: Value| {
        let mut node = kebab("a", json!([]));
        node["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "size": [1.0, 1.0, 1.0], "pattern": 3, "color": color });
        scene(json!([0]), json!([node])).nodes[0].greybox.as_ref().map(|g| g.color)
    };

    assert_eq!(colored(json!("purple")), Some(GreyboxColor::Purple));
    assert_eq!(colored(json!([0.1, 0.8, 0.45, 1.0])), Some(GreyboxColor::Green));
    assert_eq!(colored(json!("teal")), None);
}

#[test]
fn spawn_creates_entities_with_components() {
    let mut child = node("crate", [0.0, 1.0, 0.0], json!([{ "id": "collider_box", "params": { "size": "(2.0, 3.0, 4.0)" } }]));
    child["extras"]["kebab"]["greybox"] = json!({ "shape": "sphere" });
    let lamp = json!({ "color": "(1.0, 1.0, 1.0)", "intensity": 1000.0, "range": 10.0, "shadows": false });
    let mut parent = node("room", [5.0, 0.0, 0.0], json!([{ "id": "point_light", "params": lamp }]));
    parent["children"] = json!([1]);

    let scene = scene(json!([0]), json!([parent, child]));
    let world = world();
    let root = Transform { translation: Vec3::new(100.0, 0.0, 0.0), ..Default::default() };
    let report = spawn_scene(&world, &scene, root);

    assert!(report.issues.is_empty(), "{:?}", report.issues);
    assert_eq!(report.entities.len(), 2);

    let room = world.entity_from_id(report.entities[0]);
    let crate_entity = world.entity_from_id(report.entities[1]);

    assert_eq!(room.parent().map(|p| p.id()), Some(report.root));
    assert_eq!(crate_entity.parent().map(|p| p.id()), Some(room.id()));
    assert_eq!(room.try_cloned::<&LightSource>().map(|l| (l.intensity, l.range, l.cone, l.baked)), Some((1000.0, 10.0, None, true)));
    #[cfg(feature = "physics")]
    {
        assert_eq!(
            crate_entity.try_cloned::<&ColliderDescriptor>().map(|c| c.kind),
            Some(ColliderKind::Cuboid { width: 1.0, height: 1.5, depth: 2.0 })
        );
        assert_eq!(crate_entity.try_cloned::<&RigidBodyDescriptor>().map(|b| b.kind), Some(RigidBodyKind::Static));
    }
    assert_eq!(crate_entity.try_cloned::<&Greybox>().map(|g| g.shape), Some(GreyboxShape::Sphere));

    assert_eq!(crate_entity.cloned::<&Transform>().translation, Vec3::new(0.0, 1.0, 0.0));
    propagate(&world);
    let at = crate_entity.cloned::<&GlobalTransform>().translation();
    assert!((at - Vec3::new(105.0, 1.0, 0.0)).length() < 1e-4);
    assert_eq!(
        crate_entity.cloned::<&KebabNodeInfo>(),
        KebabNodeInfo { id: Some("crate".to_owned()), name: Some("crate".to_owned()) }
    );
}

#[test]
fn spawn_reports_unknown_archetypes_and_bad_params() {
    let scene = scene(
        json!([0, 1]),
        json!([
            node("a", [0.0; 3], json!([{ "id": "dragon" }])),
            node("b", [0.0; 3], json!([{ "id": "point_light", "params": { "color": "(1.0, 1.0, 1.0)", "intensity": "big", "range": 1.0 } }])),
        ]),
    );

    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());

    assert_eq!(report.entities.len(), 2);
    assert_eq!(report.issues.len(), 2);
    assert!(report.issues[0].message.contains("unknown archetype `dragon`"));
    assert!(report.issues[1].message.contains("point_light"));
}

#[test]
fn game_archetypes_are_registered_on_the_singleton() {
    #[derive(Component, Deserialize, Clone, Copy, PartialEq, Debug)]
    struct Health {
        max: i32,
    }

    let world = world();
    world.get::<&mut Archetypes>(|archetypes| {
        archetypes.component::<Health>("health");
    });

    let scene = scene(json!([0]), json!([node("guard", [0.0; 3], json!([{ "id": "health", "params": { "max": 80 } }]))]));
    let report = spawn_scene(&world, &scene, Transform::default());

    assert!(report.issues.is_empty(), "{:?}", report.issues);
    assert_eq!(world.entity_from_id(report.entities[0]).try_cloned::<&Health>(), Some(Health { max: 80 }));
}

#[test]
fn handlers_can_resolve_node_refs_to_entities() {
    #[derive(Component, Clone, Copy, PartialEq, Debug)]
    struct Link(Entity);

    #[derive(Deserialize)]
    struct LinkParams {
        to: Option<String>,
    }

    let world = world();
    world.get::<&mut Archetypes>(|archetypes| {
        archetypes.handler("link", |context, entity, instance| {
            if let Some(target) = instance.params::<LinkParams>()?.to.and_then(|id| context.entity(&id)) {
                entity.set(Link(target));
            }
            Ok(())
        });
    });

    let scene = scene(
        json!([0, 1]),
        json!([node("a", [0.0; 3], json!([{ "id": "link", "params": { "to": "b" } }])), node("b", [0.0; 3], json!([]))]),
    );
    let report = spawn_scene(&world, &scene, Transform::default());

    assert!(report.issues.is_empty(), "{:?}", report.issues);
    let a = world.entity_from_id(report.entities[0]);
    assert_eq!(a.try_cloned::<&Link>(), Some(Link(report.entities[1])));
}

#[test]
fn prefabs_spawn_under_their_node_and_cycles_are_reported() {
    let dir = scratch("prefab");
    let house = document(
        json!([0]),
        json!([node("house", [0.0, 0.0, 2.0], json!([{ "id": "prefab_ref", "params": { "path": "street.gltf" } }]))]),
    );
    let street = document(
        json!([0]),
        json!([node("street", [3.0, 0.0, 0.0], json!([{ "id": "prefab_ref", "params": { "path": "house.gltf" } }]))]),
    );
    std::fs::write(dir.join("house.gltf"), house).unwrap();
    std::fs::write(dir.join("street.gltf"), street).unwrap();

    let scene = KebabScene::load(dir.join("house.gltf")).unwrap();
    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());

    assert_eq!(report.entities.len(), 2);
    let street = world.entity_from_id(report.entities[1]);
    assert_eq!(street.parent().map(|p| p.id()), Some(report.entities[0]));
    assert_eq!(street.cloned::<&Transform>().translation, Vec3::new(3.0, 0.0, 0.0));
    propagate(&world);
    assert!((street.cloned::<&GlobalTransform>().translation() - Vec3::new(3.0, 0.0, 2.0)).length() < 1e-4);
    assert_eq!(report.issues.len(), 1);
    assert!(report.issues[0].message.contains("refers back"));
}

#[test]
fn model_ref_paths_resolve_next_to_the_scene() {
    let scene = scene(json!([0]), json!([node("m", [0.0; 3], json!([{ "id": "model_ref", "params": { "path": "props/barrel.glb" } }]))]));
    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());

    let model = world.entity_from_id(report.entities[0]).cloned::<&ModelRef>();
    assert_eq!(model.path, PathBuf::from("test/props/barrel.glb"));
}

#[test]
fn models_get_lightmaps_only_when_asked() {
    let plain = json!({ "id": "model_ref", "params": { "path": "props/barrel.glb" } });
    let baked = json!({ "id": "model_ref", "params": { "path": "halls/arch.glb", "lightmap": true } });
    let scene = scene(json!([0, 1]), json!([node("plain", [0.0; 3], json!([plain])), node("baked", [0.0; 3], json!([baked]))]));
    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());

    let lightmaps: Vec<bool> = report.entities
        .iter()
        .map(|&entity| world.entity_from_id(entity).cloned::<&ModelRef>().lightmap)
        .collect();
    assert_eq!(lightmaps, vec![false, true]);
}

#[test]
fn decals_read_their_surface_size_and_blend() {
    let dir = scratch("decals");
    std::fs::write(dir.join("kebab-project.json"), "{}").expect("project file");
    let surfaces = json!({ "version": 1, "surfaces": [{ "id": "cat", "tile": [1.0, 1.0], "color": "posters/cat.png" }] });
    std::fs::write(dir.join("surfaces.json"), surfaces.to_string()).expect("surfaces file");

    let decal = |surface: &str, width: f32, height: f32| {
        json!({ "id": "decal", "params": { "surface": surface, "width": width, "height": height } })
    };
    let glass = json!({ "id": "decal", "params": { "surface": "cat", "width": 1.0, "height": 1.0, "blend": true } });
    let nodes = json!([
        node("poster", [0.0; 3], json!([decal("cat", 0.6, 0.9)])),
        node("glass", [0.0; 3], json!([glass])),
        node("blank", [0.0; 3], json!([decal("", 1.0, 1.0)])),
        node("stray", [0.0; 3], json!([decal("dog", 1.0, 1.0)])),
        node("flat", [0.0; 3], json!([decal("cat", 1.0, 0.0)])),
    ]);
    let scene = KebabScene::parse(&document(json!([0, 1, 2, 3, 4]), nodes), dir.join("room.gltf")).expect("scene parses");
    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());

    let poster = world.entity_from_id(report.entities[0]).cloned::<&Decal>();
    let glass = world.entity_from_id(report.entities[1]).cloned::<&Decal>();
    assert_eq!(poster, Decal { surface: "cat".to_owned(), width: 0.6, height: 0.9, blend: false });
    assert!(glass.blend);
    assert!(report.issues.iter().any(|issue| issue.node == "blank" && issue.message.contains("no surface")));
    assert!(report.issues.iter().any(|issue| issue.node == "stray" && issue.message.contains("`dog`")));
    assert!(report.issues.iter().any(|issue| issue.node == "flat" && issue.message.contains("positive")));
}

fn poster() -> Decal {
    Decal {
        surface: "cat".to_owned(),
        width:   0.6,
        height:  0.9,
        blend:   false,
    }
}

fn wall() -> Mat4 {
    Mat4::from_translation(Vec3::new(0.0, 1.5, 5.0))
}

fn facing_room(at: Vec3) -> Mat4 {
    Mat4::from_rotation_translation(Quat::from_rotation_y(std::f32::consts::PI), at)
}

#[test]
fn decals_lie_on_the_wall_they_face() {
    let fit = decal_on(&poster(), facing_room(Vec3::new(1.0, 1.5, 4.85)), &boxed(Vec3::new(4.0, 3.0, 0.2)), wall())
        .expect("The poster hangs on the inner face");

    assert_eq!(fit.face, GreyboxFace::NegZ);
    assert!((fit.gap - 0.05).abs() < 1e-4, "{}", fit.gap);
    for vertex in &fit.mesh.vertices {
        assert_eq!(vertex.normal, Vec3::NEG_Z);
        assert!((vertex.position.z + 0.1 + DECAL_LIFT).abs() < 1e-4, "{}", vertex.position);
        assert!((vertex.position.x - 1.0).abs() <= 0.3 + 1e-4);
        assert!(vertex.position.y.abs() <= 0.45 + 1e-4);
    }
    let top_right = fit.mesh.vertices
        .iter()
        .find(|vertex| vertex.texcoord == Vec2::new(1.0, 0.0))
        .expect("The quad has a top right corner");
    assert!((top_right.position - Vec3::new(0.7, 0.45, -0.1 - DECAL_LIFT)).length() < 1e-4, "{}", top_right.position);
}

#[test]
fn decals_skip_walls_they_do_not_touch() {
    let wall_box = boxed(Vec3::new(4.0, 3.0, 0.2));
    let away = Mat4::from_translation(Vec3::new(1.0, 1.5, 4.85));
    let far = facing_room(Vec3::new(1.0, 1.5, 4.9 - DECAL_REACH - 0.05));
    let beside = facing_room(Vec3::new(2.5, 1.5, 4.85));
    let ball = Greybox { shape: GreyboxShape::Sphere, ..wall_box.clone() };

    assert!(decal_on(&poster(), away, &wall_box, wall()).is_none());
    assert!(decal_on(&poster(), far, &wall_box, wall()).is_none());
    assert!(decal_on(&poster(), beside, &wall_box, wall()).is_none());
    assert!(decal_on(&poster(), facing_room(Vec3::new(1.0, 1.5, 4.85)), &ball, wall()).is_none());
}

#[test]
fn loose_decals_keep_their_own_frame() {
    let mesh = decal_mesh(&poster());

    assert_eq!(mesh.indices.len(), 6);
    for vertex in &mesh.vertices {
        assert_eq!(vertex.normal, Vec3::Z);
        assert_eq!(vertex.position.z, 0.0);
        assert_eq!(vertex.position.x.abs(), 0.3);
        assert_eq!(vertex.position.y.abs(), 0.45);
    }
}

fn anchors(world: &World) -> Vec<Anchor> {
    let mut out = Vec::new();
    world.query::<&TerrainAnchor>().build().each(|anchor| out.push(anchor.0.clone()));
    out.sort_by(|a, b| a.id().cmp(b.id()));
    out
}

#[test]
fn chains_become_one_anchor_in_world_space() {
    let ridge = |next: &str| json!([{ "id": "terrain_ridge", "params": { "next": next, "width": 50.0, "sharpness": 2.0 } }]);
    let scene = scene(
        json!([0, 1, 2]),
        json!([
            node("a", [0.0, 300.0, 0.0], ridge("b")),
            node("b", [100.0, 320.0, 0.0], ridge("c")),
            node("c", [200.0, 280.0, 0.0], json!([])),
        ]),
    );

    let world = world();
    let root = Transform { translation: Vec3::new(1000.0, 0.0, 0.0), ..Default::default() };
    let report = spawn_scene(&world, &scene, root);

    assert!(report.issues.is_empty(), "{:?}", report.issues);
    assert_eq!(
        anchors(&world),
        vec![Anchor::Ridge {
            id: "a".to_owned(),
            points: vec![Vec3::new(1000.0, 300.0, 0.0), Vec3::new(1100.0, 320.0, 0.0), Vec3::new(1200.0, 280.0, 0.0)],
            width: 50.0,
            sharpness: 2.0,
        }]
    );
}

#[test]
fn closed_chains_and_missing_links_are_reported() {
    let valley = |next: &str| json!([{ "id": "terrain_valley", "params": { "next": next, "width": 80.0 } }]);
    let scene = scene(
        json!([0, 1, 2]),
        json!([node("a", [0.0; 3], valley("b")), node("b", [0.0; 3], valley("a")), node("c", [0.0; 3], valley("nowhere"))]),
    );

    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());

    assert!(anchors(&world).is_empty());
    assert!(report.issues.iter().any(|i| i.message.contains("missing node `nowhere`")));
    assert_eq!(report.issues.iter().filter(|i| i.message.contains("closed loop")).count(), 2);
}

#[test]
fn point_anchors_take_scale_and_yaw_from_the_node() {
    let mut pad = node(
        "pad",
        [10.0, 120.0, 0.0],
        json!([
            { "id": "terrain_plateau", "params": { "falloff": 40.0 } },
            { "id": "no_volume", "params": {} }
        ]),
    );
    pad["rotation"] = json!(Quat::from_rotation_y(-90f32.to_radians()).to_array());
    pad["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "size": [20.0, 0.5, 10.0] });
    let mut hill = node(
        "hill",
        [0.0, 400.0, 0.0],
        json!([
            { "id": "terrain_peak", "params": { "radius": 400.0, "sharpness": 1.0 } },
            { "id": "terrain_noise", "params": { "radius": 300.0, "amount": 0.5 } }
        ]),
    );
    hill["scale"] = json!([2.0, 2.0, 2.0]);

    let world = world();
    let report = spawn_scene(&world, &scene(json!([0, 1]), json!([pad, hill])), Transform::default());
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    assert!(world.entity_from_id(report.entities[0]).try_cloned::<&Greybox>().is_none());

    let found = anchors(&world);
    assert_eq!(found.len(), 3);

    let plateau = found.iter().find(|a| matches!(a, Anchor::Plateau { .. })).unwrap();
    let Anchor::Plateau { position, yaw_degrees, footprint, falloff, .. } = plateau else { unreachable!() };
    assert!((*position - Vec3::new(10.0, 120.0, 0.0)).length() < 1e-4);
    assert!((yaw_degrees - 90.0).abs() < 1e-3);
    assert!(matches!(footprint, Footprint::Rect { width, depth } if (width - 20.0).abs() < 1e-4 && (depth - 10.0).abs() < 1e-4));
    assert!((falloff - 40.0).abs() < 1e-3);

    assert!(found.iter().any(|a| matches!(a, Anchor::Peak { radius, .. } if (radius - 800.0).abs() < 1e-3)));
    assert!(found.iter().any(|a| matches!(a, Anchor::Detail { radius, amount, .. } if (radius - 600.0).abs() < 1e-3 && *amount == 0.5)));
}

#[test]
fn anchors_inside_prefabs_follow_the_prefab_node() {
    let dir = scratch("anchors");
    let mut pad = node("pad", [0.0, 50.0, 0.0], json!([{ "id": "terrain_plateau", "params": { "falloff": 5.0 } }]));
    pad["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "size": [10.0, 0.5, 10.0] });
    let house = document(json!([0]), json!([pad]));
    let town = document(
        json!([0]),
        json!([node("house", [30.0, 0.0, 0.0], json!([{ "id": "prefab_ref", "params": { "path": "house.gltf" } }]))]),
    );
    std::fs::write(dir.join("house.gltf"), house).unwrap();
    std::fs::write(dir.join("town.gltf"), town).unwrap();

    let world = world();
    let report = spawn_scene(&world, &KebabScene::load(dir.join("town.gltf")).unwrap(), Transform::default());

    assert!(report.issues.is_empty(), "{:?}", report.issues);
    let found = anchors(&world);
    assert_eq!(found.len(), 1);
    assert!(matches!(&found[0], Anchor::Plateau { position, .. } if (*position - Vec3::new(30.0, 50.0, 0.0)).length() < 1e-4));
}

#[test]
fn round_plateaus_come_from_spheres_and_need_a_greybox() {
    let mut round = node("round", [0.0; 3], json!([{ "id": "terrain_plateau", "params": { "falloff": 5.0 } }]));
    round["extras"]["kebab"]["greybox"] = json!({ "shape": "sphere", "size": [30.0, 2.0, 24.0] });
    round["scale"] = json!([2.0, 2.0, 2.0]);
    let bare = node("bare", [0.0; 3], json!([{ "id": "terrain_plateau", "params": { "falloff": 5.0 } }]));

    let world = world();
    let report = spawn_scene(&world, &scene(json!([0, 1]), json!([round, bare])), Transform::default());

    let found = anchors(&world);
    assert_eq!(found.len(), 1);
    assert!(matches!(&found[0], Anchor::Plateau { footprint: Footprint::Circle { radius }, falloff, .. }
        if (radius - 30.0).abs() < 1e-4 && (falloff - 10.0).abs() < 1e-4));
    assert_eq!(report.issues.len(), 1);
    assert!(report.issues[0].message.contains("needs a greybox"));
    assert!(world.entity_from_id(report.entities[0]).try_cloned::<&Greybox>().is_some());
}

#[test]
fn anchors_are_removed_with_their_scene() {
    let scene = scene(json!([0]), json!([node("hill", [0.0; 3], json!([{ "id": "terrain_peak", "params": { "radius": 10.0, "sharpness": 1.0 } }]))]));
    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());
    assert_eq!(anchors(&world).len(), 1);

    world.entity_from_id(report.root).destruct();
    assert!(anchors(&world).is_empty());
}

#[test]
fn terrain_params_with_missing_fields_are_reported() {
    let scene = scene(json!([0]), json!([node("hill", [0.0; 3], json!([{ "id": "terrain_peak", "params": { "radius": 10.0 } }]))]));
    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());

    assert!(anchors(&world).is_empty());
    assert!(report.issues[0].message.contains("sharpness"));
}

#[test]
fn locations_take_their_footprint_and_constraints_from_the_node() {
    let mut town = node(
        "Rail Town",
        [300.0, 150.0, 600.0],
        json!([
            {
                "id": "location",
                "params": {
                    "max_slope_degrees": 8.0,
                    "min_elevation": 80.0,
                    "max_elevation": 350.0,
                    "river_within": 0.0,
                    "road_access": true
                }
            },
            { "id": "terrain_plateau", "params": { "falloff": 60.0 } },
            { "id": "no_volume", "params": {} }
        ]),
    );
    town["rotation"] = json!(Quat::from_rotation_y(-20f32.to_radians()).to_array());
    town["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "size": [260.0, 10.0, 180.0] });
    let bare = node(
        "Camp",
        [0.0; 3],
        json!([{
            "id": "location",
            "params": { "max_slope_degrees": 0.0, "min_elevation": 0.0, "max_elevation": 0.0, "river_within": 0.0, "road_access": false }
        }]),
    );

    let world = world();
    let report = spawn_scene(&world, &scene(json!([0, 1]), json!([town, bare])), Transform::default());

    assert_eq!(report.issues.len(), 1, "{:?}", report.issues);
    assert!(report.issues[0].message.contains("needs a greybox"));
    assert!(world.entity_from_id(report.entities[1]).try_cloned::<&Location>().is_none());

    propagate(&world);
    let town = world.entity_from_id(report.entities[0]);
    let location = town.cloned::<&Location>();
    let placement = town.cloned::<&GlobalTransform>();
    assert_eq!(town.cloned::<&KebabNodeInfo>().label(), "Rail Town");
    assert!((placement.translation() - Vec3::new(300.0, 150.0, 600.0)).length() < 1e-3);
    assert!((placement.yaw_degrees() - 20.0).abs() < 1e-3);
    assert!(matches!(location.footprint, Footprint::Rect { width, depth } if (width - 260.0).abs() < 1e-3 && (depth - 180.0).abs() < 1e-3));
    assert_eq!(location.constraints.max_slope_degrees, Some(8.0));
    assert_eq!(location.constraints.elevation, Some(80.0..=350.0));
    assert_eq!(location.constraints.river_within, None);
    assert!(location.constraints.road_access);
    assert!(matches!(&anchors(&world)[..], [Anchor::Plateau { .. }]));
}

#[test]
fn roads_and_rivers_are_chains_and_landmarks_are_points() {
    let road = |next: Value| json!([{ "id": "road", "params": { "next": next, "width": 8.0 } }]);
    let scene = scene(
        json!([0, 1, 2, 3, 4]),
        json!([
            node("a", [0.0, 100.0, 0.0], road(json!("b"))),
            node("b", [100.0, 110.0, 0.0], road(json!("c"))),
            node("c", [200.0, 120.0, 50.0], road(Value::Null)),
            node("spring", [0.0; 3], json!([{ "id": "river", "params": { "next": null, "width": 30.0 } }])),
            node("Grey Peak", [500.0, 900.0, 500.0], json!([{ "id": "landmark", "params": { "kind": "peak" } }])),
        ]),
    );

    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());

    let mut roads = Vec::new();
    world.query::<&Road>().build().each(|road| roads.push(road.0.clone()));
    assert_eq!(
        roads,
        vec![WorldPath {
            points: vec![Vec3::new(0.0, 100.0, 0.0), Vec3::new(100.0, 110.0, 0.0), Vec3::new(200.0, 120.0, 50.0)],
            width: 8.0,
        }]
    );

    let mut rivers = 0;
    world.query::<&River>().build().each(|_| rivers += 1);
    assert_eq!(rivers, 0);
    assert_eq!(report.issues.len(), 1, "{:?}", report.issues);
    assert!(report.issues[0].message.contains("at least two nodes"));

    let peak = world.entity_from_id(report.entities[4]);
    assert_eq!(peak.cloned::<&Landmark>(), Landmark { kind: "peak".to_owned() });
    assert_eq!(peak.cloned::<&KebabNodeInfo>().label(), "Grey Peak");
}

#[test]
fn editor_lights_become_engine_lights() {
    let spot = json!({
        "color": "(1.0, 0.5, 0.25)",
        "intensity": 1000.0,
        "range": 10.0,
        "inner_angle": 25.0,
        "outer_angle": 35.0,
        "shadows": false
    });
    let sun = json!({ "color": "(1.0, 0.9, 0.8)", "intensity": 1.5, "shadows": true });
    let scene = scene(
        json!([0, 1]),
        json!([
            node("lamp", [0.0; 3], json!([{ "id": "spot_light", "params": spot }])),
            node("sun", [0.0; 3], json!([{ "id": "dir_light", "params": sun }])),
        ]),
    );

    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());
    assert!(report.issues.is_empty(), "{:?}", report.issues);

    let lamp = world.entity_from_id(report.entities[0]).cloned::<&LightSource>();
    assert_eq!(lamp.color, Vec3::new(1.0, 0.5, 0.25));
    assert_eq!(lamp.cone, Some(Cone { inner_degrees: 25.0, outer_degrees: 35.0 }));
    assert_eq!(
        world.entity_from_id(report.entities[1]).try_cloned::<&Sunlight>(),
        Some(Sunlight { color: Vec3::new(1.0, 0.9, 0.8), strength: 1.5, shadows: true, radius_degrees: SUN_RADIUS_DEGREES })
    );
}

#[test]
fn editor_lights_bake_unless_told_otherwise() {
    let lamp = |baked: Option<bool>| {
        let mut params = json!({ "color": "(1.0, 1.0, 1.0)", "intensity": 1000.0, "range": 10.0, "shadows": false });
        if let Some(baked) = baked {
            params["baked"] = json!(baked);
        }
        params
    };
    let scene = scene(
        json!([0, 1, 2]),
        json!([
            node("old", [0.0; 3], json!([{ "id": "point_light", "params": lamp(None) }])),
            node("baked", [0.0; 3], json!([{ "id": "point_light", "params": lamp(Some(true)) }])),
            node("dynamic", [0.0; 3], json!([{ "id": "point_light", "params": lamp(Some(false)) }])),
        ]),
    );

    let world = world();
    let report = spawn_scene(&world, &scene, Transform::default());
    assert!(report.issues.is_empty(), "{:?}", report.issues);

    let baked: Vec<bool> = report.entities
        .iter()
        .map(|entity| world.entity_from_id(*entity).cloned::<&LightSource>().baked)
        .collect();
    assert_eq!(baked, vec![true, true, false]);
}

#[cfg(feature = "app")]
#[test]
fn greybox_colors_are_linearized_and_meshes_match_the_shape() {
    let linear = srgb_to_linear(Vec4::new(0.0, 0.5, 1.0, 0.7));
    assert_eq!(linear.x, 0.0);
    assert!((linear.y - 0.2140).abs() < 1e-3);
    assert!((linear.z - 1.0).abs() < 1e-6);
    assert_eq!(linear.w, 0.7);

    let cube = boxed(Vec3::new(2.0, 3.0, 4.0));
    assert_eq!(greybox_mesh(&cube).vertices.len(), 24);
    assert_eq!(greybox_faces_mesh(&cube, [true, false, false, false, true, false]).vertices.len(), 8);
    let ball = Greybox { shape: GreyboxShape::Sphere, ..cube };
    assert!(greybox_mesh(&ball).vertices.len() > 24);
}

#[cfg(feature = "app")]
#[test]
fn greybox_faces_are_grouped_by_their_look() {
    let (library, rooms) = surface_setup();
    let mut wall = boxed(Vec3::splat(2.0));
    wall.surface = Some("brick".to_owned());
    wall.faces[GreyboxFace::PosX as usize] = Some("plaster".to_owned());

    let pieces = greybox_pieces(&wall, &GlobalTransform::default(), &rooms, &library);

    assert_eq!(pieces.len(), 3);
    let faces_of = |id: &str| {
        pieces
            .iter()
            .find(|piece| piece.look == GreyboxLook::Surface(id.to_owned()))
            .map(|piece| piece.part.clone())
    };
    assert_eq!(faces_of("plaster"), Some(GreyboxPart::Faces([true, false, false, false, false, false])));
    assert_eq!(faces_of("wallpaper"), Some(GreyboxPart::Faces([false, false, false, false, true, false])));
    assert_eq!(faces_of("brick"), Some(GreyboxPart::Faces([false, true, true, true, false, true])));
}

#[cfg(feature = "app")]
#[test]
fn walls_under_a_trim_split_into_an_anchored_body_and_a_fitted_band() {
    use xastge::mesh::SideBand;

    let (library, mut rooms) = surface_setup();
    rooms[0].0.trim = Some("plaster".to_owned());
    rooms[0].0.trim_height = 0.5;
    let wall = boxed(Vec3::new(2.0, 4.0, 2.0));

    let pieces = greybox_pieces(&wall, &GlobalTransform::default(), &rooms, &library);
    let bands: Vec<&GreyboxPiece> = pieces.iter().filter(|piece| matches!(piece.part, GreyboxPart::Band(_))).collect();

    assert_eq!(bands.len(), 2);
    assert_eq!(bands[0].look, GreyboxLook::Anchored("wallpaper".to_owned()));
    assert_eq!(
        bands[0].part,
        GreyboxPart::Band(WallBand {
            face: GreyboxFace::PosZ,
            band: SideBand { bottom: -2.0, top: 1.5, v_bottom: 3.5, v_top: 0.0 },
        })
    );
    assert_eq!(bands[1].look, GreyboxLook::Trim("plaster".to_owned()));
    assert_eq!(
        bands[1].part,
        GreyboxPart::Band(WallBand {
            face: GreyboxFace::PosZ,
            band: SideBand { bottom: 1.5, top: 2.0, v_bottom: 1.0, v_top: 0.0 },
        })
    );
    assert!(band_mesh(&wall, match &bands[1].part {
        GreyboxPart::Band(band) => band,
        GreyboxPart::Faces(_) => unreachable!(),
    })
    .vertices
    .iter()
    .all(|vertex| vertex.position.y >= 1.5 && vertex.position.z == 1.0));
}

#[cfg(feature = "app")]
#[test]
fn walls_below_the_trim_keep_their_whole_faces() {
    let (library, mut rooms) = surface_setup();
    rooms[0].0.trim = Some("plaster".to_owned());
    rooms[0].0.trim_height = 0.5;

    let pieces = greybox_pieces(&boxed(Vec3::splat(2.0)), &GlobalTransform::default(), &rooms, &library);

    assert!(pieces.iter().all(|piece| matches!(piece.part, GreyboxPart::Faces(_))));
}

fn boxed(size: Vec3) -> Greybox {
    Greybox {
        shape:   GreyboxShape::Box,
        size,
        color:   GreyboxColor::Dark,
        surface: None,
        faces:   Default::default(),
    }
}

fn surface_setup() -> (SurfaceLibrary, Vec<(Room, GlobalTransform)>) {
    let surface = |id: &str| json!({ "id": id, "tile": [1.0, 1.0], "color": format!("{id}.jpg") });
    let text = json!({
        "version": 1,
        "surfaces": [surface("brick"), surface("plaster"), surface("wallpaper"), surface("parquet")],
    })
    .to_string();
    let library = SurfaceLibrary::parse(&text, std::path::Path::new("assets")).expect("surfaces parse");

    let room = Room {
        size:        Vec3::splat(4.0),
        walls:       Some("wallpaper".to_owned()),
        floor:       Some("parquet".to_owned()),
        ceiling:     None,
        trim:        None,
        trim_height: 0.0,
    };
    (library, vec![(room, GlobalTransform(Mat4::from_translation(Vec3::new(0.0, 0.0, 3.0))))])
}

#[test]
fn surface_library_resolves_paths_under_the_asset_root() {
    let text = r#"{ "version": 1, "surfaces": [
        { "id": "plaster", "name": "Old plaster", "tile": [2.0, 1.5], "color": "surfaces/plaster/color.jpg",
          "normal": "surfaces/plaster/normal.jpg" }
    ] }"#;
    let library = SurfaceLibrary::parse(text, std::path::Path::new("assets")).expect("surfaces parse");
    let plaster = library.get("plaster").expect("plaster is listed");

    assert_eq!(plaster.name, "Old plaster");
    assert_eq!(plaster.tile, Vec2::new(2.0, 1.5));
    assert_eq!(plaster.color, PathBuf::from("assets/surfaces/plaster/color.jpg"));
    assert_eq!(plaster.normal, Some(PathBuf::from("assets/surfaces/plaster/normal.jpg")));
    assert_eq!(plaster.roughness, None);
    assert!(library.get("brick").is_none());
}

#[test]
fn surfaces_read_their_relief() {
    let text = r#"{ "version": 1, "surfaces": [
        { "id": "brick", "tile": [1.0, 1.0], "color": "brick/color.png", "height": "brick/height.png", "depth": 0.03 },
        { "id": "tiles", "tile": [1.0, 1.0], "color": "tiles/color.png", "height": "tiles/height.png" },
        { "id": "paint", "tile": [1.0, 1.0], "color": "paint/color.png" }
    ] }"#;
    let library = SurfaceLibrary::parse(text, std::path::Path::new("assets")).expect("surfaces parse");
    let surface = |id: &str| library.get(id).expect("listed").clone();

    assert_eq!(surface("brick").height, Some(PathBuf::from("assets/brick/height.png")));
    assert_eq!(surface("brick").depth, 0.03);
    assert_eq!(surface("tiles").depth, SURFACE_DEPTH);
    assert_eq!(surface("paint").height, None);
}

#[test]
fn greybox_surfaces_and_faces_are_read() {
    let mut node = kebab("a", json!([]));
    node["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "surface": "brick", "faces": { "+z": "plaster", "-x": "" } });
    let mut bad = kebab("b", json!([]));
    bad["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "faces": { "+w": "plaster" } });

    let scene = scene(json!([0, 1]), json!([node, bad]));
    let greybox = scene.nodes[0].greybox.as_ref().expect("greybox is read");

    assert_eq!(greybox.surface.as_deref(), Some("brick"));
    assert_eq!(greybox.face_surface(GreyboxFace::PosZ), Some("plaster"));
    assert_eq!(greybox.face_surface(GreyboxFace::NegX), None);
    assert!(scene.nodes[1].greybox_issue.as_deref().is_some_and(|issue| issue.contains("+w")));
}

#[test]
fn faces_take_their_own_surface_then_the_room_then_the_box() {
    let (library, rooms) = surface_setup();
    let mut wall = boxed(Vec3::splat(2.0));
    wall.surface = Some("brick".to_owned());
    wall.faces[GreyboxFace::PosX as usize] = Some("plaster".to_owned());
    wall.faces[GreyboxFace::NegX as usize] = Some("missing".to_owned());
    let at = GlobalTransform::default();

    assert_eq!(face_surface(&wall, GreyboxFace::PosX, &at, &rooms, &library), Some("plaster"));
    assert_eq!(face_surface(&wall, GreyboxFace::PosZ, &at, &rooms, &library), Some("wallpaper"));
    assert_eq!(face_surface(&wall, GreyboxFace::NegZ, &at, &rooms, &library), Some("brick"));
    assert_eq!(face_surface(&wall, GreyboxFace::NegX, &at, &rooms, &library), Some("brick"));

    let mut slab = boxed(Vec3::new(4.0, 0.5, 4.0));
    slab.surface = Some("brick".to_owned());
    let below = GlobalTransform(Mat4::from_translation(Vec3::new(0.0, -2.0, 3.0)));
    assert_eq!(face_surface(&slab, GreyboxFace::PosY, &below, &rooms, &library), Some("parquet"));
    assert_eq!(face_surface(&slab, GreyboxFace::NegY, &below, &rooms, &library), Some("brick"));
}

#[test]
fn rooms_take_their_volume_from_the_greybox_and_unknown_surfaces_are_reported() {
    let mut hall = node(
        "hall",
        [0.0; 3],
        json!([
            { "id": "room", "params": { "walls": "plaster", "floor": "", "ceiling": "", "trim": "", "trim_height": 0.6 } },
            { "id": "no_volume", "params": {} }
        ]),
    );
    hall["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "size": [6.0, 3.0, 4.0] });
    let mut wall = node("wall", [0.0; 3], json!([]));
    wall["extras"]["kebab"]["greybox"] = json!({ "shape": "box", "surface": "brick" });

    let world = world();
    let report = spawn_scene(&world, &scene(json!([0, 1]), json!([hall, wall])), Transform::default());

    let room = world.entity_from_id(report.entities[0]).cloned::<&Room>();
    assert_eq!(room.size, Vec3::new(6.0, 3.0, 4.0));
    assert_eq!(room.walls, None);
    assert_eq!(room.trim, None);
    assert_eq!(room.trim_height, 0.6);
    assert!(report.issues.iter().any(|issue| issue.node == "hall" && issue.message.contains("unknown surface `plaster`")));
    assert!(report.issues.iter().any(|issue| issue.node == "wall" && issue.message.contains("unknown surface `brick`")));
}
