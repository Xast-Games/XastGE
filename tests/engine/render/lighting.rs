use glam::{Mat4, Quat, Vec3, Vec4};
use xastge::{
    light::{Cone, LightSource, Sunlight},
    math::GlobalTransform,
    render::lighting::*,
};

fn at(position: Vec3) -> GlobalTransform {
    GlobalTransform(Mat4::from_translation(position))
}

fn lamp(range: f32) -> LightSource {
    LightSource { color: Vec3::ONE, intensity: 1000.0, range, cone: None, baked: true }
}

fn sun() -> Sunlight {
    Sunlight { color: Vec3::new(1.0, 0.9, 0.8), strength: 1.5, shadows: true, radius_degrees: 0.5 }
}

fn facing(direction: Vec3) -> GlobalTransform {
    GlobalTransform(Mat4::from_quat(Quat::from_rotation_arc(Vec3::Z, direction.normalize())))
}

fn project(cascade: &ShadowCascade, p: Vec3) -> Vec3 {
    let clip = cascade.view_proj * p.extend(1.0);
    clip.truncate() / clip.w
}

#[test]
fn environment_and_lights_are_packed() {
    let environment = LitEnvironment::default();
    let uniform = LightsUniform::new(&environment, Vec3::ZERO, &[(lamp(10.0), at(Vec3::new(1.0, 2.0, 3.0)))]);

    assert_eq!(uniform.count.x, 1);
    assert_eq!(uniform.ambient.x, environment.ambient);
    assert_eq!(uniform.fog, Vec4::new(environment.fog_density, environment.fog_height, environment.fog_falloff, 0.0));
    assert_eq!(uniform.lights[0].position, Vec3::new(1.0, 2.0, 3.0).extend(10.0));
    assert_eq!(uniform.lights[0].color.w, 1000.0 * INTENSITY_SCALE);
    assert_eq!(uniform.lights[0].cone.z, 0.0);
    assert_eq!(uniform.features.x, 1);
}

#[test]
fn parallax_can_be_switched_off() {
    let flat = LitEnvironment { parallax: false, ..LitEnvironment::default() };

    assert_eq!(LightsUniform::new(&flat, Vec3::ZERO, &[]).features.x, 0);
}

#[test]
fn detail_occlusion_can_be_switched_off() {
    let plain = LitEnvironment { detail_occlusion: false, ..LitEnvironment::default() };

    assert_eq!(LightsUniform::new(&LitEnvironment::default(), Vec3::ZERO, &[]).features.y, 1);
    assert_eq!(LightsUniform::new(&plain, Vec3::ZERO, &[]).features.y, 0);
}

#[test]
fn the_shadow_filter_reaches_the_shader() {
    let filtered = |filter| SunUniform::new(&sun(), &facing(Vec3::Y), &ShadowSettings { filter, ..ShadowSettings::default() }, Vec3::ZERO).shadows.x;

    assert_eq!(filtered(ShadowFilter::Off), 0.0);
    assert_eq!(filtered(ShadowFilter::Soft), 1.0);
    assert_eq!(filtered(ShadowFilter::Hard), 2.0);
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
    assert_eq!(u.shadows.x, 1.0);
    assert_eq!(u.shadows.y, 1.0 / SHADOW_RESOLUTION as f32);
}

#[test]
fn no_sun_means_no_direct_light_and_no_shadows() {
    let u = SunUniform::none();
    assert_eq!(u.sun.w, 0.0);
    assert_eq!(u.shadows.x, 0.0);
}

#[test]
fn focus_lands_in_the_middle_of_every_cascade() {
    let placement = facing(Vec3::new(0.45, 0.8, 0.3));
    let focus = Vec3::new(1234.0, 50.0, -777.0);
    let u = SunUniform::new(&sun(), &placement, &ShadowSettings::default(), focus);

    for cascade in &u.cascades {
        let ndc = project(cascade, focus);
        assert!(ndc.x.abs() < 0.01 && ndc.y.abs() < 0.01, "{ndc:?}");
        assert!((0.0..1.0).contains(&ndc.z), "{ndc:?}");
    }
}

