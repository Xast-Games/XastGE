struct CameraUniform {
    position: vec3<f32>,
    view_proj: mat4x4<f32>,
}

struct Instance {
    transform: mat4x4<f32>,
    lightmap: vec4<u32>,
}

struct LightmapFace {
    normal: vec4<f32>,
    u: vec4<f32>,
    v: vec4<f32>,
}

const CASCADE_BLEND: f32 = 0.85;
const SHADOW_TAPS: u32 = 16u;
const HARD_TAPS: u32 = 4u;
const BLOCKER_TAPS: u32 = 12u;
const GOLDEN_ANGLE: f32 = 2.39996323;
const MIN_FILTER_TEXELS: f32 = 1.5;
const MAX_BLOCKER_DISTANCE: f32 = 30.0;
const MAX_FILTER: f32 = 0.5;
const MAX_SLOPE: f32 = 4.0;

@group(1) @binding(0) var<uniform> cam_uniform: CameraUniform;
@group(2) @binding(0) var<uniform> light: Light;
@group(2) @binding(1) var<uniform> lights: Lights;
@group(2) @binding(2) var<uniform> environment: Environment;
@group(2) @binding(3) var sky_view: texture_2d<f32>;
@group(2) @binding(4) var sky_sampler: sampler;
@group(2) @binding(5) var lightmap: texture_2d<f32>;
@group(2) @binding(6) var lightmap_sampler: sampler;
@group(2) @binding(7) var<storage, read> lightmap_faces: array<LightmapFace>;
@group(2) @binding(8) var lightmap_directions: texture_2d<f32>;
@group(2) @binding(9) var lightmap_directions_sampler: sampler;
@group(2) @binding(10) var lightmap_occlusion: texture_2d<f32>;
@group(2) @binding(11) var lightmap_occlusion_sampler: sampler;
@group(3) @binding(0) var shadow_maps: texture_depth_2d_array;
@group(3) @binding(1) var shadow_sampler: sampler_comparison;

var<push_constant> instance: Instance;

fn cascade_position(cascade: u32, world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let c = light.cascades[cascade];
    let clip = c.view_proj * vec4<f32>(world + n * c.offsets.y, 1.0);
    let ndc = clip.xyz / clip.w;
    return vec4<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, ndc.z, max(abs(ndc.x), abs(ndc.y)));
}

fn vogel(index: u32, count: u32, rotation: f32) -> vec2<f32> {
    let radius = sqrt((f32(index) + 0.5) / f32(count));
    let angle = f32(index) * GOLDEN_ANGLE + rotation;
    return vec2<f32>(cos(angle), sin(angle)) * radius;
}

fn shadow_rotation(world: vec3<f32>, cell: f32) -> f32 {
    let index = bitcast<vec3<u32>>(vec3<i32>(floor(world / cell)));
    var h = (index.x * 1664525u) ^ (index.y * 1013904223u) ^ (index.z * 747796405u);
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return f32(h) * (2.0 * PI / 4294967296.0);
}

fn receiver_gradient(c: Cascade, n: vec3<f32>) -> vec2<f32> {
    let helper = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(n.x) > 0.9);
    let first = normalize(cross(n, helper));
    let second = cross(n, first);
    let a = (c.view_proj * vec4<f32>(first, 0.0)).xyz;
    let b = (c.view_proj * vec4<f32>(second, 0.0)).xyz;
    let du = vec2<f32>(a.x, b.x) * 0.5;
    let dv = vec2<f32>(a.y, b.y) * -0.5;
    let det = du.x * dv.y - du.y * dv.x;
    if abs(det) < 1e-12 {
        return vec2<f32>(0.0);
    }

    let gradient = vec2<f32>(a.z * dv.y - b.z * dv.x, du.x * b.z - du.y * a.z) / det;
    let limit = MAX_SLOPE * c.offsets.w / (c.offsets.w + SHADOW_REACH);
    let steepness = length(gradient);
    if steepness > limit {
        return gradient * (limit / steepness);
    }
    return gradient;
}

fn cascade_shadow(cascade: u32, position: vec4<f32>, world: vec3<f32>, n: vec3<f32>) -> f32 {
    let c = light.cascades[cascade];
    let rotation = shadow_rotation(world, c.offsets.z) + light.shadows.w;
    let size = vec2<f32>(textureDimensions(shadow_maps));
    let uv_per_metre = 0.5 / c.offsets.w;
    let metres_per_depth = 2.0 * (c.offsets.w + SHADOW_REACH);
    let gradient = receiver_gradient(c, n);
    let receiver = position.z - c.offsets.x;
    let tangent = tan(light.shadows.z);
    let smallest = MIN_FILTER_TEXELS * c.offsets.z;

    if light.shadows.x > 1.5 {
        let radius = smallest * uv_per_metre;
        var hard = 0.0;
        for (var i = 0u; i < HARD_TAPS; i = i + 1u) {
            let offset = vogel(i, HARD_TAPS, rotation) * radius;
            hard = hard + textureSampleCompareLevel(shadow_maps, shadow_sampler, position.xy + offset, cascade, receiver + dot(gradient, offset));
        }
        return hard / f32(HARD_TAPS);
    }

    let search = max(MAX_BLOCKER_DISTANCE * tangent, smallest) * uv_per_metre;
    var blockers = 0.0;
    var count = 0.0;
    for (var i = 0u; i < BLOCKER_TAPS; i = i + 1u) {
        let offset = vogel(i, BLOCKER_TAPS, rotation) * search;
        let texel = clamp(vec2<i32>((position.xy + offset) * size), vec2<i32>(0), vec2<i32>(size) - 1);
        let depth = textureLoad(shadow_maps, texel, cascade, 0);
        if depth < receiver + dot(gradient, offset) {
            blockers = blockers + depth;
            count = count + 1.0;
        }
    }
    if count == 0.0 {
        return 1.0;
    }

    let gap = max(receiver - blockers / count, 0.0) * metres_per_depth;
    let radius = clamp(gap * tangent, smallest, MAX_FILTER) * uv_per_metre;
    var lit = 0.0;
    for (var i = 0u; i < SHADOW_TAPS; i = i + 1u) {
        let offset = vogel(i, SHADOW_TAPS, rotation) * radius;
        let reference = receiver + dot(gradient, offset);
        lit = lit + textureSampleCompareLevel(shadow_maps, shadow_sampler, position.xy + offset, cascade, reference);
    }
    return lit / f32(SHADOW_TAPS);
}

