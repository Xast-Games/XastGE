struct Params {
    inverse_view_proj: mat4x4<f32>,
    previous_view_proj: mat4x4<f32>,
    jitter: vec2<f32>,
    history: f32,
    padding: f32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var velocity: texture_2d<f32>;
@group(0) @binding(4) var history: texture_2d<f32>;
@group(0) @binding(5) var history_sampler: sampler;
@group(0) @binding(6) var output: texture_storage_2d<rgba16float, write>;

const BLEND: f32 = 0.1;
const CLIP: f32 = 1.25;
const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
const BRIGHTEST: f32 = 60000.0;

fn compress(color: vec3<f32>) -> vec3<f32> {
    return color / (1.0 + dot(color, LUMA));
}

fn expand(color: vec3<f32>) -> vec3<f32> {
    let expanded = color / max(1.0 - dot(color, LUMA), 1.0 / (1.0 + BRIGHTEST));
    return clamp(expanded, vec3<f32>(0.0), vec3<f32>(BRIGHTEST));
}

fn finite(color: vec3<f32>) -> vec3<f32> {
    return select(clamp(color, vec3<f32>(0.0), vec3<f32>(BRIGHTEST)), vec3<f32>(0.0), color != color);
}

fn load_scene(pixel: vec2<i32>) -> vec3<f32> {
    return compress(finite(textureLoad(scene, pixel, 0).rgb));
}

fn to_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        0.25 * c.r + 0.5 * c.g + 0.25 * c.b,
        0.5 * c.r - 0.5 * c.b,
        -0.25 * c.r + 0.5 * c.g - 0.25 * c.b,
    );
}

fn from_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

fn screen_uv(clip: vec4<f32>) -> vec2<f32> {
    let ndc = clip.xy / clip.w;
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

fn motion(pixel: vec2<i32>, size: vec2<f32>) -> vec2<f32> {
    let stored = textureLoad(velocity, pixel, 0);
    if stored.z > 0.5 {
        return stored.xy;
    }
    let uv = (vec2<f32>(pixel) + 0.5) / size;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let world = params.inverse_view_proj * vec4<f32>(ndc, textureLoad(depth, pixel, 0), 1.0);
    let previous = screen_uv(params.previous_view_proj * vec4<f32>(world.xyz / world.w, 1.0));
    let jitter = vec2<f32>(params.jitter.x, -params.jitter.y) * 0.5;
    return uv - jitter - previous;
}

fn sample_history(uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let position = uv * size;
    let centre = floor(position - 0.5) + 0.5;
    let f = position - centre;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let t0 = (centre - 1.0) / size;
    let t12 = (centre + w2 / w12) / size;
    let t3 = (centre + 2.0) / size;

    var xs = array<f32, 3>(t0.x, t12.x, t3.x);
    var ys = array<f32, 3>(t0.y, t12.y, t3.y);
    var wx = array<f32, 3>(w0.x, w12.x, w3.x);
    var wy = array<f32, 3>(w0.y, w12.y, w3.y);
    var color = vec3<f32>(0.0);
    var total = 0.0;
    for (var j = 0; j < 3; j++) {
        for (var i = 0; i < 3; i++) {
            let w = wx[i] * wy[j];
            color += textureSampleLevel(history, history_sampler, vec2<f32>(xs[i], ys[j]), 0.0).rgb * w;
            total += w;
        }
    }
    return finite(color / total);
}

@compute @workgroup_size(16, 16)
fn compute(@builtin(global_invocation_id) id: vec3<u32>) {
    let dimensions = textureDimensions(scene);
    if id.x >= dimensions.x || id.y >= dimensions.y {
        return;
    }
    let size = vec2<f32>(dimensions);
    let pixel = vec2<i32>(id.xy);
    let limit = vec2<i32>(dimensions) - 1;

    let current = load_scene(pixel);
    var mean = vec3<f32>(0.0);
    var square = vec3<f32>(0.0);
    var low = vec3<f32>(1e9);
    var high = vec3<f32>(-1e9);
    var nearest = pixel;
    var nearest_depth = 2.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let at = clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), limit);
            let c = to_ycocg(load_scene(at));
            mean += c;
            square += c * c;
            low = min(low, c);
            high = max(high, c);
            let d = textureLoad(depth, at, 0);
            if d < nearest_depth {
                nearest_depth = d;
                nearest = at;
            }
        }
    }
    mean /= 9.0;
    let deviation = sqrt(max(square / 9.0 - mean * mean, vec3<f32>(0.0)));
    low = max(low, mean - CLIP * deviation);
    high = min(high, mean + CLIP * deviation);

    let uv = (vec2<f32>(pixel) + 0.5) / size;
    let previous = uv - motion(nearest, size);
    let outside = any(previous < vec2<f32>(0.0)) || any(previous > vec2<f32>(1.0));
    let blend = select(BLEND, 1.0, params.history < 0.5 || outside);
    let past = from_ycocg(clamp(to_ycocg(compress(sample_history(previous, size))), low, high));
    let result = mix(past, current, blend);
    textureStore(output, pixel, vec4<f32>(expand(result), 1.0));
}
