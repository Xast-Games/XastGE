use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use bytemuck::Zeroable;
use glam::{Mat4, UVec2, Vec2, Vec3, Vec4};
use xastge::{
    light::LightSource,
    lightmap::*,
    math::GlobalTransform,
    mesh::{CUBOID_FACES, Mesh, Vertex},
    render::lighting::{GpuLight, LIGHTMAP_FACES, LightmapFace, encode_detail_occlusion},
    task::Task,
    unwrap::Unwrapped,
};

const PATIENCE: Duration = Duration::from_secs(60);

fn wait<T: Send + 'static>(task: &Task<T>) -> Option<T> {
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        if let Some(value) = task.take() {
            return Some(value);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

fn settings() -> LightmapSettings {
    LightmapSettings {
        samples: 64,
        ..Default::default()
    }
}

fn cube(size: Vec3) -> LightmapBox {
    LightmapBox {
        size,
        scale: Vec3::ONE,
        faces: [true; LIGHTMAP_FACES],
    }
}

fn block(size: Vec3, at: Vec3, albedo: Vec3) -> Occluder {
    Occluder {
        mesh:   Mesh::cuboid_faces(size, [true; 6]),
        matrix: Mat4::from_translation(at),
        albedo,
    }
}

fn lamp(at: Vec3) -> GpuLight {
    let source = LightSource {
        color:     Vec3::ONE,
        intensity: 1000.0,
        range:     10.0,
        cone:      None,
        baked:     true,
    };
    GpuLight::new(&source, &GlobalTransform(Mat4::from_translation(at)))
}

fn lit(level: f32, variance: f32) -> Gathered {
    Gathered {
        radiance:  Vec3::splat(level),
        variance,
        direction: Vec3::ZERO,
    }
}

fn radiance(smooth: Vec<Vec<Gathered>>) -> Vec<Vec<Vec3>> {
    smooth.into_iter().map(|chart| chart.into_iter().map(|texel| texel.radiance).collect()).collect()
}

fn plane_chart(size: UVec2, corner: Vec3, u: Vec3, normal: Vec3) -> Chart {
    Chart {
        size,
        shape: ChartShape::Plane(Plane {
            corner,
            u,
            v: Vec3::new(0.0, 0.0, 0.1),
            normal,
        }),
    }
}

fn floor_chart(size: UVec2, corner: Vec3) -> Chart {
    plane_chart(size, corner, Vec3::new(0.1, 0.0, 0.0), Vec3::Y)
}

fn strip_chart(points: &[Vec3]) -> Chart {
    Chart {
        size:  UVec2::new(points.len() as u32, 1),
        shape: ChartShape::Mesh(points.iter().map(|&point| Some(Surfel { point, normal: Vec3::Y })).collect()),
    }
}

fn floor_quad(half: f32) -> Unwrapped {
    let corner = |x: f32, z: f32| Vertex {
        position: Vec3::new(x * half, 0.0, z * half),
        normal:   Vec3::Y,
        texcoord: Vec2::ZERO,
        lightmap: Vec2::new(x * 0.5 + 0.5, z * 0.5 + 0.5),
    };
    Unwrapped {
        mesh: Mesh {
            vertices: vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)],
            indices:  vec![0, 2, 1, 0, 3, 2],
        },
        size: UVec2::splat(20),
    }
}

fn halves(size: UVec2, variance: f32) -> Vec<Gathered> {
    (0..size.element_product())
        .map(|i| lit(if i % size.x < size.x / 2 { 0.0 } else { 1.0 }, variance))
        .collect()
}

fn open() -> Tracer {
    Tracer::new(&[], SkyCapture::uniform(Vec3::ZERO), SunLight::none(), &[])
}

fn uv_of(record: &LightmapFace, point: Vec3) -> Vec2 {
    Vec2::new(point.dot(record.u.truncate()) + record.u.w, point.dot(record.v.truncate()) + record.v.w)
}

#[test]
fn faces_get_one_texel_per_ten_centimetres() {
    let item = cube(Vec3::new(2.0, 0.5, 1.0));
    let settings = LightmapSettings::default();

    assert_eq!(item.texels(2, &settings), UVec2::new(20, 10));
    assert_eq!(item.texels(0, &settings), UVec2::new(10, 5));
}

#[test]
fn scaled_boxes_get_more_texels() {
    let item = LightmapBox {
        scale: Vec3::new(2.0, 1.0, 1.0),
        ..cube(Vec3::new(2.0, 0.5, 1.0))
    };

    assert_eq!(item.texels(2, &LightmapSettings::default()), UVec2::new(40, 10));
}

