struct Camera {
    view: mat4x4<f32>,
    shadow: mat4x4<f32>,
    eye: vec4<f32>,
    sun: vec4<f32>,
    swing: vec4<f32>,
}
@group(0) @binding(0) var<uniform> cam: Camera;
@group(1) @binding(0) var repeat_tex: sampler;
@group(1) @binding(1) var clamp_tex: sampler;
@group(1) @binding(2) var marble: texture_2d<f32>;
@group(1) @binding(3) var ao: texture_2d<f32>;
@group(1) @binding(4) var ground: texture_2d<f32>;
@group(1) @binding(5) var dirt: texture_2d<f32>;
@group(1) @binding(6) var sign: texture_2d<f32>;
@group(1) @binding(7) var env: texture_cube<f32>;
@group(1) @binding(8) var shadow_tex: texture_depth_2d;
@group(1) @binding(9) var shadow_filter: sampler_comparison;

const AMBIENT = vec3(0.0727893, 0.0813042, 0.097561);
const SUN = vec3(1.10569, 0.884547, 0.773985);
const FOG = vec3(0.0295668, 0.0403668, 0.0772358);
const POISSON = array(
    vec2(-0.9420,-0.3991), vec2(0.9456,-0.7689), vec2(-0.0942,-0.9294), vec2(0.3450,0.2939),
    vec2(-0.9159,0.4577), vec2(-0.8154,-0.8791), vec2(-0.3828,0.2768), vec2(0.9748,0.7565),
    vec2(0.4432,-0.9751), vec2(0.5374,-0.4737), vec2(-0.2650,-0.4189), vec2(0.7920,0.1909),
    vec2(-0.2419,0.9971), vec2(-0.8141,0.9144), vec2(0.1998,0.7864), vec2(0.1438,-0.1410),
);

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
}
struct Fragment {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) light_position: vec4<f32>,
    @location(4) @interpolate(flat) mode: u32,
    @location(5) fog: f32,
    @location(6) ground_reflection: vec2<f32>,
}

fn rotate(v: vec3<f32>) -> vec3<f32> {
    let s = cam.swing.x;
    let c = cam.swing.y;
    return vec3(c * v.x - s * v.y, s * v.x + c * v.y, v.z);
}

fn pose(position: vec3<f32>, part: u32) -> vec3<f32> {
    if part >= 5u {
        return rotate(position) + vec3(0.0, 18.0, 0.0);
    }
    if part == 4u {
        return position + vec3(0.0, 18.0, 0.0);
    }
    return position;
}

@vertex fn vs_shadow(v: Vertex, @builtin(instance_index) part: u32) -> @builtin(position) vec4<f32> {
    return cam.shadow * vec4(pose(v.position, part), 1.0);
}

@vertex fn vs_scene(v: Vertex, @builtin(instance_index) mode: u32) -> Fragment {
    let part = mode % 8u;
    let original = pose(v.position, part);
    var world = original;
    if mode >= 8u { world.y = 1.96564 - world.y; }
    var normal = v.normal;
    if part >= 5u { normal = rotate(normal); }
    let dist = length(world.xz) * select(0.01, 1.0, part == 0u);
    let reflected_eye = reflect(normalize(world - cam.eye.xyz), vec3(0.0, 1.0, 0.0));
    return Fragment(cam.view * vec4(world, 1.0), world, normal, v.uv,
        cam.shadow * vec4(original, 1.0), mode,
        sqrt(clamp((dist - 75.6014) * 0.000167714, 0.0, 1.0)), reflected_eye.xz * 0.2);
}

fn sun_shadow(p: vec4<f32>) -> f32 {
    let q = p.xyz / p.w;
    let uv = q.xy * vec2(0.5, -0.5) + 0.5;
    if any(uv < vec2(0.0)) || any(uv > vec2(1.0)) { return 1.0; }
    var shadow = 0.0;
    for (var i = 0u; i < 16u; i++) {
        shadow += textureSampleCompareLevel(shadow_tex, shadow_filter, uv + POISSON[i] * 0.003, q.z - 0.00802749);
    }
    return pow(shadow / 16.0, 2.0);
}

fn column(origin: vec2<f32>, p: vec2<f32>, r: vec2<f32>) -> f32 {
    let delta = origin - p;
    let d = abs(dot(delta, vec2(r.y, -r.x))) / max(0.0001, length(r));
    return (1.0 - smoothstep(0.9, 1.3, d)) * max(0.0, dot(r, normalize(delta)));
}

