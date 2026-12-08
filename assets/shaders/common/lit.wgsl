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

@group(1) @binding(0) var<uniform> cam_uniform: CameraUniform;
@group(2) @binding(0) var<uniform> light: Light;
@group(2) @binding(1) var<uniform> lights: Lights;
@group(2) @binding(2) var<uniform> environment: Environment;
@group(2) @binding(3) var sky_view: texture_2d<f32>;
@group(2) @binding(4) var sky_sampler: sampler;
@group(2) @binding(5) var lightmap: texture_2d<f32>;
@group(2) @binding(6) var lightmap_sampler: sampler;
@group(2) @binding(7) var<storage, read> lightmap_faces: array<LightmapFace>;
@group(3) @binding(0) var shadow_maps: texture_depth_2d_array;

var<push_constant> instance: Instance;

fn cascade_position(cascade: u32, world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let c = light.cascades[cascade];
    let clip = c.view_proj * vec4<f32>(world + n * c.offsets.y, 1.0);
    let ndc = clip.xyz / clip.w;
    return vec4<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, ndc.z, max(abs(ndc.x), abs(ndc.y)));
}

fn cascade_shadow(cascade: u32, position: vec4<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(shadow_maps));
    let center = vec2<i32>(position.xy * vec2<f32>(size));
    let depth = position.z - light.cascades[cascade].offsets.x;

    var lit = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let texel = clamp(center + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            lit = lit + select(0.0, 1.0, depth <= textureLoad(shadow_maps, texel, cascade, 0));
        }
    }
    return lit / 9.0;
}

fn shadow_factor(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if light.shadows.x < 0.5 {
        return 1.0;
    }

    let edge = 1.0 - 4.0 * light.shadows.y;
    for (var cascade = 0u; cascade < CASCADES; cascade = cascade + 1u) {
        let position = cascade_position(cascade, world, n);
        if position.w < edge && position.z <= 1.0 {
            let lit = cascade_shadow(cascade, position);
            let fade = smoothstep(CASCADE_BLEND * edge, edge, position.w);
            if fade <= 0.0 {
                return lit;
            }
            if cascade == CASCADES - 1u {
                return mix(lit, 1.0, fade);
            }
            let next = cascade_position(cascade + 1u, world, n);
            return mix(lit, cascade_shadow(cascade + 1u, next), fade);
        }
    }
    return 1.0;
}

fn sun_radiance() -> vec3<f32> {
    return light.color.rgb * light.sun.w * environment.sun.rgb;
}

fn ambient_light(n: vec3<f32>, occlusion: f32) -> vec3<f32> {
    return mix(environment.ground.rgb, environment.sky.rgb, n.y * 0.5 + 0.5) * lights.ambient.x * occlusion;
}

fn lightmap_uv(position: vec3<f32>, normal: vec3<f32>) -> vec2<f32> {
    let base = instance.lightmap.x;
    if base == NO_LIGHTMAP {
        return vec2<f32>(-1.0);
    }

    var best = lightmap_faces[base];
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

fn indirect_light(n: vec3<f32>, occlusion: f32, uv: vec2<f32>) -> vec3<f32> {
    if uv.x < 0.0 {
        return ambient_light(n, occlusion);
    }
    return textureSampleLevel(lightmap, lightmap_sampler, uv, 0.0).rgb * lights.ambient.x * occlusion;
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