#[test]
fn cascades_grow_away_from_the_camera() {
    let settings = ShadowSettings::default();
    let u = SunUniform::new(&sun(), &facing(Vec3::Y), &settings, Vec3::ZERO);
    let texels: Vec<f32> = u.cascades.iter().map(|c| c.offsets.z).collect();
    assert!(texels.windows(2).all(|pair| pair[0] < pair[1]), "{texels:?}");

    let far = Vec3::new(settings.extents[1] * 1.5, 0.0, 0.0);
    let inside = |cascade: &ShadowCascade| {
        let ndc = project(cascade, far);
        ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0
    };
    assert!(!inside(&u.cascades[0]));
    assert!(!inside(&u.cascades[1]));
    assert!(inside(&u.cascades[2]));
}

#[test]
fn points_toward_the_sun_are_closer_to_the_light() {
    let direction = Vec3::new(0.45, 0.8, 0.3).normalize();
    let u = SunUniform::new(&sun(), &facing(direction), &ShadowSettings::default(), Vec3::ZERO);

    for cascade in &u.cascades {
        let ground = project(cascade, Vec3::ZERO);
        let raised = project(cascade, direction * 500.0);
        assert!(raised.z < ground.z);
    }
}

#[test]
fn shadow_offsets_are_measured_in_texels() {
    let direction = Vec3::new(0.45, 0.8, 0.3).normalize();
    let settings = ShadowSettings::default();
    let u = SunUniform::new(&sun(), &facing(direction), &settings, Vec3::ZERO);

    for (cascade, extent) in u.cascades.iter().zip(settings.extents) {
        let texel = 2.0 * extent / SHADOW_RESOLUTION as f32;
        assert!((cascade.offsets.z - texel).abs() < 1e-6);
        assert!((cascade.offsets.y - settings.normal_offset_texels * texel).abs() < 1e-6);

        let ground = project(cascade, Vec3::ZERO);
        let lifted = project(cascade, direction * settings.depth_bias_texels * texel * 1000.0);
        let shift = (ground.z - lifted.z) / 1000.0;
        assert!((shift - cascade.offsets.x).abs() < cascade.offsets.x * 1e-3, "{shift} vs {}", cascade.offsets.x);
    }
}

#[test]
fn snapping_keeps_the_focus_within_one_texel() {
    let placement = facing(Vec3::new(0.45, 0.8, 0.3));
    let texel_ndc = 2.0 / SHADOW_RESOLUTION as f32;

    for x in [0.0, 13.7, 999.9, -4321.2] {
        let focus = Vec3::new(x, 3.0, x * 0.5);
        let u = SunUniform::new(&sun(), &placement, &ShadowSettings::default(), focus);
        for cascade in &u.cascades {
            let ndc = project(cascade, focus);
            assert!(ndc.x.abs() <= texel_ndc && ndc.y.abs() <= texel_ndc, "{ndc:?}");
        }
    }
}

#[test]
fn environment_matches_the_shader_layout() {
    assert_eq!(size_of::<EnvironmentUniform>(), 3 * 16);
    assert_eq!(size_of::<LightsUniform>(), 4 * 16 + MAX_LIGHTS * size_of::<GpuLight>());
    assert_eq!(size_of::<SunUniform>(), SHADOW_CASCADES * 80 + 3 * 16);
}

#[test]
fn shared_wgsl_follows_the_rust_limits() {
    let source = lights_wgsl();
    assert!(source.contains(&format!("const CASCADES: u32 = {SHADOW_CASCADES}u;")));
    assert!(source.contains(&format!("const MAX_LIGHTS: u32 = {MAX_LIGHTS}u;")));
}

