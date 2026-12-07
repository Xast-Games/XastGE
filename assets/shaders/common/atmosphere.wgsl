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
