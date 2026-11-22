use glam::{Mat4, Quat, Vec3};
use xastge::{math::GlobalTransform, terrain::Footprint, world::*};

fn placement() -> GlobalTransform {
    GlobalTransform(Mat4::from_rotation_translation(Quat::from_rotation_y(-30f32.to_radians()), Vec3::new(0.0, 100.0, 0.0)))
}

fn town() -> Location {
    Location {
        footprint: Footprint::Rect { width: 200.0, depth: 120.0 },
        constraints: Constraints {
            max_slope_degrees: Some(6.0),
            elevation: Some(50.0..=300.0),
            river_within: Some(300.0),
            road_access: true,
        },
    }
}

fn path(points: &[[f32; 3]], width: f32) -> WorldPath {
    WorldPath { points: points.iter().map(|p| Vec3::from_array(*p)).collect(), width }
}

fn roads() -> Vec<WorldPath> {
    vec![path(&[[-900.0, 0.0, 0.0], [0.0, 0.0, 10.0]], 8.0)]
}

fn rivers() -> Vec<WorldPath> {
    vec![path(&[[-900.0, 0.0, 200.0], [900.0, 0.0, 250.0]], 20.0)]
}

#[test]
fn flat_ground_satisfies_the_town() {
    assert!(town().check(&placement(), &roads(), &rivers(), 8.0, |_| 120.0).is_empty());
}

#[test]
fn steep_low_ground_is_reported() {
    let violations = town().check(&placement(), &roads(), &rivers(), 8.0, |p| p.x * 0.5 - 100.0);

    assert!(violations.iter().any(|v| matches!(v, Violation::TooSteep { .. })));
    assert!(violations.iter().any(|v| matches!(v, Violation::TooLow { .. })));
}

#[test]
fn missing_road_and_river_are_reported() {
    let violations = town().check(&placement(), &[], &[], 8.0, |_| 120.0);

    assert!(violations.contains(&Violation::NoRoadAccess));
    assert!(violations.iter().any(|v| matches!(v, Violation::NoRiverNearby { .. })));
}

fn yard(constraints: Constraints) -> Location {
    Location { footprint: Footprint::Rect { width: 200.0, depth: 120.0 }, constraints }
}

fn origin() -> GlobalTransform {
    GlobalTransform(Mat4::from_translation(Vec3::new(0.0, 100.0, 0.0)))
}

#[test]
fn a_road_beside_the_footprint_does_not_reach_it() {
    let yard = yard(Constraints { road_access: true, ..Default::default() });
    let beside = path(&[[105.0, 0.0, -300.0], [105.0, 0.0, 300.0]], 8.0);
    let touching = path(&[[103.0, 0.0, -300.0], [103.0, 0.0, 300.0]], 8.0);

    assert!(yard.check(&origin(), &[beside], &[], 8.0, |_| 120.0).contains(&Violation::NoRoadAccess));
    assert!(yard.check(&origin(), &[touching], &[], 8.0, |_| 120.0).is_empty());
}

#[test]
fn rivers_are_measured_from_the_footprint_edge() {
    let yard = yard(Constraints { river_within: Some(50.0), ..Default::default() });
    let close = path(&[[-500.0, 0.0, 105.0], [500.0, 0.0, 105.0]], 20.0);
    let far = path(&[[-500.0, 0.0, 200.0], [500.0, 0.0, 200.0]], 20.0);

    assert!(yard.check(&origin(), &[], &[close], 8.0, |_| 120.0).is_empty());
    let violations = yard.check(&origin(), &[], &[far], 8.0, |_| 120.0);
    assert!(matches!(violations[..], [Violation::NoRiverNearby { distance, .. }] if (distance - 130.0).abs() < 1e-3));
}