#[test]
fn lightmap_records_match_the_shader_layout() {
    assert_eq!(size_of::<LightmapFace>(), 3 * 16);
    assert_eq!(size_of::<InstanceUniform>(), 80);
    assert!(size_of::<InstanceUniform>() <= 128);

    let source = lights_wgsl();
    assert!(source.contains(&format!("const LIGHTMAP_FACES: u32 = {LIGHTMAP_FACES}u;")));
    assert!(source.contains(&format!("const NO_LIGHTMAP: u32 = {NO_LIGHTMAP}u;")));
}

#[test]
fn instances_without_a_slot_skip_the_lightmap() {
    let transform = at(Vec3::new(1.0, 2.0, 3.0));

    let plain = InstanceUniform::new(&transform, None);
    let baked = InstanceUniform::new(&transform, Some(&LightmapSlot { base: 12 }));

    assert_eq!(plain.transform, transform.matrix());
    assert_eq!(plain.lightmap.x, NO_LIGHTMAP);
    assert_eq!(baked.lightmap.x, 12);
}

#[test]
fn lamp_irradiance_follows_the_shader_falloff() {
    let bulb = GpuLight::new(&lamp(10.0), &at(Vec3::new(0.0, 2.0, 0.0)));

    let below = bulb.irradiance(Vec3::ZERO, Vec3::Y);
    let fade = 1.0 - (2.0f32 / 10.0).powi(4);
    let expected = 1000.0 * INTENSITY_SCALE * fade * fade / 4.0;
    assert!((below.x - expected).abs() < 1e-5, "{below} vs {expected}");

    assert_eq!(bulb.irradiance(Vec3::ZERO, Vec3::NEG_Y), Vec3::ZERO);
    assert_eq!(bulb.irradiance(Vec3::new(0.0, -9.0, 0.0), Vec3::Y), Vec3::ZERO);
    assert!(bulb.irradiance(Vec3::ZERO, Vec3::X).x.abs() < 1e-6);
}

#[test]
fn spot_lamps_stay_dark_outside_their_cone() {
    let spot = LightSource { cone: Some(Cone { inner_degrees: 25.0, outer_degrees: 35.0 }), ..lamp(10.0) };
    let placement = GlobalTransform(Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0)) * Mat4::from_quat(Quat::from_rotation_x(-90f32.to_radians())));
    let gpu = GpuLight::new(&spot, &placement);

    assert!(gpu.irradiance(Vec3::ZERO, Vec3::Y).x > 0.0);
    assert_eq!(gpu.irradiance(Vec3::new(3.0, 0.0, 0.0), Vec3::Y), Vec3::ZERO);
}

#[test]
fn only_baked_lamps_are_flagged_for_lightmapped_surfaces() {
    let placement = at(Vec3::ZERO);
    let baked = GpuLight::new(&lamp(10.0), &placement);
    let flashlight = GpuLight::new(&LightSource { baked: false, ..lamp(10.0) }, &placement);
    let spot = GpuLight::new(&LightSource { cone: Some(Cone { inner_degrees: 25.0, outer_degrees: 35.0 }), baked: false, ..lamp(10.0) }, &placement);

    assert!(baked.is_baked());
    assert!(!flashlight.is_baked());
    assert!(!spot.is_baked());
    assert_eq!(spot.cone.z, 1.0);
    assert_eq!(baked.irradiance(Vec3::new(0.0, -2.0, 0.0), Vec3::Y), flashlight.irradiance(Vec3::new(0.0, -2.0, 0.0), Vec3::Y));
}

#[test]
fn the_sun_carries_its_size_for_soft_shadows() {
    let wide = Sunlight { radius_degrees: 2.0, ..sun() };
    let uniform = SunUniform::new(&wide, &facing(Vec3::Y), &ShadowSettings::default(), Vec3::ZERO);

    assert!((uniform.shadows.z - 2f32.to_radians()).abs() < 1e-7);
    assert!(SunUniform::none().shadows.z > 0.0);
    assert!(lights_wgsl().contains(&format!("const SHADOW_REACH: f32 = {SHADOW_REACH:?};")));
}
