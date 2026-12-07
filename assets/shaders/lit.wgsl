struct Params {
    base_color: vec4<f32>,
    roughness: f32,
    specular: f32,
    tile: vec2<f32>,
}

struct CameraUniform {
    position: vec3<f32>,
    view_proj: mat4x4<f32>,
}

struct Cascade {
    view_proj: mat4x4<f32>,
    offsets: vec4<f32>,
}

struct Light {
    cascades: array<Cascade, 4>,
    sun: vec4<f32>,
    color: vec4<f32>,
    shadows: vec4<f32>,
}

struct PointLight {
    position: vec4<f32>,
    color: vec4<f32>,
    direction: vec4<f32>,
    cone: vec4<f32>,
}

struct Lights {
    ambient: vec4<f32>,
    fog: vec4<f32>,
    count: vec4<u32>,
    items: array<PointLight, 32>,
}

struct Environment {
    sky: vec4<f32>,
    ground: vec4<f32>,
    sun: vec4<f32>,
}

const PI: f32 = 3.14159265;
const CASCADES: i32 = 4;
const CASCADE_BLEND: f32 = 0.85;

const OCCLUSION_FLOOR: f32 = 0.2;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var albedo_tex: texture_2d<f32>;
@group(0) @binding(2) var albedo_sampler: sampler;
@group(0) @binding(3) var normal_tex: texture_2d<f32>;
@group(0) @binding(4) var normal_sampler: sampler;
@group(0) @binding(5) var roughness_tex: texture_2d<f32>;
@group(0) @binding(6) var roughness_sampler: sampler;
@group(0) @binding(7) var occlusion_tex: texture_2d<f32>;
@group(0) @binding(8) var occlusion_sampler: sampler;
@group(1) @binding(0) var<uniform> cam_uniform: CameraUniform;
@group(2) @binding(0) var<uniform> light: Light;
@group(2) @binding(1) var<uniform> lights: Lights;
@group(2) @binding(2) var<uniform> environment: Environment;
@group(2) @binding(3) var sky_view: texture_2d<f32>;
@group(2) @binding(4) var sky_sampler: sampler;
@group(3) @binding(0) var shadow_map_0: texture_depth_2d;
@group(3) @binding(1) var shadow_map_1: texture_depth_2d;
@group(3) @binding(2) var shadow_map_2: texture_depth_2d;
@group(3) @binding(3) var shadow_map_3: texture_depth_2d;

var<push_constant> transform: mat4x4<f32>;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) texcoord: vec2<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) texcoord: vec2<f32>,
    @location(3) tangent: vec3<f32>,
    @location(4) bitangent: vec3<f32>,
}

@vertex
fn vertex(input: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let world = transform * vec4<f32>(input.position, 1.0);

    out.world = world.xyz;
    out.normal = (transform * vec4<f32>(input.normal, 0.0)).xyz;
    out.texcoord = input.texcoord;

    let local = abs(input.normal);
    let normal = normalize(out.normal);
    if local.y > local.x && local.y > local.z {
        out.tangent = normalize((transform * vec4<f32>(1.0, 0.0, 0.0, 0.0)).xyz);
        out.bitangent = cross(normal, out.tangent);
    } else {
        out.bitangent = normalize((transform * vec4<f32>(0.0, 1.0, 0.0, 0.0)).xyz);
        out.tangent = cross(out.bitangent, normal);
    }
    out.clip_position = cam_uniform.view_proj * world;

    return out;
}

fn stored_depth(cascade: i32, texel: vec2<i32>) -> f32 {
    switch cascade {
        case 0: { return textureLoad(shadow_map_0, texel, 0); }
        case 1: { return textureLoad(shadow_map_1, texel, 0); }
        case 2: { return textureLoad(shadow_map_2, texel, 0); }
        default: { return textureLoad(shadow_map_3, texel, 0); }
    }
}

fn cascade_position(cascade: i32, world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let c = light.cascades[cascade];
    let clip = c.view_proj * vec4<f32>(world + n * c.offsets.y, 1.0);
    let ndc = clip.xyz / clip.w;
    return vec4<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5, ndc.z, max(abs(ndc.x), abs(ndc.y)));
}

fn cascade_shadow(cascade: i32, position: vec4<f32>) -> f32 {
    let size = vec2<i32>(textureDimensions(shadow_map_0));
    let center = vec2<i32>(position.xy * vec2<f32>(size));
    let depth = position.z - light.cascades[cascade].offsets.x;

    var lit = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let texel = clamp(center + vec2<i32>(x, y), vec2<i32>(0), size - vec2<i32>(1));
            lit = lit + select(0.0, 1.0, depth <= stored_depth(cascade, texel));
        }
    }
    return lit / 9.0;
}

