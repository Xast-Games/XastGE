const SUN_LIMIT: f32 = 30000.0;

@group(0) @binding(0) var<uniform> atmosphere: Atmosphere;
@group(0) @binding(1) var<uniform> environment: Environment;
@group(0) @binding(2) var sky_view: texture_2d<f32>;
@group(0) @binding(3) var sky_sampler: sampler;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> VertexOutput {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: VertexOutput;
    out.ndc = corner * 2.0 - 1.0;
    out.clip_position = vec4<f32>(out.ndc, 1.0, 1.0);
    return out;
}

@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    let far = atmosphere.inverse_view_proj * vec4<f32>(input.ndc, 1.0, 1.0);
    let dir = normalize(far.xyz / far.w - atmosphere.camera.xyz);
    var color = textureSampleLevel(sky_view, sky_sampler, sky_uv(dir), 0.0).rgb;

    let radius = atmosphere.sun_color.w;
    let angle = acos(clamp(dot(dir, atmosphere.sun.xyz), -1.0, 1.0));
    let disk = 1.0 - smoothstep(radius * 0.85, radius, angle);
    let sun = atmosphere.sun_color.rgb * atmosphere.sun.w * environment.sun.rgb / max(radius * radius, 1e-8);
    color = color + min(sun, vec3<f32>(SUN_LIMIT)) * disk;

    return vec4<f32>(color, 1.0);
}
