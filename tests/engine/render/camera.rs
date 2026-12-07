use glam::{Mat4, Vec3};
use xastge::{
    math::GlobalTransform,
    render::camera::{Camera, MainView, PerspectiveCamera, build_perspective_uniform},
};

#[test]
fn the_main_view_sees_through_its_camera() {
    let camera = Camera { near: 0.5, far: 900.0 };
    let projection = PerspectiveCamera { exposure: 1.7, ..PerspectiveCamera::default() };
    let transform = GlobalTransform(Mat4::from_translation(Vec3::new(3.0, 40.0, -2.0)));

    let view = MainView::new(&camera, &projection, &transform);

    assert_eq!(view.position, Vec3::new(3.0, 40.0, -2.0));
    assert_eq!(view.exposure, 1.7);
    assert_eq!(view.view_proj, build_perspective_uniform(&camera, &projection, &transform).view_proj);
}

#[test]
fn without_a_camera_the_view_is_neutral() {
    let view = MainView::default();
    assert_eq!(view.exposure, 1.0);
    assert_eq!(view.view_proj, Mat4::IDENTITY);
}