#[test]
fn huge_faces_are_capped() {
    let settings = LightmapSettings::default();
    let item = cube(Vec3::new(1000.0, 1.0, 1000.0));

    assert_eq!(item.texels(2, &settings), UVec2::splat(settings.max_face_texels));
}

#[test]
fn packed_faces_stay_apart() {
    let settings = LightmapSettings::default();
    let boxes = [
        cube(Vec3::new(2.0, 0.5, 1.0)),
        LightmapBox {
            faces: [true, false, true, false, false, false],
            ..cube(Vec3::splat(0.3))
        },
    ];
    let layout = LightmapLayout::pack(&boxes, &[], &settings).expect("Two small boxes fit");

    assert_eq!(layout.rects.len(), 2);
    assert!(layout.rects[1][1].is_none());
    assert!(layout.rects[1][3].is_none());

    let gutter = UVec2::splat(settings.gutter);
    let padded: Vec<(UVec2, UVec2)> = layout.rects
        .iter()
        .flatten()
        .flatten()
        .map(|rect| (rect.origin - gutter, rect.origin + rect.size + gutter))
        .collect();
    assert_eq!(padded.len(), 8);
    for (index, (low, high)) in padded.iter().enumerate() {
        assert!(high.x <= layout.size.x && high.y <= layout.size.y);
        for (other_low, other_high) in &padded[index + 1..] {
            let apart = high.x <= other_low.x || other_high.x <= low.x || high.y <= other_low.y || other_high.y <= low.y;
            assert!(apart, "{low}..{high} overlaps {other_low}..{other_high}");
        }
    }
}

#[test]
fn scenes_too_large_for_the_atlas_do_not_pack() {
    let settings = LightmapSettings {
        max_size: 256,
        ..Default::default()
    };

    assert!(LightmapLayout::pack(&[cube(Vec3::splat(100.0))], &[], &settings).is_none());
}

#[test]
fn empty_scenes_pack_into_one_texel() {
    let layout = LightmapLayout::pack(&[], &[], &LightmapSettings::default()).expect("Nothing always fits");

    assert_eq!(layout.size.y, 1);
    assert!(layout.faces(&[]).is_empty());
}

#[test]
fn face_records_hit_texel_centres() {
    let item = cube(Vec3::new(2.0, 0.5, 1.0));
    let layout = LightmapLayout::pack(&[item], &[], &LightmapSettings::default()).expect("One box fits");
    let records = layout.faces(&[item]);
    assert_eq!(records.len(), LIGHTMAP_FACES);

    for (face, record) in records.iter().enumerate() {
        let rect = layout.rects[0][face].expect("All faces are visible");
        assert_eq!(record.normal.truncate(), CUBOID_FACES[face][0]);
        for texel in [UVec2::ZERO, rect.size - 1, UVec2::new(rect.size.x / 2, 0)] {
            let point = item.texel_point(face, rect, texel);
            let normal = CUBOID_FACES[face][0];
            assert!((point.dot(normal) - item.extent(normal) * 0.5).abs() < 1e-5);

            let at = uv_of(record, point) * layout.size.as_vec2();
            let expected = (rect.origin + texel).as_vec2() + 0.5;
            assert!((at - expected).abs().max_element() < 1e-3, "face {face} texel {texel}: {at} vs {expected}");
        }
    }
}

#[test]
fn hidden_faces_have_empty_records() {
    let item = LightmapBox {
        faces: [false, false, true, false, false, false],
        ..cube(Vec3::ONE)
    };
    let layout = LightmapLayout::pack(&[item], &[], &LightmapSettings::default()).expect("One face fits");
    let records = layout.faces(&[item]);

    assert_eq!(records[0], LightmapFace::zeroed());
    assert_eq!(records[2].normal, Vec4::new(0.0, 1.0, 0.0, 0.0));
}

#[test]
fn sky_lookup_matches_the_shader_mapping() {
    assert!((sky_uv(Vec3::Y).y - 1.0).abs() < 1e-5);
    assert!(sky_uv(Vec3::NEG_Y).y.abs() < 1e-5);
    assert!((sky_uv(Vec3::X) - Vec2::splat(0.5)).abs().max_element() < 1e-5);
}

#[test]
fn sky_capture_reads_half_floats() {
    let texels = vec![Vec3::new(1.0, 2.0, 0.5); 4];
    let bytes = encode_rgba16f(&texels);
    assert_eq!(bytes.len(), 4 * 8);

    let sky = SkyCapture::from_rgba16f(UVec2::new(2, 2), &bytes);
    assert_eq!(sky.texels, texels);
    assert_eq!(sky.radiance(Vec3::new(0.3, 0.8, -0.2).normalize()), Vec3::new(1.0, 2.0, 0.5));
}

