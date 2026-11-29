struct Camera {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    eye_time: vec4<f32>,
    direction_day: vec4<f32>,
    settings: vec4<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var smooth_sampler: sampler;

@vertex
fn post_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return vec4(p, 0.0, 1.0);
}

fn world_at(pixel: vec2<f32>, depth_value: f32, size: vec2<f32>) -> vec3<f32> {
    let ndc = pixel / size * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let p = camera.inverse_view_proj * vec4(ndc, depth_value, 1.0);
    return p.xyz / p.w;
}

fn read_depth(pixel: vec2<i32>, max_pixel: vec2<i32>) -> f32 {
    return textureLoad(depth, clamp(pixel, vec2(0), max_pixel), 0);
}

fn unit(seed: u32) -> f32 {
    return f32((seed * 1103515245u + 12345u) >> 8u) / 16777216.0;
}

@fragment
fn post_fs(@builtin(position) screen: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(scene));
    let max_pixel = vec2<i32>(size) - vec2(1);
    let pixel = vec2<i32>(screen.xy);
    let d = read_depth(pixel, max_pixel);
    let uv = screen.xy / size;
    let original = textureLoad(scene, pixel, 0).rgb;
    let right = textureLoad(scene, min(pixel + vec2(1, 0), max_pixel), 0).rgb;
    let down = textureLoad(scene, min(pixel + vec2(0, 1), max_pixel), 0).rgb;
    let contrast = max(length(original - right), length(original - down));
    let antialias = smoothstep(0.09, 0.48, contrast) * 0.46;
    var color = mix(original, textureSampleLevel(scene, smooth_sampler, uv + 0.22 / size, 0.0).rgb, antialias);

    if d < 0.9999 && camera.settings.y < 2.0 {
        let position = world_at(screen.xy, d, size);
        let dx0 = read_depth(pixel - vec2(1, 0), max_pixel);
        let dx1 = read_depth(pixel + vec2(1, 0), max_pixel);
        let dy0 = read_depth(pixel - vec2(0, 1), max_pixel);
        let dy1 = read_depth(pixel + vec2(0, 1), max_pixel);
        let sx = select(-1, 1, abs(dx1 - d) <= abs(dx0 - d));
        let sy = select(-1, 1, abs(dy1 - d) <= abs(dy0 - d));
        let px = world_at(screen.xy + vec2(f32(sx), 0.0), select(dx0, dx1, sx == 1), size);
        let py = world_at(screen.xy + vec2(0.0, f32(sy)), select(dy0, dy1, sy == 1), size);
        let toward_eye = normalize(camera.eye_time.xyz - position);
        let rn = cross(px - position, py - position);
        let n = normalize(rn + toward_eye * 0.0000001) * select(-1.0, 1.0, dot(rn, toward_eye) >= 0.0);
        let distance = length(position - camera.eye_time.xyz);
        var occlusion = 0.0;
        let pixel_radius = clamp(size.y * 2.8 / distance, 2.0, 90.0);
        let seed = u32(pixel.x & 1) + 2u * u32(pixel.y & 1);
        for (var i = 0u; i < 12u; i += 1u) {
            let theta = f32(i) * 2.3999632 + unit(seed + 23u) * 6.2831853;
            let r = sqrt((f32(i) + 0.55) / 12.0);
            let delta = vec2(cos(theta), sin(theta)) * r * pixel_radius;
            let q = clamp(pixel + vec2<i32>(delta), vec2(0), max_pixel);
            let depth_q = read_depth(q, max_pixel);
            if depth_q < 0.9999 {
                let offset = world_at(vec2<f32>(q) + vec2(0.5), depth_q, size) - position;
                let span = length(offset);
                let horizon = max(0.0, dot(offset / max(span, 0.001), n) - 0.13);
                occlusion += horizon * (1.0 - smoothstep(0.35, 10.0, span));
            }
        }
        color *= 1.0 - clamp(occlusion * 0.19, 0.0, 0.55);
        let blur = smoothstep(300.0, 750.0, distance) * 0.5;
        color = mix(color, textureSampleLevel(scene, smooth_sampler, uv + vec2(0.6, -0.5) / size, 0.0).rgb, blur);
    }
    let noise = unit(u32(pixel.x) * 11467u + u32(pixel.y) * 7043u + u32(camera.eye_time.w * 47.0) * 3253u);
    color += (noise - 0.5) * 0.014 * smoothstep(0.0, 0.32, max(color.r, max(color.g, color.b)));
    return vec4(color, 1.0);
}
