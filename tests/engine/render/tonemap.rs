use xastge::render::{camera::PerspectiveCamera, tonemap::TonemapParams, types::TextureFormat};

#[test]
fn srgb_windows_encode_in_hardware() {
    assert_eq!(TonemapParams::new(1.0, TextureFormat::Bgra8UnormSrgb).encode_srgb, 0.0);
    assert_eq!(TonemapParams::new(1.0, TextureFormat::Bgra8Unorm).encode_srgb, 1.0);
}

#[test]
fn exposure_reaches_the_shader() {
    assert_eq!(TonemapParams::new(2.5, TextureFormat::Bgra8UnormSrgb).exposure, 2.5);
}

#[test]
fn cameras_start_at_neutral_exposure() {
    assert_eq!(PerspectiveCamera::default().exposure, 1.0);
    assert_eq!(PerspectiveCamera::new(60.0, 1.5).exposure, 1.0);
}