#[test]
fn samples_cover_the_hemisphere() {
    for index in 0..64 {
        let xi = hammersley(index, 64);
        assert!(xi.cmpge(Vec2::ZERO).all() && xi.cmplt(Vec2::ONE).all());

        let normal = Vec3::new(0.2, 0.9, -0.3).normalize();
        let dir = cosine_direction(xi, normal);
        assert!((dir.length() - 1.0).abs() < 1e-4);
        assert!(dir.dot(normal) >= -1e-4);
    }
}

#[test]
fn open_sky_gives_its_irradiance() {
    let tracer = Tracer::new(&[], SkyCapture::uniform(Vec3::splat(2.0)), SunLight::none(), &[]);
    let gathered = tracer.gather(Vec3::ZERO, Vec3::Y, &settings(), 7).expect("Nothing blocks the sky");

    assert!((gathered.radiance - Vec3::splat(2.0)).abs().max_element() < 1e-4);
    assert!(gathered.variance < 1e-6);
}

#[test]
fn a_roof_blocks_the_sky() {
    let roof = block(Vec3::new(20.0, 0.2, 20.0), Vec3::new(0.0, 2.0, 0.0), Vec3::ZERO);
    let tracer = Tracer::new(&[roof], SkyCapture::uniform(Vec3::ONE), SunLight::none(), &[]);
    let gathered = tracer.gather(Vec3::ZERO, Vec3::Y, &settings(), 7).expect("The roof faces down");

    assert!(gathered.radiance.x < 0.2, "{}", gathered.radiance);
    assert!(gathered.variance > 0.0);
}

#[test]
fn sunlit_walls_bounce_light() {
    let wall = block(Vec3::new(1.0, 10.0, 10.0), Vec3::new(1.5, 0.0, 0.0), Vec3::splat(0.5));
    let sun = SunLight {
        direction: Vec3::new(-1.0, 1.0, 0.0).normalize(),
        radiance:  Vec3::ONE,
    };
    let dark = SkyCapture::uniform(Vec3::ZERO);

    let bounced = Tracer::new(std::slice::from_ref(&wall), dark.clone(), sun, &[])
        .gather(Vec3::ZERO, Vec3::X, &settings(), 3)
        .expect("The wall faces the point")
        .radiance;
    let direct_only = Tracer::new(&[wall], dark, sun, &[])
        .gather(Vec3::ZERO, Vec3::X, &LightmapSettings { bounces: 0, ..settings() }, 3)
        .expect("The wall faces the point")
        .radiance;

    assert!(bounced.x > 0.1, "{bounced}");
    assert_eq!(direct_only, Vec3::ZERO);
}

#[test]
fn lamps_light_what_they_see() {
    let bulb = lamp(Vec3::new(0.0, 2.0, 0.0));
    let tracer = Tracer::new(&[], SkyCapture::uniform(Vec3::ZERO), SunLight::none(), &[bulb]);
    let lit = tracer.gather(Vec3::ZERO, Vec3::Y, &settings(), 5).expect("Nothing blocks the lamp").radiance;
    let expected = bulb.irradiance(Vec3::ZERO, Vec3::Y);

    assert!(expected.x > 0.0);
    assert!((lit - expected).abs().max_element() < expected.x * 0.01, "{lit} vs {expected}");
}

#[test]
fn lamp_light_points_at_the_lamp() {
    let at = Vec3::new(1.5, 2.0, 0.0);
    let tracer = Tracer::new(&[], SkyCapture::uniform(Vec3::ZERO), SunLight::none(), &[lamp(at)]);
    let toward = tracer.gather(Vec3::ZERO, Vec3::Y, &settings(), 5).expect("Nothing blocks the lamp").toward();

    assert!(toward.length() > 0.99, "{toward}");
    assert!(toward.normalize().dot(at.normalize()) > 0.999, "{toward}");
}

#[test]
fn even_sky_light_leans_softly_along_the_normal() {
    let tracer = Tracer::new(&[], SkyCapture::uniform(Vec3::ONE), SunLight::none(), &[]);
    let toward = tracer.gather(Vec3::ZERO, Vec3::Y, &settings(), 5).expect("The sky is open").toward();

    assert!((toward.y - 2.0 / 3.0).abs() < 0.05, "{toward}");
    assert!(Vec2::new(toward.x, toward.z).length() < 0.05, "{toward}");
}

