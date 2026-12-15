use glam::{Mat4, UVec2, Vec2, Vec3, Vec4};
use xastge::render::{
    camera::{Antialiasing, JITTER_FRAMES, MainView, jitter, jitter_matrix},
    temporal::{MotionView, ResolveUniform},
};

fn moving_view() -> MainView {
    MainView {
        view_proj:          Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)) * Mat4::from_scale(Vec3::splat(2.0)),
        previous_view_proj: Mat4::from_scale(Vec3::splat(0.5)),
        jitter:             Vec2::new(0.001, -0.002),
        ..MainView::default()
    }
}

#[test]
fn jitter_stays_inside_one_pixel() {
    let size = UVec2::new(1920, 1080);
    for frame in 0..JITTER_FRAMES {
        let pixels = jitter(frame, size) * size.as_vec2() * 0.5;
        assert!(pixels.abs().max_element() < 0.5, "{pixels}");
    }
}

#[test]
fn jitter_visits_distinct_offsets_and_repeats() {
    let size = UVec2::new(800, 600);
    let offsets: Vec<Vec2> = (0..JITTER_FRAMES).map(|frame| jitter(frame, size)).collect();
    for (i, a) in offsets.iter().enumerate() {
        for b in &offsets[i + 1..] {
            assert_ne!(a, b);
        }
    }
    assert_eq!(jitter(JITTER_FRAMES, size), jitter(0, size));
}

#[test]
fn jitter_shifts_the_whole_screen() {
    let clip = jitter_matrix(Vec2::new(0.01, -0.02)) * Vec4::new(0.3, 0.4, 0.5, 2.0);

    assert!((clip - Vec4::new(0.32, 0.36, 0.5, 2.0)).abs().max_element() < 1e-6, "{clip}");
}

#[test]
fn each_view_remembers_the_last_one() {
    let size = UVec2::new(640, 480);
    let first = MainView { view_proj: Mat4::from_scale(Vec3::splat(2.0)), ..MainView::default() };
    let second = MainView { view_proj: Mat4::from_scale(Vec3::splat(3.0)), ..MainView::default() }.after(&first, size, &Antialiasing::default());

    assert_eq!(second.previous_view_proj, first.view_proj);
    assert_eq!(second.frame, first.frame + 1);
    assert_eq!(second.jitter, jitter(second.frame, size));
    assert_eq!(second.jittered(), jitter_matrix(second.jitter) * second.view_proj);
}

#[test]
fn views_hold_still_without_antialiasing() {
    let size = UVec2::new(640, 480);
    let first = MainView { frame: 5, ..MainView::default() };
    let second = MainView { view_proj: Mat4::from_scale(Vec3::splat(3.0)), ..MainView::default() }.after(&first, size, &Antialiasing { enabled: false });

    assert_eq!(second.previous_view_proj, first.view_proj);
    assert_eq!(second.frame, first.frame);
    assert_eq!(second.jitter, Vec2::ZERO);
    assert_eq!(second.noise_rotation(), first.noise_rotation());
}

#[test]
fn shadow_noise_turns_every_frame() {
    let view = |frame| MainView { frame, ..MainView::default() };

    assert_ne!(view(0).noise_rotation(), view(1).noise_rotation());
    assert_eq!(view(0).noise_rotation(), view(JITTER_FRAMES).noise_rotation());
}

#[test]
fn motion_follows_the_main_view() {
    let view = moving_view();
    let motion = MotionView::new(&view);

    assert_eq!(motion.jittered, view.jittered());
    assert_eq!(motion.current, view.view_proj);
    assert_eq!(motion.previous, view.previous_view_proj);
}

#[test]
fn resolve_undoes_the_jittered_view() {
    let view = moving_view();
    let fresh = ResolveUniform::new(&view, false);

    assert_eq!(fresh.history, 0.0);
    assert_eq!(ResolveUniform::new(&view, true).history, 1.0);
    assert_eq!(fresh.previous_view_proj, view.previous_view_proj);
    assert_eq!(fresh.jitter, view.jitter);
    assert!((fresh.inverse_view_proj * view.jittered()).abs_diff_eq(Mat4::IDENTITY, 1e-5));
}
