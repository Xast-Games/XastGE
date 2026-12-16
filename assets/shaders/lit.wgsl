struct Params {
    base_color: vec4<f32>,
    roughness: f32,
    specular: f32,
    tile: vec2<f32>,
    cutout: f32,
    depth: f32,
    transmission: f32,
    ior: f32,
    emissive: vec4<f32>,
}

const OCCLUSION_FLOOR: f32 = 0.2;
const PARALLAX_MAX_STEPS: f32 = 16.0;
const PARALLAX_MIN_STEPS: f32 = 4.0;
const PARALLAX_PIXELS_PER_STEP: f32 = 2.0;
const PARALLAX_REFINE_STEPS: u32 = 4u;
const PARALLAX_FADE_PIXELS: vec2<f32> = vec2<f32>(1.0, 4.0);
const PARALLAX_GRAZE: f32 = 0.15;

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var albedo_tex: texture_2d<f32>;
@group(0) @binding(2) var albedo_sampler: sampler;
@group(0) @binding(3) var normal_tex: texture_2d<f32>;
@group(0) @binding(4) var normal_sampler: sampler;
@group(0) @binding(5) var roughness_tex: texture_2d<f32>;
@group(0) @binding(6) var roughness_sampler: sampler;
@group(0) @binding(7) var occlusion_tex: texture_2d<f32>;
@group(0) @binding(8) var occlusion_sampler: sampler;
@group(0) @binding(9) var height_tex: texture_2d<f32>;
@group(0) @binding(10) var height_sampler: sampler;
@group(0) @binding(11) var emissive_tex: texture_2d<f32>;
@group(0) @binding(12) var emissive_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) texcoord: vec2<f32>,
    @location(3) lightmap: vec2<f32>,
}

struct VertexOutput {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) texcoord: vec2<f32>,
    @location(3) tangent: vec3<f32>,
    @location(4) bitangent: vec3<f32>,
    @location(5) lightmap: vec2<f32>,
}