#[test]
fn denoising_keeps_light_directions() {
    let size = UVec2::new(4, 4);
    let lean = Gathered { direction: Vec3::new(0.3, 0.4, 0.0), ..lit(0.5, 0.0) };
    let smooth = denoise(&[floor_chart(size, Vec3::ZERO)], vec![vec![lean; 16]], 0.1, &open());

    for texel in &smooth[0] {
        assert!((texel.toward() - Vec3::new(0.6, 0.8, 0.0)).length() < 1e-4, "{}", texel.toward());
    }
}

#[test]
fn walls_cast_lamp_shadows() {
    let bulb = lamp(Vec3::new(0.0, 2.0, 0.0));
    let slab = block(Vec3::new(4.0, 0.2, 4.0), Vec3::new(0.0, 1.0, 0.0), Vec3::splat(0.5));
    let tracer = Tracer::new(&[slab], SkyCapture::uniform(Vec3::ZERO), SunLight::none(), &[bulb]);
    let shaded = tracer.gather(Vec3::ZERO, Vec3::Y, &settings(), 5).expect("The slab faces down").radiance;

    assert!(shaded.x < bulb.irradiance(Vec3::ZERO, Vec3::Y).x * 0.01, "{shaded}");
}

#[test]
fn points_inside_geometry_are_invalid() {
    let closed = block(Vec3::ONE, Vec3::ZERO, Vec3::splat(0.5));
    let tracer = Tracer::new(&[closed], SkyCapture::uniform(Vec3::ONE), SunLight::none(), &[]);

    assert!(tracer.gather(Vec3::ZERO, Vec3::Y, &settings(), 1).is_none());
}

#[test]
fn invalid_texels_take_their_neighbours() {
    let filled = fill_invalid(UVec2::new(3, 1), vec![Some(Vec3::ONE), None, Some(Vec3::splat(3.0))]);
    assert_eq!(filled, vec![Vec3::ONE, Vec3::splat(2.0), Vec3::splat(3.0)]);

    let empty = fill_invalid(UVec2::new(2, 1), vec![None, None]);
    assert_eq!(empty, vec![Vec3::ZERO; 2]);
}

#[test]
fn charts_walk_the_face_texels() {
    let receiver = Receiver {
        key:    "scene.gltf/slab".to_owned(),
        matrix: Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0)),
        shape:  cube(Vec3::new(2.0, 0.2, 2.0)),
    };
    let size = receiver.shape.texels(2, &settings());
    let chart = receiver.chart(2, size);
    let rect = FaceRect { origin: UVec2::ZERO, size };

    for texel in [UVec2::ZERO, UVec2::new(3, 5), size - 1] {
        let expected = receiver.matrix.transform_point3(receiver.shape.texel_point(2, rect, texel));
        let surfel = chart.surfel(texel.as_ivec2()).expect("Box faces cover every texel");
        assert!((surfel.point - expected).length() < 1e-5);
        assert!((surfel.normal - Vec3::Y).length() < 1e-5);
    }
}

#[test]
fn denoising_keeps_flat_light_flat() {
    let size = UVec2::new(4, 4);
    let flat = radiance(denoise(&[floor_chart(size, Vec3::ZERO)], vec![vec![lit(0.7, 0.0); 16]], 0.1, &open()));

    assert!(flat[0].iter().all(|texel| (*texel - Vec3::splat(0.7)).abs().max_element() < 1e-5));
}

#[test]
fn noise_is_smoothed_but_edges_survive() {
    let size = UVec2::new(16, 8);
    let charts = [floor_chart(size, Vec3::ZERO)];
    let noisy: Vec<Gathered> = (0..size.element_product())
        .map(|i| lit(if i % 3 == 0 { 0.0 } else { 0.3 }, 0.01))
        .collect();
    let smooth = &radiance(denoise(&charts, vec![noisy], 0.1, &open()))[0];
    let mean = smooth.iter().map(|texel| texel.x).sum::<f32>() / smooth.len() as f32;
    assert!(smooth.iter().all(|texel| (texel.x - mean).abs() < 0.05), "{smooth:?}");

    let kept = &radiance(denoise(&charts, vec![halves(size, 0.0)], 0.1, &open()))[0];
    assert!(kept[0].x < 1e-3 && kept[size.x as usize - 1].x > 0.999);
}