fn shadow_factor(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if light.shadows.x < 0.5 {
        return 1.0;
    }

    let edge = 1.0 - 4.0 * light.shadows.y;
    for (var cascade = 0; cascade < CASCADES; cascade = cascade + 1) {
        let position = cascade_position(cascade, world, n);
        if position.w < edge && position.z <= 1.0 {
            let lit = cascade_shadow(cascade, position);
            let fade = smoothstep(CASCADE_BLEND * edge, edge, position.w);
            if fade <= 0.0 {
                return lit;
            }
            if cascade == CASCADES - 1 {
                return mix(lit, 1.0, fade);
            }
            let next = cascade_position(cascade + 1, world, n);
            return mix(lit, cascade_shadow(cascade + 1, next), fade);
        }
    }
    return 1.0;
}

fn blinn(n: vec3<f32>, l: vec3<f32>, v: vec3<f32>, roughness: f32) -> f32 {
    let h = normalize(l + v);
    let alpha = roughness * roughness;
    let shininess = clamp(2.0 / max(alpha * alpha, 1e-4) - 2.0, 1.0, 2048.0);
    let fresnel = 0.04 + 0.96 * pow(1.0 - max(dot(h, v), 0.0), 5.0);
    return pow(max(dot(n, h), 0.0), shininess) * (shininess + 8.0) / 25.13 * fresnel * params.specular;
}

fn local_light(index: u32, world: vec3<f32>, n: vec3<f32>, v: vec3<f32>, albedo: vec3<f32>, roughness: f32) -> vec3<f32> {
    let item = lights.items[index];
    let offset = item.position.xyz - world;
    let dist = length(offset);
    let reach = item.position.w;
    if dist >= reach || dist <= 1e-4 {
        return vec3<f32>(0.0);
    }

    let l = offset / dist;
    let fade = clamp(1.0 - pow(dist / reach, 4.0), 0.0, 1.0);
    var attenuation = fade * fade / max(dist * dist, 0.01);

    if item.cone.z > 0.5 {
        let along = dot(-l, normalize(item.direction.xyz));
        attenuation = attenuation * smoothstep(item.cone.y, item.cone.x, along);
    }

    let n_dot_l = max(dot(n, l), 0.0);
    let radiance = item.color.rgb * item.color.w * attenuation;
    return radiance * n_dot_l * (albedo + vec3<f32>(blinn(n, l, v, roughness)));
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

fn sky_uv(dir: vec3<f32>) -> vec2<f32> {
    let latitude = asin(clamp(dir.y, -1.0, 1.0));
    let v = 0.5 + 0.5 * sign(latitude) * sqrt(abs(latitude) / (PI * 0.5));
    return vec2<f32>(atan2(dir.z, dir.x) / (2.0 * PI) + 0.5, v);
}

fn fog_color(world: vec3<f32>) -> vec3<f32> {
    let dir = normalize(world - cam_uniform.position);
    return textureSampleLevel(sky_view, sky_sampler, sky_uv(vec3<f32>(dir.x, max(dir.y, 0.0), dir.z)), 0.0).rgb;
}

@fragment
fn fragment(input: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let world = input.world;
    let facing = select(-1.0, 1.0, front);
    let surface = normalize(input.normal) * facing;
    let v = normalize(cam_uniform.position - world);

    let tiled = params.tile.x > 0.0;
    var uv = input.texcoord;
    if tiled {
        uv.x = dot(world, input.tangent) / params.tile.x;
        if params.tile.y > 0.0 {
            uv.y = -dot(world, input.bitangent) / params.tile.y;
        }
    }

    var n = surface;
    if tiled {
        let mapped = textureSample(normal_tex, normal_sampler, uv).xyz * 2.0 - 1.0;
        n = normalize(input.tangent * mapped.x + input.bitangent * mapped.y + surface * mapped.z);
    }

    let albedo = (textureSample(albedo_tex, albedo_sampler, uv) * params.base_color).rgb;
    let roughness = clamp(textureSample(roughness_tex, roughness_sampler, uv).r * params.roughness, 0.05, 1.0);
    let occlusion = mix(OCCLUSION_FLOOR, 1.0, textureSample(occlusion_tex, occlusion_sampler, uv).r);

    let sun_dir = normalize(light.sun.xyz);
    let sun_color = light.color.rgb * light.sun.w * environment.sun.rgb;
    let n_dot_l = max(dot(n, sun_dir), 0.0);
    let shadow = shadow_factor(world, n);
    let sun = sun_color * n_dot_l * shadow;

    let ambient = mix(environment.ground.rgb, environment.sky.rgb, n.y * 0.5 + 0.5) * lights.ambient.x * occlusion;

    var color = albedo * (sun * 0.9 + ambient) + sun * blinn(n, sun_dir, v, roughness);

    let count = min(lights.count.x, 32u);
    for (var i = 0u; i < count; i = i + 1u) {
        color = color + local_light(i, world, n, v, albedo, roughness);
    }

    color = mix(color, fog_color(world), fog_amount(world));

    return vec4<f32>(color, 1.0);
}
