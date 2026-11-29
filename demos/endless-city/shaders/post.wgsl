struct Camera {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    eye_time: vec4<f32>,
    direction_day: vec4<f32>,
    settings: vec4<f32>,
    fog: vec4<f32>,
    night_fog: vec4<f32>,
    day_fog: vec4<f32>,
    night_tint: vec4<f32>,
    day_tint: vec4<f32>,
    display: vec4<f32>,
    vignette: vec4<f32>,
    focus: vec4<f32>,
    view_proj_prev: mat4x4<f32>,
    // velocityScale, maxBlur, numMotionBlurTaps, frame seconds (time.w)
    motion: vec4<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var smooth_sampler: sampler;
@group(0) @binding(4) var noise_tex: texture_2d<f32>;
@group(0) @binding(5) var repeat_sampler: sampler;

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

fn scene_at(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(scene, smooth_sampler, uv, 0.0).rgb;
}

fn luma(rgb: vec3<f32>) -> f32 {
    return rgb.r + (0.7152 / 0.2126) * rgb.g;
}

fn scan_span(center: vec2<f32>, step_uv: vec2<f32>, mean: f32, cutoff: f32) -> vec2<f32> {
    var uv = center;
    var delta = step_uv;
    var distance = 0.0;
    var sample_luma = mean;
    for (var i = 0u; i < 7u; i += 1u) {
        uv += delta;
        distance += length(delta);
        sample_luma = luma(scene_at(uv));
        if abs(sample_luma - mean) >= cutoff { break; }
        delta *= 1.33333;
    }
    return vec2(distance, sample_luma);
}

// The low-pass and edge search from the demo's fxaa.xsh.
fn fxaa(uv: vec2<f32>, pixel_size: vec2<f32>) -> vec3<f32> {
    let mid = scene_at(uv);
    let a = scene_at(uv + vec2(-0.5, -0.5) * pixel_size);
    let b = scene_at(uv + vec2(-0.5, 0.5) * pixel_size);
    let c = scene_at(uv + vec2(0.5, -0.5) * pixel_size);
    let d = scene_at(uv + vec2(0.5, 0.5) * pixel_size);
    let la = luma(a);
    let lb = luma(b);
    let lc = luma(c);
    let ld = luma(d);
    let lm = luma(mid);
    let upper = max(max(la, lb), max(lc, ld));
    let lower = min(min(la, lb), min(lc, ld));
    let range = upper - lower;
    let high = max(upper, lm);
    let full_range = high - min(lower, lm);
    let lowpass = (a + b + c + d) * 0.25;
    let weight = pow(max(range, 0.001) / max(full_range, 0.001), 2.0);
    if range <= high * camera.focus.w { return mix(lowpass, mid, weight); }

    let left = (la + lb) * 0.5;
    let right = (lc + ld) * 0.5;
    let top = (la + lc) * 0.5;
    let bottom = (lb + ld) * 0.5;
    let along_y = abs(top - bottom) <= abs(left - right);
    let negative = select(top, left, along_y);
    let positive = select(bottom, right, along_y);
    let towards_pos = abs(positive - lm) > abs(negative - lm);
    let mean = select(negative, positive, towards_pos);
    let unit = select(vec2(0.0, pixel_size.y), vec2(pixel_size.x, 0.0), along_y);
    let normal_step = select(-unit, unit, towards_pos);
    let span = vec2(pixel_size.x - unit.x, pixel_size.y - unit.y);
    let center = uv + normal_step * 0.5;
    let cutoff = abs(mean - lm) * 0.5;
    let n = scan_span(center, -span, mean, cutoff);
    let p = scan_span(center, span, mean, cutoff);
    let nearest = select(p, n, n.x < p.x);
    if (lm < mean) == (nearest.y < mean) { return mix(lowpass, mid, weight); }
    let offset = 0.5 - nearest.x / (n.x + p.x);
    return mix(lowpass, scene_at(uv + normal_step * offset), weight);
}

// directonalBlur from pp.psh: numTaps samples spread symmetrically along the
// screen velocity; short blurs keep FXAA on every tap.
fn directional_blur(uv: vec2<f32>, velocity: vec2<f32>, taps: i32, pixel_size: vec2<f32>) -> vec3<f32> {
    let step_uv = velocity / f32(taps);
    var sum = vec4(0.0, 0.0, 0.0, 0.001);
    for (var i = -taps + 1; i < taps; i += 2) {
        let tap = uv + f32(i) * step_uv;
        var color: vec3<f32>;
        if taps < 3 {
            color = fxaa(tap, pixel_size);
        } else {
            color = scene_at(tap);
        }
        sum += vec4(color, 1.0);
    }
    return sum.xyz / sum.w;
}

fn blurriness(distance: f32) -> f32 {
    let start = camera.focus.x;
    let limit = mix(start * camera.focus.y, start + camera.focus.y, 0.75);
    return smoothstep(start, limit, distance);
}

fn depth_of_field(uv: vec2<f32>, aspect: f32, strength: f32, color: vec3<f32>) -> vec3<f32> {
    if strength < 0.1 { return color; }
    let offsets = array(
        vec2(-0.22225, -0.17114), vec2(-0.57942, -0.44617), vec2(0.39146, 0.60719),
        vec2(-0.15014, -0.70667), vec2(-0.03709, 0.27804), vec2(0.33011, -0.64261),
        vec2(-0.72157, 0.03542), vec2(-0.09669, 0.72487), vec2(0.25934, -0.10690),
        vec2(0.68706, 0.22331), vec2(-0.53692, 0.48336), vec2(0.67610, -0.27870)
    );
    var blur = vec3(0.0);
    for (var i = 0u; i < 12u; i += 1u) {
        blur += scene_at(uv + offsets[i] * vec2(aspect, 1.0) * camera.focus.z);
    }
    return mix(color, blur / 12.0, strength);
}

@fragment
fn post_fs(@builtin(position) screen: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(scene));
    let pixel = vec2<i32>(screen.xy);
    let d = textureLoad(depth, pixel, 0);
    let uv = screen.xy / size;
    let aspect = size.y / size.x;
    let color_enabled = camera.settings.y == 0.0 || (camera.settings.y == 1.0 && uv.x <= 0.5);
    let position = world_at(screen.xy, d, size);
    let distance = length(position - camera.eye_time.xyz);
    let sharp = fxaa(uv, 1.0 / size);

    // Motion blur: reproject this pixel with last frame's view-projection.
    let prev = camera.view_proj_prev * vec4(position, 1.0);
    let prev_uv = prev.xy / prev.w * vec2(0.5, -0.5) + 0.5;
    // pp.psh divides by saturate(60 * time.w); the original never renders a
    // zero-length frame, so the first frame here simply has no blur.
    let frame_scale = saturate(60.0 * camera.motion.w);
    var velocity = vec2(0.0);
    if frame_scale > 0.0 {
        velocity = (uv - prev_uv) * camera.motion.x / frame_scale;
    }
    var speed = length(velocity);
    let max_speed = camera.motion.y;
    if speed > max_speed {
        velocity = max_speed * normalize(velocity);
        speed = max_speed;
    }
    let taps = i32(camera.motion.z * saturate(2.0 * speed / max_speed));
    var moving = sharp;
    if taps > 1 {
        moving = directional_blur(uv, velocity, taps, 1.0 / size);
    }

    let strength = blurriness(distance);
    var focused = sharp;
    if color_enabled {
        focused = depth_of_field(uv, aspect, strength, sharp);
    }
    var color = mix(focused, moving, saturate(100.0 * speed / (0.01 + strength)));
    let art_uv = vec2(uv.x, 1.0 - uv.y);
    if color_enabled {
        let radius = camera.vignette.z;
        let radial = length((art_uv - 0.5) * vec2(1.0, aspect));
        color *= 1.0 - camera.vignette.x * smoothstep(camera.vignette.y * radius, radius, radial);
    }
    let time = fract(camera.eye_time.w);
    let large_uv = art_uv / vec2(aspect, 1.0) + time * vec2(4.124494, 5.321547);
    let small_uv = large_uv * (size.y / 512.0) + time * vec2(2.449365, 2.154685);
    let big_noise = textureSampleLevel(noise_tex, repeat_sampler, large_uv, 0.0).rgb;
    let small_noise = textureSampleLevel(noise_tex, repeat_sampler, small_uv, 0.0).rgb;
    let noise = mix(small_noise, big_noise, 0.25);
    color = mix(color, color * (color + 2.0 * noise * (1.0 - color)), camera.vignette.w);
    // The navigation fader draws loading_f as black at |_fadeAmt| opacity.
    color *= 1.0 - camera.display.z;
    if camera.display.x > 0.5 {
        let linear = max(vec3(0.0), color);
        color = select(12.92 * linear, 1.055 * pow(linear, vec3(1.0 / 2.4)) - 0.055,
            linear > vec3(0.0031308));
    }
    return vec4(color, 1.0);
}