#[test]
fn neighbouring_boxes_blend_across_the_seam() {
    let size = UVec2::new(8, 8);
    let left = floor_chart(size, Vec3::new(0.05, 0.0, 0.05));
    let right = floor_chart(size, Vec3::new(0.85, 0.0, 0.05));
    let texels = || vec![vec![lit(1.0, 0.01); 64], vec![lit(1.1, 0.01); 64]];
    let seam = |smooth: &[Vec<Vec3>]| smooth[1][4 * 8].x - smooth[0][4 * 8 + 7].x;

    let joined = radiance(denoise(&[left.clone(), right], texels(), 0.1, &open()));
    assert!(seam(&joined) < 0.05, "{}", seam(&joined));

    let wall = plane_chart(size, Vec3::new(0.85, 0.0, 0.05), Vec3::new(0.0, 0.1, 0.0), Vec3::X);
    let apart = radiance(denoise(&[left, wall], texels(), 0.1, &open()));
    assert!((seam(&apart) - 0.1).abs() < 1e-4, "{}", seam(&apart));
}

#[test]
fn walls_keep_the_filter_apart() {
    let size = UVec2::new(16, 8);
    let charts = [floor_chart(size, Vec3::new(0.05, 0.0, 0.05))];
    let edge = (4 * size.x + 7) as usize;

    let blended = radiance(denoise(&charts, vec![halves(size, 1.0)], 0.1, &open()));
    assert!(blended[0][edge].x > 0.1, "{}", blended[0][edge]);

    let wall = block(Vec3::new(0.02, 1.0, 10.0), Vec3::new(0.8, 0.5, 0.4), Vec3::splat(0.5));
    let split = Tracer::new(&[wall], SkyCapture::uniform(Vec3::ZERO), SunLight::none(), &[]);
    let kept = radiance(denoise(&charts, vec![halves(size, 1.0)], 0.1, &split));
    assert!(kept[0][edge].x < 1e-5, "{}", kept[0][edge]);
    assert!(kept[0][edge + 1].x > 0.9999, "{}", kept[0][edge + 1]);
}

#[test]
fn gutters_repeat_the_edge_texels() {
    let block = with_gutter(UVec2::new(2, 1), &[Vec3::ONE, Vec3::splat(2.0)], 2);

    assert_eq!(block.len(), 6 * 5);
    assert_eq!(block[0], Vec3::ONE);
    assert_eq!(block[29], Vec3::splat(2.0));
}

#[test]
fn baking_fills_the_atlas() {
    let size = Vec3::new(2.0, 0.2, 2.0);
    let floor = Receiver {
        key:    "scene.gltf/floor".to_owned(),
        matrix: Mat4::IDENTITY,
        shape:  cube(size),
    };
    let scene = BakeScene {
        receivers:   vec![floor],
        meshes:      Vec::new(),
        occluders:   vec![block(size, Vec3::ZERO, Vec3::splat(0.5))],
        sun:         SunLight::none(),
        lamps:       Vec::new(),
        fingerprint: 42,
    };
    let settings = LightmapSettings {
        samples: 16,
        ..Default::default()
    };

    let task = Task::spawn(move |ctx| Some(bake(&scene, SkyCapture::uniform(Vec3::ONE), &settings, ctx)));
    let baked = wait(&task).expect("Bake finishes").expect("Bake succeeds");

    assert_eq!(baked.keys, vec!["scene.gltf/floor".to_owned()]);
    assert_eq!(baked.faces.len(), LIGHTMAP_FACES);
    assert_eq!(baked.fingerprint, 42);
    assert_eq!(baked.texels.len(), baked.size.element_product() as usize);

    let at = (uv_of(&baked.faces[2], Vec3::new(0.0, 0.1, 0.0)) * baked.size.as_vec2()).as_uvec2();
    let top = baked.texels[(at.y * baked.size.x + at.x) as usize];
    assert!((top - Vec3::ONE).abs().max_element() < 1e-3, "{top}");

    let occlusion = &baked.occlusion;
    assert_eq!(occlusion.size, baked.size * settings.occlusion_scale);
    assert_eq!(occlusion.texels.len(), occlusion.size.element_product() as usize);
    let fine = (uv_of(&baked.faces[2], Vec3::new(0.0, 0.1, 0.0)) * occlusion.size.as_vec2()).as_uvec2();
    assert_eq!(occlusion.texels[(fine.y * occlusion.size.x + fine.x) as usize], encode_detail_occlusion(1.0));
}

#[test]
fn detail_keeps_what_the_lightmap_already_shows() {
    let ratios = detail_ratios(UVec2::new(8, 4), 4, &[0.6; 32]);

    assert!(ratios.iter().all(|ratio| (ratio - 1.0).abs() < 1e-5), "{ratios:?}");
}