@fragment fn fs_scene(v: Fragment) -> @location(0) vec4<f32> {
    let part = v.mode % 8u;
    let reflected = v.mode >= 8u;
    // Explicit derivatives preserve the authored mip filtering across the
    // material branches on WebGPU implementations with strict uniformity checks.
    let dx = dpdx(v.uv);
    let dy = dpdy(v.uv);
    let ground_dx = dpdx(v.ground_reflection);
    let ground_dy = dpdy(v.ground_reflection);
    let n = normalize(v.normal);
    let eye = normalize(v.world - cam.eye.xyz);
    var ray = reflect(eye, n);
    let env_color = textureSample(env, repeat_tex, ray.zyx).rgb;
    let light_dir = normalize(cam.sun.xyz);
    let spot = smoothstep(0.995123, 1.0, dot(normalize(cam.sun.xyz - v.world), light_dir));
    var shadow = 1.0;
    if spot > 0.001 { shadow = sun_shadow(v.light_position); }
    if part == 0u {
        let base = textureSampleGrad(ground, repeat_tex, v.uv, dx, dy).rgb;
        let fine = textureSampleGrad(dirt, repeat_tex, v.uv * 30.0, dx * 30.0, dy * 30.0).rgb;
        let reflection = textureSampleGrad(ground, repeat_tex, v.ground_reflection, ground_dx, ground_dy).rgb;
        let diffuse = mix(fine, base, pow(clamp(length(v.world.xz * 0.015) - 0.5, 0.0, 1.0), 0.25));
        let color = diffuse * (AMBIENT + shadow * light_dir.y * SUN * spot) + reflection * 0.16;
        return vec4(mix(color, FOG, v.fog), 1.0);
    }
    let sign_visible = part == 6u && cam.swing.z > 0.5;
    if part >= 4u && !sign_visible {
        ray.y *= select(1.0, -1.0, reflected);
        var columns = 0.0;
        for (var i = 0u; i < 6u; i++) {
            let angle = f32(i) * 1.04719755;
            columns += column(vec2(cos(angle), sin(angle)) * 10.25, v.world.xz, ray.xz);
        }
        columns += 1.0 - smoothstep(-0.4, 0.0, ray.y);
        columns += smoothstep(0.65, 0.68, ray.y);
        let gold = vec3(1.0, 0.756014, 0.37457);
        let sky = textureSampleLevel(env, repeat_tex, ray.zyx, 3.5).rgb;
        let sample_color = mix(sky, vec3(0.0243902, 0.0209291, 0.0172447), min(1.0, columns)) * gold;
        let height = pow(clamp((14.0 - v.world.y) / 8.0, 0.0, 1.0), 2.0);
        let spec = pow(max(0.0, dot(ray, light_dir)), 7.31959) * (SUN + gold) * 2.0 * max(0.1, shadow);
        let color = (pow(max(sample_color, vec3(0.0)), vec3(1.78007)) * 10.0 * height + spec)
            * select(1.0, 0.209622, reflected);
        return vec4(mix(color, FOG, v.fog), 1.0);
    }

    let material = textureSampleGrad(marble, repeat_tex, v.uv, dx, dy).rgb;
    let sign_color = textureSampleGrad(sign, clamp_tex, v.uv, dx, dy).rgb;
    let ambient_shadow = pow(textureSampleGrad(ao, clamp_tex, v.uv, dx, dy).r, 0.591065);
    let diffuse = select(material, sign_color, sign_visible) + max(0.0, -n.y) * SUN * 0.536082;
    let ndotl = clamp(dot(n, light_dir) * 0.75945 + 0.24055, 0.0, 1.0);
    let lighting = AMBIENT * select(ambient_shadow, 5.0, sign_visible) + shadow * ndotl * SUN * spot;
    let spec = pow(max(0.0, dot(ray, light_dir)), 26.701) * SUN * 36.0825 * max(0.1, shadow);
    let environment = (env_color + spec) * lighting;
    let amount = 0.274914 * clamp(10.0 * (1.0 - n.y), 0.0, 1.0) + 0.0023618;
    let under_floor = 1.0 - smoothstep(0.955, 0.985, v.world.y);
    var color = (diffuse * lighting + environment * amount) * select(1.0, 1.487972, part == 3u);
    color *= select(max(0.285223, 1.0 - under_floor), 0.75945, reflected);
    return vec4(mix(color, FOG, v.fog), max(0.553265, under_floor));
}

const SKY_TRI = array(vec2(-1.0,-1.0), vec2(3.0,-1.0), vec2(-1.0,3.0));
struct Sky {
    @builtin(position) pos: vec4<f32>,
    @location(0) ray: vec3<f32>,
}

@vertex fn vs_sky(@builtin(vertex_index) index: u32) -> Sky {
    let p = SKY_TRI[index];
    let right = vec3(cam.view[0].x, cam.view[1].x, cam.view[2].x);
    let up = vec3(cam.view[0].y, cam.view[1].y, cam.view[2].y);
    let forward = vec3(cam.view[0].w, cam.view[1].w, cam.view[2].w);
    return Sky(vec4(p, 1.0, 1.0), forward + right * p.x / dot(right, right) + up * p.y / dot(up, up));
}

@fragment fn fs_sky(v: Sky) -> @location(0) vec4<f32> {
    let ray = normalize(v.ray);
    let sky = vec3(ray.x, abs(ray.y), ray.z);
    let sun = SUN * 2.0 * pow(max(0.0, dot(sky, normalize(cam.sun.xyz))), 2.0)
        * select(1.0, 2.0, ray.y >= 0.0);
    return vec4(mix(FOG, SUN * vec3(0.5, 0.7, 1.0) + sun, pow(sky.y, 0.8)), 1.0);
}
