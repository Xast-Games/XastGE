struct Atmosphere {
    inverse_view_proj: mat4x4<f32>,
    camera: vec4<f32>,
    sun: vec4<f32>,
    sun_color: vec4<f32>,
    rayleigh: vec4<f32>,
    mie: vec4<f32>,
    ozone: vec4<f32>,
    planet: vec4<f32>,
    ground: vec4<f32>,
}

struct Environment {
    sky: vec4<f32>,
    ground: vec4<f32>,
    sun: vec4<f32>,
}

struct Medium {
    rayleigh: vec3<f32>,
    mie: f32,
    extinction: vec3<f32>,
}

const PI: f32 = 3.14159265;
const VIEW_STEPS: i32 = 32;
const SUN_STEPS: i32 = 8;

@group(0) @binding(0) var<uniform> atmosphere: Atmosphere;
@group(0) @binding(1) var<storage, read_write> environment: Environment;
@group(0) @binding(2) var sky_view: texture_storage_2d<rgba16float, write>;

fn sphere_exit(origin: vec3<f32>, dir: vec3<f32>, radius: f32) -> f32 {
    let b = dot(origin, dir);
    let c = dot(origin, origin) - radius * radius;
    return -b + sqrt(max(b * b - c, 0.0));
}

fn ground_hit(origin: vec3<f32>, dir: vec3<f32>) -> f32 {
    let radius = atmosphere.planet.x;
    let b = dot(origin, dir);
    let c = dot(origin, origin) - radius * radius;
    let d = b * b - c;
    if d < 0.0 || b > 0.0 {
        return -1.0;
    }
    return max(-b - sqrt(d), 0.0);
}

fn medium(p: vec3<f32>) -> Medium {
    let altitude = max(length(p) - atmosphere.planet.x, 0.0);
    let rayleigh = exp(-altitude / atmosphere.rayleigh.w);
    let mie = exp(-altitude / atmosphere.mie.z);
    let ozone = max(1.0 - abs(altitude - atmosphere.ozone.w) / (atmosphere.planet.z * 0.5), 0.0);

    var m: Medium;
    m.rayleigh = atmosphere.rayleigh.rgb * rayleigh;
    m.mie = atmosphere.mie.x * mie;
    m.extinction = m.rayleigh + vec3<f32>((atmosphere.mie.x + atmosphere.mie.y) * mie) + atmosphere.ozone.rgb * ozone;
    return m;
}

fn transmittance_to_sun(p: vec3<f32>) -> vec3<f32> {
    let sun = atmosphere.sun.xyz;
    if ground_hit(p, sun) >= 0.0 {
        return vec3<f32>(0.0);
    }

    let dt = sphere_exit(p, sun, atmosphere.planet.y) / f32(SUN_STEPS);
    var depth = vec3<f32>(0.0);
    for (var i = 0; i < SUN_STEPS; i = i + 1) {
        depth = depth + medium(p + sun * (f32(i) + 0.5) * dt).extinction * dt;
    }
    return exp(-depth);
}

fn rayleigh_phase(cosine: f32) -> f32 {
    return 3.0 / (16.0 * PI) * (1.0 + cosine * cosine);
}

fn mie_phase(cosine: f32, g: f32) -> f32 {
    let g2 = g * g;
    let denominator = (2.0 + g2) * pow(max(1.0 + g2 - 2.0 * g * cosine, 1e-4), 1.5);
    return 3.0 / (8.0 * PI) * (1.0 - g2) * (1.0 + cosine * cosine) / denominator;
}

fn view_direction(uv: vec2<f32>) -> vec3<f32> {
    let azimuth = (uv.x - 0.5) * 2.0 * PI;
    let s = uv.y * 2.0 - 1.0;
    let latitude = sign(s) * s * s * PI * 0.5;
    return vec3<f32>(cos(latitude) * cos(azimuth), sin(latitude), cos(latitude) * sin(azimuth));
}

fn scatter(origin: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let ground = ground_hit(origin, dir);
    var reach = sphere_exit(origin, dir, atmosphere.planet.y);
    if ground >= 0.0 {
        reach = ground;
    }

    let sun = atmosphere.sun.xyz;
    let light = atmosphere.sun_color.rgb * atmosphere.sun.w;
    let cosine = dot(dir, sun);
    let isotropic = atmosphere.planet.w / (4.0 * PI);
    let rayleigh = rayleigh_phase(cosine) + isotropic;
    let mie = mie_phase(cosine, atmosphere.mie.w) + isotropic;

    var radiance = vec3<f32>(0.0);
    var through = vec3<f32>(1.0);
    var previous = 0.0;
    for (var i = 0; i < VIEW_STEPS; i = i + 1) {
        let fraction = (f32(i) + 1.0) / f32(VIEW_STEPS);
        let next = reach * fraction * fraction;
        let dt = next - previous;
        let p = origin + dir * (previous + dt * 0.5);
        previous = next;

        let m = medium(p);
        let scattered = light * transmittance_to_sun(p) * (m.rayleigh * rayleigh + m.mie * mie);
        let fade = exp(-m.extinction * dt);
        radiance = radiance + through * (scattered - scattered * fade) / max(m.extinction, vec3<f32>(1e-7));
        through = through * fade;
    }

    if ground >= 0.0 {
        let p = origin + dir * ground;
        let lit = max(dot(normalize(p), sun), 0.0);
        radiance = radiance + through * atmosphere.ground.rgb / PI * light * transmittance_to_sun(p) * lit;
    }

    return radiance * PI;
}

@compute @workgroup_size(16, 16)
fn compute(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(sky_view);
    if id.x >= size.x || id.y >= size.y {
        return;
    }

    let origin = vec3<f32>(0.0, atmosphere.planet.x + atmosphere.camera.w, 0.0);
    if id.x == 0u && id.y == 0u {
        environment.sun = vec4<f32>(transmittance_to_sun(origin), 1.0);
    }

    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    textureStore(sky_view, vec2<i32>(id.xy), vec4<f32>(scatter(origin, view_direction(uv)), 1.0));
}
