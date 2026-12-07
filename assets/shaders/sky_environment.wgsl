const AZIMUTHS: i32 = 32;
const ELEVATIONS: i32 = 16;

@group(0) @binding(0) var<storage, read_write> environment: Environment;
@group(0) @binding(1) var sky_view: texture_2d<f32>;
@group(0) @binding(2) var sky_sampler: sampler;

fn radiance(dir: vec3<f32>) -> vec3<f32> {
    return textureSampleLevel(sky_view, sky_sampler, sky_uv(dir), 0.0).rgb;
}

@compute @workgroup_size(1)
fn compute() {
    let azimuth_step = 2.0 * PI / f32(AZIMUTHS);
    let elevation_step = 0.5 * PI / f32(ELEVATIONS);

    var sky = vec3<f32>(0.0);
    var ground = vec3<f32>(0.0);
    for (var a = 0; a < AZIMUTHS; a = a + 1) {
        let azimuth = (f32(a) + 0.5) * azimuth_step;
        for (var e = 0; e < ELEVATIONS; e = e + 1) {
            let elevation = (f32(e) + 0.5) * elevation_step;
            let weight = sin(elevation) * cos(elevation) * azimuth_step * elevation_step / PI;
            let across = vec2<f32>(cos(azimuth), sin(azimuth)) * cos(elevation);
            sky = sky + radiance(vec3<f32>(across.x, sin(elevation), across.y)) * weight;
            ground = ground + radiance(vec3<f32>(across.x, -sin(elevation), across.y)) * weight;
        }
    }

    environment.sky = vec4<f32>(sky, 1.0);
    environment.ground = vec4<f32>(ground, 1.0);
}
