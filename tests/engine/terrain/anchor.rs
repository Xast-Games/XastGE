use glam::Vec2;
use xastge::terrain::Footprint;

#[test]
fn footprint_distance_is_zero_inside_and_grows_outside() {
    let rect = Footprint::Rect { width: 10.0, depth: 4.0 };
    assert_eq!(rect.distance(Vec2::new(1.0, 1.0)), 0.0);
    assert!((rect.distance(Vec2::new(8.0, 0.0)) - 3.0).abs() < 1e-5);

    let circle = Footprint::Circle { radius: 5.0 };
    assert!((circle.distance(Vec2::new(0.0, 9.0)) - 4.0).abs() < 1e-5);
}

#[test]
fn footprints_contain_their_interior() {
    let rect = Footprint::Rect { width: 10.0, depth: 4.0 };
    assert!(rect.contains(Vec2::new(4.9, 1.9)));
    assert!(!rect.contains(Vec2::new(5.1, 0.0)));

    let circle = Footprint::Circle { radius: 5.0 };
    assert!(circle.contains(Vec2::new(3.0, 3.9)));
    assert!(!circle.contains(Vec2::new(3.6, 3.6)));
}

#[test]
fn segments_are_measured_to_the_footprint_edge() {
    let rect = Footprint::Rect { width: 10.0, depth: 4.0 };
    assert_eq!(rect.distance_to_segment(Vec2::new(-20.0, 0.0), Vec2::new(20.0, 1.0)), 0.0);
    assert!((rect.distance_to_segment(Vec2::new(-20.0, 5.0), Vec2::new(20.0, 5.0)) - 3.0).abs() < 1e-5);
    assert!((rect.distance_to_segment(Vec2::new(8.0, 5.0), Vec2::new(12.0, 9.0)) - 18f32.sqrt()).abs() < 1e-4);

    let circle = Footprint::Circle { radius: 5.0 };
    assert!((circle.distance_to_segment(Vec2::new(-10.0, 7.0), Vec2::new(10.0, 7.0)) - 2.0).abs() < 1e-5);
}
