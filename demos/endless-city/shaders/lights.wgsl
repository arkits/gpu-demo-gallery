struct Camera {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    eye_time: vec4<f32>,
    direction_day: vec4<f32>,
    settings: vec4<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(0) @binding(1) var depth: texture_depth_2d;

struct Light {
    @location(0) position: vec4<f32>,
    @location(1) color: vec4<f32>,
};
struct Sprite {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) position: vec4<f32>,
    @location(2) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn light_vs(v: Light, @builtin(vertex_index) i: u32) -> Sprite {
    let p = array(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0),
        vec2(-1.0, 1.0), vec2(1.0, -1.0), vec2(1.0, 1.0))[i];
    let dir = normalize(v.position.xyz - camera.eye_time.xyz);
    let right = normalize(cross(dir, vec3(0.0, 1.0, 0.0)) + vec3(0.00001, 0.0, 0.0));
    let up = normalize(cross(right, dir));
    let world = v.position.xyz + v.position.w * (right * p.x + up * p.y);
    return Sprite(camera.view_proj * vec4(world, 1.0), p, v.position, v.color);
}

fn world_at(pixel: vec2<f32>, d: f32, size: vec2<f32>) -> vec3<f32> {
    let ndc = pixel / size * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let h = camera.inverse_view_proj * vec4(ndc, d, 1.0);
    return h.xyz / h.w;
}

@fragment
fn light_fs(v: Sprite) -> @location(0) vec4<f32> {
    if camera.settings.y == 2.0 || (camera.settings.y == 1.0 && v.clip.x > camera.settings.x * 0.5) {
        discard;
    }
    let r = dot(v.uv, v.uv);
    if r > 1.0 {
        discard;
    }
    let size = vec2<f32>(textureDimensions(depth));
    let pixel = vec2<i32>(v.clip.xy);
    let d = textureLoad(depth, pixel, 0);
    let world = world_at(v.clip.xy, d, size);
    let lamp = v.position.xyz;
    let diff = lamp - world;
    let distance = length(diff);
    let toward_eye = normalize(camera.eye_time.xyz - world);
    let lamp_depth = length(lamp - camera.eye_time.xyz);
    let scene_depth = length(world - camera.eye_time.xyz);
    let glow_fade = smoothstep(-0.95, 0.2, scene_depth - lamp_depth);
    let halo = exp(-r * 17.0) * 0.17;
    let core = exp(-r * 160.0) * 0.70;
    var output = v.color.rgb * (core + halo) * glow_fade;
    if d < 0.9999 && distance < v.position.w {
        let max_pixel = vec2<i32>(size) - vec2(1);
        let sx = select(-1, 1, pixel.x < max_pixel.x);
        let sy = select(-1, 1, pixel.y < max_pixel.y);
        let ox = vec2(sx, 0);
        let oy = vec2(0, sy);
        let px = world_at(v.clip.xy + vec2<f32>(ox), textureLoad(depth, pixel + ox, 0), size);
        let py = world_at(v.clip.xy + vec2<f32>(oy), textureLoad(depth, pixel + oy, 0), size);
        let normal = cross(px - world, py - world);
        let n = normalize(normal + toward_eye * 0.0000001)
            * select(-1.0, 1.0, dot(normal, toward_eye) >= 0.0);
        let l = diff / max(0.001, distance);
        let fade = pow(1.0 - distance / v.position.w, 1.6);
        let diffuse = max(dot(l, n), 0.0);
        let specular = pow(max(dot(normalize(l + toward_eye), n), 0.0), 12.0);
        output += v.color.rgb * fade * (diffuse * 0.14 + specular * 0.25);
    }
    return vec4(output * v.color.w, 0.0);
}