#[test]
fn detail_darkens_a_crease_finer_than_a_texel() {
    let mut open = vec![1.0; 16];
    open[5] = 0.2;

    let ratios = detail_ratios(UVec2::new(4, 4), 4, &open);

    assert!(ratios[5] < 0.3, "{}", ratios[5]);
    assert!(ratios[0] > 1.0, "{}", ratios[0]);
}

#[test]
fn a_low_roof_closes_the_detail_rays() {
    let roof = block(Vec3::new(20.0, 0.2, 20.0), Vec3::new(0.0, 0.2, 0.0), Vec3::ZERO);
    let covered = Tracer::new(&[roof], SkyCapture::uniform(Vec3::ONE), SunLight::none(), &[])
        .openness(Vec3::ZERO, Vec3::Y, &settings(), 7)
        .expect("The roof faces down");
    let open = open().openness(Vec3::ZERO, Vec3::Y, &settings(), 7).expect("Nothing is in the way");

    assert_eq!(open, 1.0);
    assert!(covered < 0.5, "{covered}");
}

#[test]
fn fingerprints_follow_the_geometry() {
    let receiver = |at: Vec3| Receiver {
        key:    "scene.gltf/wall".to_owned(),
        matrix: Mat4::from_translation(at),
        shape:  cube(Vec3::ONE),
    };

    let here = scene_fingerprint(&[receiver(Vec3::ZERO)], &[], Vec3::Y, &[]);
    assert_eq!(here, scene_fingerprint(&[receiver(Vec3::ZERO)], &[], Vec3::Y, &[]));
    assert_ne!(here, scene_fingerprint(&[receiver(Vec3::X)], &[], Vec3::Y, &[]));
    assert_ne!(here, scene_fingerprint(&[receiver(Vec3::ZERO)], &[], Vec3::X, &[]));
    assert_ne!(
        scene_fingerprint(&[receiver(Vec3::ZERO)], &[], Vec3::Y, &[lamp(Vec3::Y)]),
        scene_fingerprint(&[receiver(Vec3::ZERO)], &[], Vec3::Y, &[lamp(Vec3::X)]),
    );
}

#[test]
fn fingerprints_follow_the_unwrap() {
    let mesh = |unwrapped: Unwrapped| MeshReceiver {
        key:       "scene.gltf/arch#0".to_owned(),
        matrix:    Mat4::IDENTITY,
        unwrapped: Arc::new(unwrapped),
    };
    let mut shifted = floor_quad(1.0);
    shifted.mesh.vertices[0].lightmap += Vec2::splat(0.01);

    let here = scene_fingerprint(&[], &[mesh(floor_quad(1.0))], Vec3::Y, &[]);
    assert_eq!(here, scene_fingerprint(&[], &[mesh(floor_quad(1.0))], Vec3::Y, &[]));
    assert_ne!(here, scene_fingerprint(&[], &[mesh(shifted)], Vec3::Y, &[]));
    assert_ne!(here, scene_fingerprint(&[], &[], Vec3::Y, &[]));
}

#[test]
fn model_rects_follow_their_world_size() {
    let settings = LightmapSettings::default();
    let unwrapped = UVec2::new(40, 20);

    assert_eq!(mesh_texels(unwrapped, Mat4::IDENTITY, &settings), unwrapped);
    assert_eq!(mesh_texels(unwrapped, Mat4::from_scale(Vec3::splat(2.0)), &settings), UVec2::new(80, 40));
    assert_eq!(
        mesh_texels(unwrapped, Mat4::IDENTITY, &LightmapSettings { model_texel: 0.05, ..settings }),
        UVec2::new(20, 10),
    );
}

#[test]
fn models_pack_after_boxes() {
    let item = cube(Vec3::ONE);
    let layout = LightmapLayout::pack(&[item], &[UVec2::new(12, 7)], &LightmapSettings::default()).expect("A box and a model fit");
    let records = layout.faces(&[item]);

    assert_eq!(layout.rects.len(), 2);
    let rect = layout.rects[1][0].expect("The model gets one rect");
    assert_eq!(rect.size, UVec2::new(12, 7));
    assert!(layout.rects[1][1..].iter().all(Option::is_none));
    assert_eq!(records.len(), 2 * LIGHTMAP_FACES);
    assert_eq!(records[LIGHTMAP_FACES], mesh_record(rect, layout.size.as_vec2()));
    assert_eq!(records[LIGHTMAP_FACES + 1], LightmapFace::zeroed());
}

