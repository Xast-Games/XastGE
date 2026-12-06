use glam::{Mat4, Quat, Vec3};
use xastge::{
    light::{Cone, LightSource, Sunlight},
    math::GlobalTransform,
    render::lighting::*,
};

fn at(position: Vec3) -> GlobalTransform {
    GlobalTransform(Mat4::from_translation(position))
}

fn lamp(range: f32) -> LightSource {
    LightSource { color: Vec3::ONE, intensity: 1000.0, range, cone: None }
}

fn sun() -> Sunlight {
    Sunlight { color: Vec3::new(1.0, 0.9, 0.8), strength: 1.5, shadows: true }
}

fn facing(direction: Vec3) -> GlobalTransform {
    GlobalTransform(Mat4::from_quat(Quat::from_rotation_arc(Vec3::Z, direction.normalize())))
}

fn project(u: &SunUniform, p: Vec3) -> Vec3 {
    let clip = u.view_proj * p.extend(1.0);
    clip.truncate() / clip.w
}

#[test]
fn environment_and_lights_are_packed() {
    let environment = LitEnvironment::default();
    let uniform = LightsUniform::new(&environment, Vec3::ZERO, &[(lamp(10.0), at(Vec3::new(1.0, 2.0, 3.0)))]);

    assert_eq!(uniform.count.x, 1);
    assert_eq!(uniform.sky, environment.sky.extend(environment.ambient));
    assert_eq!(uniform.fog, environment.fog_color.extend(environment.fog_density));
    assert_eq!(uniform.lights[0].position, Vec3::new(1.0, 2.0, 3.0).extend(10.0));
    assert_eq!(uniform.lights[0].color.w, 1000.0 * INTENSITY_SCALE);
    assert_eq!(uniform.lights[0].cone.z, 0.0);
}

#[test]
fn only_the_nearest_lights_fit() {
    let mut lights: Vec<_> = (0..MAX_LIGHTS).map(|i| (lamp(10.0), at(Vec3::new(500.0 + i as f32, 0.0, 0.0)))).collect();
    lights.push((lamp(10.0), at(Vec3::new(5.0, 0.0, 0.0))));
    lights.push((lamp(0.0), at(Vec3::ZERO)));

    let uniform = LightsUniform::new(&LitEnvironment::default(), Vec3::ZERO, &lights);

    assert_eq!(uniform.count.x as usize, MAX_LIGHTS);
    assert_eq!(uniform.lights[0].position.x, 5.0);
    assert!(uniform.lights.iter().all(|l| l.position.w > 0.0));
}

#[test]
fn spot_lights_point_down_their_negative_z() {
    let spot = LightSource { cone: Some(Cone { inner_degrees: 25.0, outer_degrees: 35.0 }), ..lamp(10.0) };
    let placement = GlobalTransform(Mat4::from_quat(Quat::from_rotation_x(-90f32.to_radians())));

    let gpu = LightsUniform::new(&LitEnvironment::default(), Vec3::ZERO, &[(spot, placement)]).lights[0];

    assert!((gpu.direction.truncate() - Vec3::NEG_Y).length() < 1e-5);
    assert_eq!(gpu.cone.z, 1.0);
    assert!((gpu.cone.x - 25f32.to_radians().cos()).abs() < 1e-6);
    assert!((gpu.cone.y - 35f32.to_radians().cos()).abs() < 1e-6);
}

#[test]
fn the_sun_shines_along_its_negative_z() {
    let direction = Vec3::new(0.45, 0.8, 0.3).normalize();
    let u = SunUniform::new(&sun(), &facing(direction), &ShadowSettings::default(), Vec3::ZERO);

    assert!((u.sun.truncate() - direction).length() < 1e-5);
    assert_eq!(u.sun.w, 1.5);
    assert_eq!(u.color.truncate(), sun().color);
    assert_eq!(u.params.w, 1.0);
}

#[test]
fn no_sun_means_no_direct_light_and_no_shadows() {
    let u = SunUniform::none();
    assert_eq!(u.sun.w, 0.0);
    assert_eq!(u.params.w, 0.0);
}

#[test]
fn focus_lands_in_the_middle_of_the_shadow_map() {
    let placement = facing(Vec3::new(0.45, 0.8, 0.3));
    let u = SunUniform::new(&sun(), &placement, &ShadowSettings::default(), Vec3::new(1234.0, 50.0, -777.0));
    let ndc = project(&u, Vec3::new(1234.0, 0.0, -777.0));

    assert!(ndc.x.abs() < 0.01 && ndc.y.abs() < 0.01, "{ndc:?}");
    assert!((0.0..1.0).contains(&ndc.z), "{ndc:?}");
}

#[test]
fn points_toward_the_sun_are_closer_to_the_light() {
    let direction = Vec3::new(0.45, 0.8, 0.3).normalize();
    let u = SunUniform::new(&sun(), &facing(direction), &ShadowSettings::default(), Vec3::ZERO);

    let ground = project(&u, Vec3::ZERO);
    let raised = project(&u, direction * 500.0);
    assert!(raised.z < ground.z);
}

#[test]
fn shadow_offsets_are_measured_in_the_world() {
    let direction = Vec3::new(0.45, 0.8, 0.3).normalize();
    let settings = ShadowSettings::default();
    let u = SunUniform::new(&sun(), &facing(direction), &settings, Vec3::ZERO);

    let ground = project(&u, Vec3::ZERO);
    let lifted = project(&u, direction * settings.depth_bias);
    assert!(((ground.z - lifted.z) - u.params.y).abs() < 1e-6, "{} vs {}", ground.z - lifted.z, u.params.y);

    let texel = 2.0 * settings.extent / SHADOW_RESOLUTION as f32;
    assert!((u.params.z - settings.normal_offset_texels * texel).abs() < 1e-6);
}

#[test]
fn snapping_keeps_the_focus_within_one_texel() {
    let placement = facing(Vec3::new(0.45, 0.8, 0.3));
    let texel_ndc = 2.0 / SHADOW_RESOLUTION as f32;

    for x in [0.0, 13.7, 999.9, -4321.2] {
        let focus = Vec3::new(x, 0.0, x * 0.5);
        let u = SunUniform::new(&sun(), &placement, &ShadowSettings::default(), focus);
        let ndc = project(&u, focus);
        assert!(ndc.x.abs() <= texel_ndc && ndc.y.abs() <= texel_ndc, "{ndc:?}");
    }
}
