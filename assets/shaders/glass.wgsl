const GLASS_THICKNESS: f32 = 0.08;
const GLASS_BLUR: f32 = 0.02;
const GLASS_TAPS: u32 = 8u;

@group(4) @binding(0) var behind_tex: texture_2d<f32>;
@group(4) @binding(1) var behind_sampler: sampler;

fn screen_uv(world: vec3<f32>) -> vec2<f32> {
    let clip = cam_uniform.view_proj * vec4<f32>(world, 1.0);
    let ndc = clip.xy / max(clip.w, 1e-4);
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

fn behind_glass(at: vec2<f32>, size: vec2<f32>, roughness: f32) -> vec3<f32> {
    let spread = roughness * roughness * GLASS_BLUR * vec2<f32>(size.y / size.x, 1.0);
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < GLASS_TAPS; i = i + 1u) {
        sum = sum + textureSampleLevel(behind_tex, behind_sampler, at + vogel(i, GLASS_TAPS, 0.0) * spread, 0.0).rgb;
    }
    return sum / f32(GLASS_TAPS);
}

@fragment
fn refracted(input: VertexOutput, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let world = input.world;
    let surface = normalize(input.normal) * select(-1.0, 1.0, front);
    let v = normalize(cam_uniform.position - world);

    let mapped_uv = mapping(input, surface, v);
    let uv = mapped_uv.uv;
    var frame = uv_frame(mapped_uv.gradients);
    if params.tile.x > 0.0 {
        frame = Frame(input.tangent, input.bitangent);
    }
    let mapped = textureSample(normal_tex, normal_sampler, uv).xyz * 2.0 - 1.0;
    let n = normalize(frame.tangent * mapped.x + frame.bitangent * mapped.y + surface * mapped.z);

    let base = textureSample(albedo_tex, albedo_sampler, uv) * params.base_color;
    let roughness = clamp(textureSample(roughness_tex, roughness_sampler, uv).r * params.roughness, 0.05, 1.0);

    let eta = 1.0 / max(params.ior, 1.0);
    let bent = refract(-v, n, eta) * GLASS_THICKNESS;
    let straight = refract(-v, surface, eta) * GLASS_THICKNESS;
    let size = vec2<f32>(textureDimensions(behind_tex));
    let at = input.clip_position.xy / size + screen_uv(world + bent) - screen_uv(world + straight);
    let fresnel = 0.04 + 0.96 * pow(1.0 - max(dot(n, v), 0.0), 5.0);
    let clarity = params.transmission * (1.0 - fresnel);
    let through = behind_glass(at, size, roughness) * base.rgb * clarity;

    let matte = base.rgb * (1.0 - params.transmission);
    let sun_dir = normalize(light.sun.xyz);
    let n_dot_l = max(dot(n, sun_dir), 0.0);
    let sun = sun_radiance() * n_dot_l * sun_shadow(world, surface, n_dot_l);

    var ambient = ambient_light(n, 1.0);
    var glint = vec3<f32>(0.0);
    if input.lightmap.x >= 0.0 {
        let baked = baked_light(input.lightmap);
        ambient = bent_light(baked, n, surface) * baked.detail;
        let strength = length(baked.toward);
        if strength > 1e-3 {
            glint = baked.light * strength * blinn(n, baked.toward / strength, v, roughness) * baked.detail;
        }
    }

    var color = matte * (sun * 0.9 + ambient) + ambient * fresnel + sun * blinn(n, sun_dir, v, roughness) + glint;

    let lightmapped = input.lightmap.x >= 0.0;
    let count = min(lights.count.x, MAX_LIGHTS);
    for (var i = 0u; i < count; i = i + 1u) {
        if lightmapped && lights.items[i].cone.w > 0.5 {
            continue;
        }
        color = color + local_light(i, world, n, v, matte, roughness);
    }
    color = color + textureSample(emissive_tex, emissive_sampler, uv).rgb * params.emissive.rgb;

    let fogged = mix(color, fog_color(world), fog_amount(world) * (1.0 - clarity));
    return vec4<f32>(fogged + through, 1.0);
}