#[test]
fn model_records_map_unwrapped_uvs_into_their_rect() {
    let rect = FaceRect { origin: UVec2::new(10, 20), size: UVec2::new(8, 4) };
    let atlas = Vec2::new(64.0, 32.0);
    let record = mesh_record(rect, atlas);
    let lookup = |uv: Vec2| (uv * record.u.truncate().truncate() + Vec2::new(record.u.z, record.u.w)) * atlas;

    assert_eq!(record.normal.w, 1.0);
    assert!((lookup(Vec2::ZERO) - Vec2::new(10.0, 20.0)).abs().max_element() < 1e-4);
    assert!((lookup(Vec2::ONE) - Vec2::new(18.0, 24.0)).abs().max_element() < 1e-4);
    assert!((lookup(Vec2::new(0.5 / 8.0, 0.5 / 4.0)) - Vec2::new(10.5, 20.5)).abs().max_element() < 1e-4);
}

#[test]
fn model_triangles_cover_their_texels() {
    let receiver = MeshReceiver {
        key:       "scene.gltf/floor#0".to_owned(),
        matrix:    Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        unwrapped: Arc::new(floor_quad(1.0)),
    };
    let chart = receiver.chart(UVec2::splat(10));
    let ChartShape::Mesh(surfels) = &chart.shape else {
        panic!("Models make mesh charts");
    };

    assert!(surfels.iter().all(Option::is_some));
    for surfel in surfels.iter().flatten() {
        assert!((surfel.normal - Vec3::Y).length() < 1e-5);
        assert!((surfel.point.y - 1.0).abs() < 1e-5);
        assert!(surfel.point.x.abs() < 1.0 && surfel.point.z.abs() < 1.0);
    }
    let corner = chart.surfel(glam::IVec2::ZERO).expect("The corner texel is covered").point;
    assert!((corner - Vec3::new(-0.9, 1.0, -0.9)).length() < 1e-4, "{corner}");
}

#[test]
fn smooth_models_bake_smooth_normals() {
    let mut dome = floor_quad(1.0);
    for vertex in &mut dome.mesh.vertices {
        vertex.normal = Vec3::new(vertex.position.x, 2.0, vertex.position.z).normalize();
    }
    let receiver = MeshReceiver {
        key:       "scene.gltf/pillow#0".to_owned(),
        matrix:    Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        unwrapped: Arc::new(dome),
    };
    let chart = receiver.chart(UVec2::splat(10));

    let corner = chart.surfel(glam::IVec2::ZERO).expect("The corner texel is covered");
    assert!(corner.normal.x < -0.1 && corner.normal.z < -0.1, "{}", corner.normal);
    let centre = chart.surfel(glam::IVec2::new(4, 5)).expect("The centre texel is covered");
    assert!(centre.normal.y > 0.99, "{}", centre.normal);
    assert!(centre.point.y > 1.01, "{}", centre.point);
    for y in 0..10 {
        for x in 0..10 {
            let surfel = chart.surfel(glam::IVec2::new(x, y)).expect("The dome covers its chart");
            assert!(surfel.point.y >= 1.0 - 1e-5);
        }
    }
}

#[test]
fn uncovered_texels_stay_empty() {
    let mut quad = floor_quad(1.0);
    for vertex in &mut quad.mesh.vertices {
        vertex.lightmap *= 0.5;
    }
    let receiver = MeshReceiver {
        key:       "scene.gltf/floor#0".to_owned(),
        matrix:    Mat4::IDENTITY,
        unwrapped: Arc::new(quad),
    };
    let chart = receiver.chart(UVec2::splat(8));

    assert!(chart.surfel(glam::IVec2::new(1, 1)).is_some());
    assert!(chart.surfel(glam::IVec2::new(6, 6)).is_none());
}

#[test]
fn model_charts_blend_only_what_touches() {
    let near: Vec<Vec3> = (0..8).map(|i| Vec3::new(i as f32 * 0.1, 0.0, 0.0)).collect();
    let split: Vec<Vec3> = (0..8).map(|i| Vec3::new(i as f32 * 0.1 + if i < 4 { 0.0 } else { 10.0 }, 0.0, 0.0)).collect();
    let halves = || vec![(0..8).map(|i| lit(if i < 4 { 0.0 } else { 1.0 }, 1.0)).collect()];

    let joined = radiance(denoise(&[strip_chart(&near)], halves(), 0.1, &open()));
    assert!(joined[0][3].x > 0.1, "{}", joined[0][3]);

    let apart = radiance(denoise(&[strip_chart(&split)], halves(), 0.1, &open()));
    assert!(apart[0][3].x < 1e-5, "{}", apart[0][3]);
    assert!(apart[0][4].x > 0.9999, "{}", apart[0][4]);
}