fn cascade_edge(cascade: u32) -> f32 {
    return 1.0 - 4.0 * light.shadows.y - MAX_FILTER / light.cascades[cascade].offsets.w;
}

fn shadow_factor(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if light.shadows.x < 0.5 {
        return 1.0;
    }

    for (var cascade = 0u; cascade < CASCADES; cascade = cascade + 1u) {
        let position = cascade_position(cascade, world, n);
        let edge = cascade_edge(cascade);
        if position.w < edge && position.z <= 1.0 {
            let lit = cascade_shadow(cascade, position, world, n);
            let fade = smoothstep(CASCADE_BLEND * edge, edge, position.w);
            if fade <= 0.0 {
                return lit;
            }
            if cascade == CASCADES - 1u {
                return mix(lit, 1.0, fade);
            }
            let next = cascade_position(cascade + 1u, world, n);
            return mix(lit, cascade_shadow(cascade + 1u, next, world, n), fade);
        }
    }
    return 1.0;
}

fn sun_shadow(world: vec3<f32>, n: vec3<f32>, n_dot_l: f32) -> f32 {
    if n_dot_l <= 0.0 || light.sun.w <= 0.0 {
        return 1.0;
    }
    return shadow_factor(world, n);
}

fn sun_radiance() -> vec3<f32> {
    return light.color.rgb * light.sun.w * environment.sun.rgb;
}

const BENT_FLOOR: f32 = 0.05;
const BENT_LIMIT: f32 = 4.0;
const DETAIL_OCCLUSION_SCALE: f32 = 255.0 / 127.0;

fn ambient_light(n: vec3<f32>, occlusion: f32) -> vec3<f32> {
    return mix(environment.ground.rgb, environment.sky.rgb, n.y * 0.5 + 0.5) * lights.ambient.x * occlusion;
}

fn lightmap_uv(position: vec3<f32>, normal: vec3<f32>, unwrapped: vec2<f32>) -> vec2<f32> {
    let base = instance.lightmap.x;
    if base == NO_LIGHTMAP {
        return vec2<f32>(-1.0);
    }

    var best = lightmap_faces[base];
    if best.normal.w > 0.5 {
        return unwrapped * best.u.xy + best.u.zw;
    }
    var score = dot(best.normal.xyz, normal);
    for (var i = 1u; i < LIGHTMAP_FACES; i = i + 1u) {
        let face = lightmap_faces[base + i];
        let s = dot(face.normal.xyz, normal);
        if s > score {
            best = face;
            score = s;
        }
    }
    return vec2<f32>(dot(position, best.u.xyz) + best.u.w, dot(position, best.v.xyz) + best.v.w);
}

struct Baked {
    light: vec3<f32>,
    toward: vec3<f32>,
    detail: f32,
}

fn baked_light(uv: vec2<f32>) -> Baked {
    let light = textureSampleLevel(lightmap, lightmap_sampler, uv, 0.0).rgb * lights.ambient.x;
    let toward = textureSampleLevel(lightmap_directions, lightmap_directions_sampler, uv, 0.0).xyz * 2.0 - 1.0;
    var detail = 1.0;
    if lights.features.y != 0u {
        detail = textureSampleLevel(lightmap_occlusion, lightmap_occlusion_sampler, uv, 0.0).r * DETAIL_OCCLUSION_SCALE;
    }
    return Baked(light, toward, detail);
}

fn bent_light(baked: Baked, n: vec3<f32>, surface: vec3<f32>) -> vec3<f32> {
    let shaded = dot(n, baked.toward) * 0.5 + 0.5;
    let level = dot(surface, baked.toward) * 0.5 + 0.5;
    return baked.light * clamp(shaded / max(level, BENT_FLOOR), 0.0, BENT_LIMIT);
}

fn fog_amount(world: vec3<f32>) -> f32 {
    let ray = world - cam_uniform.position;
    let falloff = lights.fog.z;
    let near = lights.fog.x * exp(-falloff * (cam_uniform.position.y - lights.fog.y));
    let rise = max(falloff * ray.y, -80.0);
    var spread = 1.0;
    if abs(rise) > 1e-4 {
        spread = (1.0 - exp(-rise)) / rise;
    }
    return clamp(1.0 - exp(-near * length(ray) * spread), 0.0, 1.0);
}

fn fog_color(world: vec3<f32>) -> vec3<f32> {
    let dir = normalize(world - cam_uniform.position);
    return textureSampleLevel(sky_view, sky_sampler, sky_uv(vec3<f32>(dir.x, max(dir.y, 0.0), dir.z)), 0.0).rgb;
}

fn apply_fog(color: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    return mix(color, fog_color(world), fog_amount(world));
}