@vertex
fn vertex(input: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let transform = instance.transform;
    let world = transform * vec4<f32>(input.position, 1.0);

    out.world = world.xyz;
    out.normal = (transform * vec4<f32>(input.normal, 0.0)).xyz;
    out.texcoord = input.texcoord;
    out.lightmap = lightmap_uv(input.position, input.normal, input.lightmap);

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

struct Frame {
    tangent: vec3<f32>,
    bitangent: vec3<f32>,
}

struct Gradients {
    u: vec3<f32>,
    v: vec3<f32>,
}

fn uv_gradients(n: vec3<f32>, p: vec3<f32>, uv: vec2<f32>) -> Gradients {
    let dp1 = dpdx(p);
    let dp2 = dpdy(p);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let across1 = cross(n, dp1);
    let across2 = cross(dp2, n);
    let det = dot(dp1, across2);
    if abs(det) < 1e-24 {
        return Gradients(vec3<f32>(0.0), vec3<f32>(0.0));
    }
    return Gradients((across2 * duv1.x + across1 * duv2.x) / det, (across2 * duv1.y + across1 * duv2.y) / det);
}

fn uv_frame(gradients: Gradients) -> Frame {
    let size = max(dot(gradients.u, gradients.u), dot(gradients.v, gradients.v));
    if size < 1e-20 {
        return Frame(vec3<f32>(0.0), vec3<f32>(0.0));
    }
    let scale = inverseSqrt(size);
    return Frame(gradients.u * scale, -gradients.v * scale);
}

fn height_gap(uv: vec2<f32>, reach: vec2<f32>, layer: f32, uv_dx: vec2<f32>, uv_dy: vec2<f32>) -> f32 {
    return layer - (1.0 - textureSampleGrad(height_tex, height_sampler, uv - reach * layer, uv_dx, uv_dy).r);
}

fn parallax(uv: vec2<f32>, uv_dx: vec2<f32>, uv_dy: vec2<f32>, gradients: Gradients, n: vec3<f32>, v: vec3<f32>) -> vec2<f32> {
    let facing = dot(v, n);
    let slide = (v - n * facing) / max(facing, PARALLAX_GRAZE) * params.depth;
    let full_reach = vec2<f32>(dot(gradients.u, slide), dot(gradients.v, slide));
    let footprint = max(max(length(uv_dx), length(uv_dy)), 1e-8);
    let pixels = length(full_reach) / footprint;
    if pixels <= PARALLAX_FADE_PIXELS.x {
        return uv;
    }
    let reach = full_reach * smoothstep(PARALLAX_FADE_PIXELS.x, PARALLAX_FADE_PIXELS.y, pixels);
    let steps = u32(clamp(ceil(pixels / PARALLAX_PIXELS_PER_STEP), PARALLAX_MIN_STEPS, PARALLAX_MAX_STEPS));
    let stride = 1.0 / f32(steps);

    var below = 0.0;
    var below_gap = -1.0;
    var above = 1.0;
    var above_gap = 0.0;
    var hit = false;
    for (var i = 0u; i <= steps; i = i + 1u) {
        let layer = f32(i) * stride;
        let gap = height_gap(uv, reach, layer, uv_dx, uv_dy);
        if gap >= 0.0 {
            above = layer;
            above_gap = gap;
            hit = true;
            break;
        }
        below = layer;
        below_gap = gap;
    }
    if !hit {
        return uv - reach;
    }

    for (var i = 0u; i < PARALLAX_REFINE_STEPS; i = i + 1u) {
        let layer = (below + above) * 0.5;
        let gap = height_gap(uv, reach, layer, uv_dx, uv_dy);
        if gap >= 0.0 {
            above = layer;
            above_gap = gap;
        } else {
            below = layer;
            below_gap = gap;
        }
    }
    let layer = mix(above, below, above_gap / max(above_gap - below_gap, 1e-5));
    return uv - reach * layer;
}

struct Mapping {
    uv: vec2<f32>,
    gradients: Gradients,
}

fn mapping(input: VertexOutput, surface: vec3<f32>, v: vec3<f32>) -> Mapping {
    var uv = input.texcoord;
    if params.tile.x > 0.0 {
        uv.x = dot(input.world, input.tangent) / params.tile.x;
        if params.tile.y > 0.0 {
            uv.y = -dot(input.world, input.bitangent) / params.tile.y;
        }
    }

    let gradients = uv_gradients(surface, input.world, uv);
    let uv_dx = dpdx(uv);
    let uv_dy = dpdy(uv);
    if params.depth > 0.0 && lights.features.x != 0u {
        uv = parallax(uv, uv_dx, uv_dy, gradients, surface, v);
    }
    return Mapping(uv, gradients);
}

@fragment
fn prepass(input: VertexOutput, @builtin(front_facing) front: bool) {
    if params.cutout <= 0.0 {
        return;
    }
    let surface = normalize(input.normal) * select(-1.0, 1.0, front);
    let v = normalize(cam_uniform.position - input.world);
    let uv = mapping(input, surface, v).uv;
    if (textureSample(albedo_tex, albedo_sampler, uv) * params.base_color).a < params.cutout {
        discard;
    }
}

@fragment
fn fragment(input: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let world = input.world;
    let facing = select(-1.0, 1.0, front);
    let surface = normalize(input.normal) * facing;
    let v = normalize(cam_uniform.position - world);

    let mapped_uv = mapping(input, surface, v);
    let uv = mapped_uv.uv;
    let gradients = mapped_uv.gradients;

    var frame = uv_frame(gradients);
    if params.tile.x > 0.0 {
        frame = Frame(input.tangent, input.bitangent);
    }
    let mapped = textureSample(normal_tex, normal_sampler, uv).xyz * 2.0 - 1.0;
    let n = normalize(frame.tangent * mapped.x + frame.bitangent * mapped.y + surface * mapped.z);

    let base = textureSample(albedo_tex, albedo_sampler, uv) * params.base_color;
    let roughness = clamp(textureSample(roughness_tex, roughness_sampler, uv).r * params.roughness, 0.05, 1.0);
    let occlusion = mix(OCCLUSION_FLOOR, 1.0, textureSample(occlusion_tex, occlusion_sampler, uv).r);
    if base.a < params.cutout {
        discard;
    }
    let albedo = base.rgb;

    let sun_dir = normalize(light.sun.xyz);
    let sun_color = sun_radiance();
    let n_dot_l = max(dot(n, sun_dir), 0.0);
    let shadow = sun_shadow(world, surface, n_dot_l);
    let sun = sun_color * n_dot_l * shadow;

    var ambient = ambient_light(n, occlusion);
    var glint = vec3<f32>(0.0);
    if input.lightmap.x >= 0.0 {
        let baked = baked_light(input.lightmap);
        ambient = bent_light(baked, n, surface) * occlusion * baked.detail;
        let strength = length(baked.toward);
        if strength > 1e-3 {
            glint = baked.light * strength * blinn(n, baked.toward / strength, v, roughness) * occlusion * baked.detail;
        }
    }

    var color = albedo * (sun * 0.9 + ambient) + sun * blinn(n, sun_dir, v, roughness) + glint;

    let lightmapped = input.lightmap.x >= 0.0;
    let count = min(lights.count.x, MAX_LIGHTS);
    for (var i = 0u; i < count; i = i + 1u) {
        if lightmapped && lights.items[i].cone.w > 0.5 {
            continue;
        }
        color = color + local_light(i, world, n, v, albedo, roughness);
    }
    color = color + textureSample(emissive_tex, emissive_sampler, uv).rgb * params.emissive.rgb;

    return vec4<f32>(apply_fog(color, world), base.a);
}
