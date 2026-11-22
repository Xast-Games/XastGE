use flecs_ecs::prelude::*;
use glam::{Mat4, Quat, Vec2, Vec3};
use xastge::{
    Update,
    math::{GlobalTransform, Transform, TransformModule},
};

fn world() -> World {
    let world = World::new();
    world.import::<TransformModule>();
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

fn at(x: f32, y: f32, z: f32) -> Transform {
    Transform { translation: Vec3::new(x, y, z), ..Default::default() }
}

fn global(entity: EntityView<'_>) -> Vec3 {
    entity.cloned::<&GlobalTransform>().translation()
}

#[test]
fn transforms_come_with_a_global_transform() {
    let world = world();
    let entity = world.entity().set(at(1.0, 2.0, 3.0));

    assert!(entity.has(GlobalTransform::id()));
}

#[test]
fn roots_take_their_local_transform() {
    let world = world();
    let entity = world.entity().set(at(1.0, 2.0, 3.0));

    propagate(&world);

    assert!((global(entity) - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-5);
}

#[test]
fn children_compose_with_their_parents() {
    let world = world();
    let parent = world.entity().set(Transform {
        translation: Vec3::new(10.0, 0.0, 0.0),
        rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        scale: Vec3::splat(2.0),
    });
    let child = world.entity().child_of(parent).set(at(1.0, 0.0, 0.0));
    let grandchild = world.entity().child_of(child).set(at(0.0, 1.0, 0.0));

    propagate(&world);

    assert!((global(child) - Vec3::new(10.0, 0.0, -2.0)).length() < 1e-4, "{}", global(child));
    assert!((global(grandchild) - Vec3::new(10.0, 2.0, -2.0)).length() < 1e-4, "{}", global(grandchild));
    assert_eq!(child.cloned::<&Transform>(), at(1.0, 0.0, 0.0));
}

#[test]
fn moving_a_parent_moves_its_children() {
    let world = world();
    let parent = world.entity().set(at(0.0, 0.0, 0.0));
    let child = world.entity().child_of(parent).set(at(0.0, 0.0, 1.0));
    propagate(&world);

    parent.set(at(5.0, 0.0, 0.0));
    propagate(&world);

    assert!((global(child) - Vec3::new(5.0, 0.0, 1.0)).length() < 1e-5);
}

#[test]
fn entities_without_a_transform_are_skipped_in_the_chain() {
    let world = world();
    let root = world.entity().set(at(5.0, 0.0, 0.0));
    let group = world.entity().child_of(root);
    let leaf = world.entity().child_of(group).set(at(1.0, 0.0, 0.0));

    propagate(&world);

    assert!((global(leaf) - Vec3::new(6.0, 0.0, 0.0)).length() < 1e-5);
}

#[test]
fn matrices_round_trip_through_transforms() {
    let transform = Transform {
        translation: Vec3::new(1.0, -2.0, 3.0),
        rotation: Quat::from_rotation_x(0.4),
        scale: Vec3::new(1.0, 2.0, 3.0),
    };
    let back = Transform::from_matrix(transform.to_matrix());

    assert!((back.translation - transform.translation).length() < 1e-5);
    assert!((back.scale - transform.scale).length() < 1e-5);
    assert!(back.rotation.angle_between(transform.rotation) < 1e-4);
}

fn turned() -> GlobalTransform {
    GlobalTransform(Mat4::from_rotation_translation(Quat::from_rotation_y(-30f32.to_radians()), Vec3::new(10.0, 100.0, -5.0)))
}

#[test]
fn yaw_is_read_from_the_matrix() {
    assert!((turned().yaw_degrees() - 30.0).abs() < 1e-3);
}

#[test]
fn ground_points_round_trip_through_the_yaw() {
    let at = turned();
    for local in [Vec2::new(30.0, -10.0), Vec2::new(-80.0, 40.0)] {
        assert!((at.to_local_xz(at.to_world_xz(local)) - local).length() < 1e-3);
    }
    assert!((at.to_world_xz(Vec2::ZERO) - Vec2::new(10.0, -5.0)).length() < 1e-4);
}
