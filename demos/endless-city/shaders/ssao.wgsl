// Hemisphere sampling, half-size far-depth resolve and edge-aware blur from the demo.
struct Camera {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    eye_time: vec4<f32>,
    direction_day: vec4<f32>,
};

struct AoParameters {
    rays: vec4<f32>,
    amount: vec4<f32>,
    blur: vec4<f32>,
    samples: array<vec4<f32>, 128>,
};

@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var<uniform> params: AoParameters;
@group(0) @binding(2) var depth_map: texture_depth_2d;
@group(0) @binding(3) var normal_map: texture_2d<f32>;
@group(0) @binding(4) var ao_map: texture_2d<f32>;
@group(0) @binding(5) var clamp_sampler: sampler;

@vertex
fn ao_vs(@builtin(vertex_index) vertex: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u)) * 2.0 - 1.0;
    return vec4(p, 0.0, 1.0);
}

fn depth_position(pixel: vec2<i32>, size: vec2<i32>) -> vec3<f32> {
    let origin = clamp(pixel, vec2(0), (size - vec2(1)) / 2) * 2;
    var selected = vec3<f32>(vec2<f32>(origin), 0.0);
    for (var sample_index = 0u; sample_index < 4u; sample_index += 1u) {
        let p = min(origin + vec2<i32>(i32(sample_index & 1u), i32(sample_index >> 1u)), size - vec2(1));
        let d = textureLoad(depth_map, p, 0);
        if d > selected.z { selected = vec3(vec2<f32>(p), d); }
    }
    return selected;
}

@fragment
fn ao_fs(@builtin(position) screen: vec4<f32>) -> @location(0) vec2<f32> {
    let pixel = vec2<i32>(screen.xy);
    let size = vec2<i32>(textureDimensions(depth_map));
    let reduced = vec2<f32>((size + vec2(1)) / 2);
    let picked = depth_position(pixel, size);
    if picked.z == 1.0 { return vec2(0.0); }
    let ndc = screen.xy / reduced * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let hom = camera.inverse_view_proj * vec4(ndc, picked.z, 1.0);
    let position = hom.xyz / hom.w;
    let forward = camera.direction_day.xyz;
    let right = normalize(cross(forward, vec3(0.0, 1.0, 0.0)));
    let up = cross(right, forward);
    let view_to_world = mat3x3(right, up, -forward);
    let normal = normalize(textureLoad(normal_map, vec2<i32>(picked.xy), 0).xyz);
    let eye_depth = dot(position - camera.eye_time.xyz, forward);
    let offset = params.samples[u32(pixel.x * pixel.y) % 128u].x;
    let origin = position + normal * params.rays.z * (1.0 + (1.0 + dot(normal, forward)) * eye_depth / 100.0);

    var occlusion = 0.0;
    let taps = u32(params.rays.x);
    for (var i = 0u; i < taps; i += 1u) {
        let sample_index = u32(f32(i) + (offset + 1.0) * 64.0) % 128u;
        let sample = params.samples[sample_index];
        let ray = view_to_world * sample.xyz;
        let direction = select(-1.0, 1.0, dot(ray, normal) >= 0.0);
        let ray_end = origin + ray * (sample.w * direction * params.rays.y);
        let clip = camera.view_proj * vec4(ray_end, 1.0);
        let p = (clip.xy / clip.w * vec2(0.5, -0.5) + 0.5) * reduced;
        if clip.w > 0.0 && distance(p, screen.xy) < params.rays.w {
            let sample_z = depth_position(vec2<i32>(p), size).z;
            // This is clip.w (linear eye depth) for the perspective used by the player.
            let sample_depth = 10000.0 / (10000.0 - sample_z * 9999.0);
            let diff = clip.w - sample_depth;
            if diff > eye_depth / 250.0 {
                occlusion += clamp(1.0 / diff + params.blur.w, 0.0, 1.0);
            }
        }
    }
    occlusion = max(0.0, sqrt(occlusion / f32(taps)) - params.amount.x) * params.amount.y;
    return vec2(occlusion, eye_depth);
}

fn blur_ao(screen: vec2<f32>, offset: vec2<f32>) -> vec2<f32> {
    let size = vec2<f32>(textureDimensions(ao_map));
    let coord = screen / size;
    let center = textureSampleLevel(ao_map, clamp_sampler, coord, 0.0).rg;
    if center.y == 0.0 { return vec2(0.0); }
    let radius = params.blur.x * (1.0 + clamp(10.0 / center.y, 0.0, 1.0) * 2.0);
    let weights = array(0.014157642, 0.043608607, 0.104611611, 0.195440219, 0.284363841,
        0.195440219, 0.104611611, 0.043608607, 0.014157642);
    var ao = 0.0;
    var weight = 0.0;
    for (var i = 0u; i < 9u; i += 1u) {
        let sample = textureSampleLevel(ao_map, clamp_sampler, coord + offset * radius * (f32(i) - 4.0), 0.0).rg;
        let diff = sample.y - center.y;
        if abs(diff) < params.blur.y || diff > params.blur.z * center.y {
            ao += sample.x * weights[i];
            weight += weights[i];
        }
    }
    return vec2(ao / weight, center.y);
}

@fragment
fn blur_x(@builtin(position) screen: vec4<f32>) -> @location(0) vec2<f32> {
    return blur_ao(screen.xy, vec2(1.0, 0.0));
}

@fragment
fn blur_y(@builtin(position) screen: vec4<f32>) -> @location(0) vec2<f32> {
    return blur_ao(screen.xy, vec2(0.0, 1.0));
}
