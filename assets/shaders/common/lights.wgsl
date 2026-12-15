struct Cascade {
    view_proj: mat4x4<f32>,
    offsets: vec4<f32>,
}

struct Light {
    cascades: array<Cascade, CASCADES>,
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
    features: vec4<u32>,
    items: array<PointLight, MAX_LIGHTS>,
}