#[test]
fn baking_lights_models() {
    let receiver = MeshReceiver {
        key:       "scene.gltf/floor#0".to_owned(),
        matrix:    Mat4::IDENTITY,
        unwrapped: Arc::new(floor_quad(1.0)),
    };
    let scene = BakeScene {
        receivers:   Vec::new(),
        meshes:      vec![receiver],
        occluders:   Vec::new(),
        sun:         SunLight::none(),
        lamps:       Vec::new(),
        fingerprint: 7,
    };
    let settings = LightmapSettings {
        samples: 16,
        ..Default::default()
    };

    let task = Task::spawn(move |ctx| Some(bake(&scene, SkyCapture::uniform(Vec3::ONE), &settings, ctx)));
    let baked = wait(&task).expect("Bake finishes").expect("Bake succeeds");

    assert_eq!(baked.keys, vec!["scene.gltf/floor#0".to_owned()]);
    assert_eq!(baked.faces.len(), LIGHTMAP_FACES);
    assert_eq!(baked.faces[0].normal.w, 1.0);

    let record = baked.faces[0];
    let at = ((Vec2::splat(0.5) * record.u.truncate().truncate() + Vec2::new(record.u.z, record.u.w)) * baked.size.as_vec2()).as_uvec2();
    let middle = baked.texels[(at.y * baked.size.x + at.x) as usize];
    assert!((middle - Vec3::ONE).abs().max_element() < 1e-3, "{middle}");
}

#[test]
fn lightmap_files_round_trip() {
    let dir = std::env::temp_dir().join(format!("xastge-lightmap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("Temp dir is writable");
    let files = LightmapFiles::beside(&dir.join("scene.gltf"));
    assert_eq!(files.image, dir.join("scene.lightmap.hdr"));
    assert_eq!(files.directions, dir.join("scene.lightmap.dir.png"));
    assert_eq!(files.occlusion, dir.join("scene.lightmap.ao.png"));
    assert_eq!(files.manifest, dir.join("scene.lightmap.json"));

    let record = LightmapFace {
        normal: Vec4::new(0.0, 1.0, 0.0, 0.0),
        u:      Vec4::new(0.5, 0.0, 0.0, 0.25),
        v:      Vec4::new(0.0, 0.0, -0.5, 0.75),
    };
    let baked = Baked {
        size:        UVec2::new(2, 1),
        texels:      vec![Vec3::new(0.5, 1.0, 2.0), Vec3::new(0.25, 0.0, 4.0)],
        directions:  vec![Vec3::new(0.0, 0.8, 0.0), Vec3::new(-0.5, 0.25, 0.0)],
        occlusion:   DetailOcclusion {
            size:   UVec2::new(4, 2),
            texels: vec![0, 64, 127, 255, 10, 20, 30, 40],
        },
        keys:        vec!["scene.gltf/floor".to_owned()],
        faces:       vec![record; LIGHTMAP_FACES],
        fingerprint: 0xdead_beef,
    };

    save(&files, &baked, 0.1).expect("Lightmap saves");
    let loaded = load(&files).expect("Lightmap loads").expect("Lightmap exists");
    let missing = load(&LightmapFiles::beside(&dir.join("missing.gltf"))).expect("Missing files are not an error");
    std::fs::remove_file(&files.occlusion).expect("Occlusion was written");
    let older = load(&files).expect("Lightmaps without occlusion load").expect("Lightmap exists");
    std::fs::remove_dir_all(&dir).ok();

    assert_eq!(loaded.occlusion, baked.occlusion);
    assert_eq!(older.occlusion, DetailOcclusion::neutral());

    assert_eq!(loaded.size, baked.size);
    assert_eq!(loaded.keys, baked.keys);
    assert_eq!(loaded.faces, baked.faces);
    assert_eq!(loaded.fingerprint, baked.fingerprint);
    for (loaded, baked) in loaded.texels.iter().zip(&baked.texels) {
        assert!((*loaded - *baked).abs().max_element() < baked.max_element() * 0.02, "{loaded} vs {baked}");
    }
    for (loaded, baked) in loaded.directions.iter().zip(&baked.directions) {
        assert!((*loaded - *baked).abs().max_element() < 0.01, "{loaded} vs {baked}");
    }
    assert!(missing.is_none());
}
