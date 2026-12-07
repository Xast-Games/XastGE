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

struct Caster {
    transform: mat4x4<f32>,
    cascade: vec4<u32>,
}

@group(0) @binding(0) var<uniform> light: Light;

var<push_constant> caster: Caster;

struct VertexInput {
    @location(0) position: vec3<f32>,
}

@vertex
fn vertex(input: VertexInput) -> @builtin(position) vec4<f32> {
    return light.cascades[caster.cascade.x].view_proj * caster.transform * vec4<f32>(input.position, 1.0);
}

@fragment
fn fragment() {
}
