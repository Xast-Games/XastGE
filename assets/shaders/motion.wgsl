struct MotionView {
    jittered: mat4x4<f32>,
    current: mat4x4<f32>,
    previous: mat4x4<f32>,
}

struct MotionInstance {
    transform: mat4x4<f32>,
    previous: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> view: MotionView;

var<push_constant> instance: MotionInstance;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) current: vec4<f32>,
    @location(1) previous: vec4<f32>,
}

@vertex
fn vertex(@location(0) position: vec3<f32>) -> VertexOutput {
    let world = instance.transform * vec4<f32>(position, 1.0);
    var out: VertexOutput;
    out.clip_position = view.jittered * world;
    out.current = view.current * world;
    out.previous = view.previous * (instance.previous * vec4<f32>(position, 1.0));
    return out;
}

fn screen_uv(clip: vec4<f32>) -> vec2<f32> {
    let ndc = clip.xy / clip.w;
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

@fragment
fn fragment(input: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(screen_uv(input.current) - screen_uv(input.previous), 1.0, 1.0);
}
