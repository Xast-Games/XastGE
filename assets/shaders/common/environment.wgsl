const PI: f32 = 3.14159265;

struct Environment {
    sky: vec4<f32>,
    ground: vec4<f32>,
    sun: vec4<f32>,
}

fn sky_uv(dir: vec3<f32>) -> vec2<f32> {
    let latitude = asin(clamp(dir.y, -1.0, 1.0));
    let v = 0.5 + 0.5 * sign(latitude) * sqrt(abs(latitude) / (PI * 0.5));
    return vec2<f32>(atan2(dir.z, dir.x) / (2.0 * PI) + 0.5, v);
}

fn sky_direction(uv: vec2<f32>) -> vec3<f32> {
    let azimuth = (uv.x - 0.5) * 2.0 * PI;
    let s = uv.y * 2.0 - 1.0;
    let latitude = sign(s) * s * s * PI * 0.5;
    return vec3<f32>(cos(latitude) * cos(azimuth), sin(latitude), cos(latitude) * sin(azimuth));
}
