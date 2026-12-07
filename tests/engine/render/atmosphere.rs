use glam::{Mat4, Quat, Vec3, Vec4};
use xastge::{
    light::Sunlight,
    math::GlobalTransform,
    render::{atmosphere::*, lighting::{ShadowSettings, SunUniform}},
};

fn sun() -> SunUniform {
    let sunlight = Sunlight { color: Vec3::new(1.0, 0.9, 0.8), strength: 3.0, shadows: false };
    let facing = GlobalTransform(Mat4::from_quat(Quat::from_rotation_arc(Vec3::Z, Vec3::new(0.6, 0.7, -0.4).normalize())));
    SunUniform::new(&sunlight, &facing, &ShadowSettings::default(), Vec3::ZERO)
}

fn uniform_at(camera: Vec3) -> AtmosphereUniform {
    AtmosphereUniform::new(&Atmosphere::default(), &sun(), camera, Mat4::IDENTITY)
}

#[test]
fn uniforms_match_the_shader_layout() {
    assert_eq!(size_of::<AtmosphereUniform>(), 64 + 8 * 16);
    assert_eq!(size_of::<SkyEnvironment>(), 3 * 16);
}

#[test]
fn camera_altitude_is_measured_in_kilometres() {
    let uniform = uniform_at(Vec3::new(10.0, 2600.0, -5.0));
    assert_eq!(uniform.camera.truncate(), Vec3::new(10.0, 2600.0, -5.0));
    assert!((uniform.camera.w - 2.6).abs() < 1e-5);
}

#[test]
fn the_camera_never_leaves_the_atmosphere() {
    let atmosphere = Atmosphere::default();
    assert_eq!(uniform_at(Vec3::new(0.0, -50.0, 0.0)).camera.w, MIN_ALTITUDE);
    assert_eq!(uniform_at(Vec3::new(0.0, 1.0e9, 0.0)).camera.w, atmosphere.height - MIN_ALTITUDE);
}

#[test]
fn the_sky_follows_the_sun() {
    let uniform = uniform_at(Vec3::ZERO);
    assert_eq!(uniform.sun, sun().sun);
    assert_eq!(uniform.sun_color.truncate(), Vec3::new(1.0, 0.9, 0.8));
    assert!((uniform.sun_color.w - Atmosphere::default().sun_radius_degrees.to_radians()).abs() < 1e-7);
}

#[test]
fn no_sun_means_a_dark_sky() {
    let uniform = AtmosphereUniform::new(&Atmosphere::default(), &SunUniform::none(), Vec3::ZERO, Mat4::IDENTITY);
    assert_eq!(uniform.sun.w, 0.0);
    assert_eq!(uniform.sun_color.truncate(), Vec3::ZERO);
}

#[test]
fn the_planet_is_packed_for_the_shader() {
    let atmosphere = Atmosphere::default();
    let uniform = uniform_at(Vec3::ZERO);
    assert_eq!(uniform.planet, Vec4::new(
        atmosphere.planet_radius,
        atmosphere.planet_radius + atmosphere.height,
        atmosphere.ozone_width,
        atmosphere.multiple_scattering,
    ));
    assert_eq!(uniform.rayleigh, atmosphere.rayleigh_scattering.extend(atmosphere.rayleigh_height));
    assert_eq!(uniform.ozone, atmosphere.ozone_absorption.extend(atmosphere.ozone_center));
}

#[test]
fn air_scatters_blue_more_than_red() {
    let rayleigh = Atmosphere::default().rayleigh_scattering;
    assert!(rayleigh.z > rayleigh.y && rayleigh.y > rayleigh.x);
}
