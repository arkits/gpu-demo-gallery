diagnostic(off, derivative_uniformity);

struct Frame {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    eye_time: vec4<f32>,
    direction_day: vec4<f32>,
    // viewport width, shading mode, wireframe, headlamp
    settings: vec4<f32>,
    // fog distance and exponent, terrain height and exponent
    fog: vec4<f32>,
    night_fog: vec4<f32>,
    day_fog: vec4<f32>,
    night_tint: vec4<f32>,
    day_tint: vec4<f32>,
    // 1 for explicit gamma encoding into a non-sRGB swapchain
    gamma: vec4<f32>,
};
@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var repeat_sampler: sampler;
@group(0) @binding(2) var clamp_sampler: sampler;
@group(0) @binding(3) var normal_maps: texture_2d_array<f32>;
@group(0) @binding(4) var displacement: texture_2d_array<f32>;
@group(0) @binding(5) var tile_atlas: texture_2d_array<f32>;
@group(0) @binding(6) var sky_night: texture_cube<f32>;
@group(0) @binding(7) var sky_day: texture_cube<f32>;
@group(0) @binding(8) var car_map: texture_2d<f32>;
@group(0) @binding(9) var cloud_map: texture_2d<f32>;
struct Materials {
    tint: array<vec4<f32>, 32>,
    color_uv: array<vec4<f32>, 32>,
    spec_uv: array<vec4<f32>, 32>,
    spec: array<vec4<f32>, 32>,
    options: array<vec4<f32>, 32>,
    detail: array<vec4<f32>, 32>,
    ambient_inside_day: array<vec4<f32>, 4>,
    ambient_inside_night: array<vec4<f32>, 4>,
    ambient_outside_day: array<vec4<f32>, 4>,
    ambient_outside_night: array<vec4<f32>, 4>,
    reflect_inside_day: array<vec4<f32>, 4>,
    reflect_inside_night: array<vec4<f32>, 4>,
    reflect_outside_day: array<vec4<f32>, 4>,
    reflect_outside_night: array<vec4<f32>, 4>,
    contrast: array<vec4<f32>, 4>,
    fresnel_reflection: array<vec4<f32>, 4>,
    ambient_mix: array<vec4<f32>, 4>,
    reflect_speckle: array<vec4<f32>, 4>,
    sun_diffuse_day: vec4<f32>,
    sun_diffuse_night: vec4<f32>,
    sun_ambient_day: vec4<f32>,
    sun_ambient_night: vec4<f32>,
    sun_grade_day: vec4<f32>,
    sun_grade_night: vec4<f32>,
    sun_spec: array<vec4<f32>, 4>,
    sun_spec_max: array<vec4<f32>, 4>,
    sun_controls: array<vec4<f32>, 4>,
    sun_shadow: vec4<f32>,
    fog_variation: vec4<f32>,
    fog_features: vec4<f32>,
    grunge_height: vec4<f32>,
    speckle_scale_bias: vec4<f32>,
    under_day: vec4<f32>,
    under_night: vec4<f32>,
};
@group(0) @binding(11) var<uniform> materials: Materials;
@group(0) @binding(12) var ambient_night: texture_cube<f32>;
@group(0) @binding(13) var ambient_day: texture_cube<f32>;
@group(0) @binding(14) var reflect_night: texture_cube<f32>;
@group(0) @binding(15) var reflect_day: texture_cube<f32>;
@group(0) @binding(16) var city_noise: texture_2d<f32>;
@group(0) @binding(17) var fog_noise: texture_3d<f32>;
@group(0) @binding(18) var speckle_tex: texture_2d<f32>;
@group(1) @binding(0) var sun_map: texture_depth_2d;
@group(1) @binding(1) var sun_sampler: sampler_comparison;
@group(0) @binding(10) var<uniform> shadow_proj: mat4x4<f32>;

struct Vertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) edge: vec3<f32>,
    @location(4) basis_x: vec4<f32>,
    @location(5) basis_y: vec4<f32>,
    @location(6) basis_z: vec4<f32>,
    @location(7) origin: vec4<f32>,
    @location(8) color: vec4<f32>,
    // normal/displacement layer, material, subdivision level, object kind
    @location(9) flags: vec4<f32>,
    @location(10) block: vec2<f32>,
};

struct Fragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(linear) edge: vec3<f32>,
    @location(4) @interpolate(flat) color: vec4<f32>,
    @location(5) @interpolate(flat) flags: vec4<f32>,
    @location(6) @interpolate(flat) normal_x: vec3<f32>,
    @location(7) @interpolate(flat) normal_y: vec3<f32>,
    @location(8) @interpolate(flat) normal_z: vec3<f32>,
    @location(9) @interpolate(flat) part_scale: f32,
};

fn sky_color(dir: vec3<f32>) -> vec3<f32> {
    let night = pow(textureSampleLevel(sky_night, clamp_sampler, dir, 0.0).rgb,
        vec3(frame.night_tint.w)) * frame.night_tint.rgb;
    let day = pow(textureSampleLevel(sky_day, clamp_sampler, dir, 0.0).rgb,
        vec3(frame.day_tint.w)) * frame.day_tint.rgb;
    let sun = max(0.0, dot(dir, normalize(vec3(-1.0, 1.0, -1.0))));
    return mix(night, day, frame.direction_day.w)
        + (pow(sun, 6000.0) + 0.5 * pow(sun, 50.0)) * clamp(5.0 * frame.direction_day.w - 4.0, 0.0, 1.0) * materials.fog_variation.w;
}


@group(1) @binding(2) var scene_depth: texture_depth_2d;
@group(1) @binding(3) var light_overlays: texture_2d<f32>;

fn world_at(pixel: vec2<f32>, depth_value: f32, size: vec2<f32>) -> vec3<f32> {
    let ndc = pixel / size * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let p = frame.inverse_view_proj * vec4(ndc, depth_value, 1.0);
    return p.xyz / p.w;
}

fn read_depth(pixel: vec2<i32>, max_pixel: vec2<i32>) -> f32 {
    return textureLoad(scene_depth, clamp(pixel, vec2(0), max_pixel), 0);
}

fn unit(seed: u32) -> f32 {
    return f32((seed * 1103515245u + 12345u) >> 8u) / 16777216.0;
}

fn ambient_occlusion(screen: vec2<f32>, d: f32, size: vec2<f32>, position: vec3<f32>) -> f32 {
    let pixel = vec2<i32>(screen);
    let max_pixel = vec2<i32>(size) - vec2(1);
    let distance = length(position - frame.eye_time.xyz);
    let dx0 = read_depth(pixel - vec2(1, 0), max_pixel);
    let dx1 = read_depth(pixel + vec2(1, 0), max_pixel);
    let dy0 = read_depth(pixel - vec2(0, 1), max_pixel);
    let dy1 = read_depth(pixel + vec2(0, 1), max_pixel);
    let sx = select(-1, 1, abs(dx1 - d) <= abs(dx0 - d));
    let sy = select(-1, 1, abs(dy1 - d) <= abs(dy0 - d));
    let px = world_at(screen + vec2(f32(sx), 0.0), select(dx0, dx1, sx == 1), size);
    let py = world_at(screen + vec2(0.0, f32(sy)), select(dy0, dy1, sy == 1), size);
    let toward_eye = normalize(frame.eye_time.xyz - position);
    let rn = cross(px - position, py - position);
    let n = normalize(rn + toward_eye * 0.0000001) * select(-1.0, 1.0, dot(rn, toward_eye) >= 0.0);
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
    return clamp(occlusion * 0.19, 0.0, 0.55);
}

fn atmosphere(world: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    let p = vec3(world.x, abs(world.y), world.z);
    let time = frame.eye_time.w;
    let noise_uv = 0.001 / materials.fog_features.x;
    let rise = time * materials.fog_features.z;
    let drift_a = textureSampleLevel(city_noise, repeat_sampler,
        (p.xz - vec2(p.y, 0.0)) * noise_uv + vec2(rise * 0.0025, 0.0), 0.0).r * 2.0 - 0.5;
    let drift_b = textureSampleLevel(city_noise, repeat_sampler,
        (p.xz - vec2(0.0, p.y)) * noise_uv + vec2(0.0, rise * 0.0017), 0.0).r * 2.0 - 0.5;
    let ground = pow(smoothstep(0.0, 1.0,
        (frame.fog.z - p.y + (drift_a + drift_b) * materials.fog_features.y) / frame.fog.z), frame.fog.w);
    let scale = materials.fog_variation.y;
    let speed = materials.fog_variation.z;
    let octave = 0.456789;
    let flow = vec3(0.0, time * speed, 0.0);
    let noise_a = textureSampleLevel(fog_noise, repeat_sampler, p * scale - flow / (octave * octave), 0.0).r;
    let noise_b = textureSampleLevel(fog_noise, repeat_sampler, p * scale * octave - flow / octave, 0.0).r;
    let noise_c = textureSampleLevel(fog_noise, repeat_sampler, p * scale * octave * octave - flow, 0.0).r;
    let variation = (2.0 * (noise_a * octave * octave + noise_b * octave + noise_c)
        - (octave * octave + octave + 1.0)) * materials.fog_variation.x * clamp(frame.fog.z - p.y, 0.0, 1.0);
    let terrain_color = mix(frame.night_fog.rgb, frame.day_fog.rgb, frame.direction_day.w) + variation;
    let eye_depth = dot(world - frame.eye_time.xyz, frame.direction_day.xyz);
    let haze = clamp(pow(max(0.0, eye_depth - 75.0) / frame.fog.x, frame.fog.y), 0.0, 1.0);
    let fog = mix(terrain_color, sky_color(dir), haze);
    return vec4(fog, mix(ground, 1.0, haze));
}

fn model_position(v: Vertex) -> vec3<f32> {
    var p = v.position;
    if v.flags.x >= 0.0 && v.flags.z > 0.0 {
        let vdisp = textureSampleLevel(displacement, repeat_sampler, v.uv, i32(v.flags.x), 0.0);
        p += (vdisp.xyz * 2.0 - 1.0) * vdisp.w;
    }
    let world = v.origin.xyz + mat3x3(v.basis_x.xyz, v.basis_y.xyz, v.basis_z.xyz) * p;
    let id = i32(v.flags.y) & 255;
    if (id & 224) != 0 && v.flags.w == 0.0 {
        let phase = (world.x - v.block.x + world.z - v.block.y) * 0.0025 + 1.5707963 * f32((id >> 5) - 1);
        let t = 0.1 * frame.eye_time.w + phase;
        return world + vec3(2.5 * (sin(t * 1.25 + 1.0) + sin(t * 0.55)),
            5.0 * sin(t * 0.5), 2.5 * (sin(t * 0.35 + 2.0) + sin(t * 0.95)));
    }
    return world;
}

@vertex
fn city_vs(v: Vertex) -> Fragment {
    let x = v.basis_x.xyz;
    let y = v.basis_y.xyz;
    let z = v.basis_z.xyz;
    let nx = cross(y, z);
    let sign = select(-1.0, 1.0, dot(x, nx) >= 0.0);
    let adjoint = mat3x3(nx * sign, cross(z, x) * sign, cross(x, y) * sign);
    var o: Fragment;
    o.world = model_position(v);
    o.clip = frame.view_proj * vec4(o.world, 1.0);
    o.normal = adjoint * v.normal;
    o.uv = v.uv;
    o.edge = v.edge;
    o.color = v.color;
    o.flags = v.flags;
    o.normal_x = adjoint[0];
    o.normal_y = adjoint[1];
    o.normal_z = adjoint[2];
    o.part_scale = length(vec3(length(adjoint[0]), length(adjoint[1]), length(adjoint[2])))
        / max(abs(dot(x, nx)), 0.00001);
    return o;
}

@vertex
fn shadow_vs(v: Vertex) -> @builtin(position) vec4<f32> {
    return shadow_proj * vec4(model_position(v), 1.0);
}

fn sun_visibility(world: vec3<f32>) -> f32 {
    let c = shadow_proj * vec4(world, 1.0);
    let uv = c.xy * vec2(0.5, -0.5) + 0.5;
    let edge = min(min(uv.x, uv.y), min(1.0 - uv.x, 1.0 - uv.y));
    let depth = c.z + materials.sun_shadow.x;
    let shadow = textureSampleCompare(sun_map, sun_sampler, uv, depth);
    return mix(1.0, shadow, pow(smoothstep(0.0, materials.sun_shadow.z * 0.5, edge), materials.sun_shadow.w) * step(c.z, 1.0) * step(0.0, c.z));
}

fn grunge(v: Fragment, id: u32) -> vec4<f32> {
    let options = materials.options[id];
    if options.w < 0.5 {
        return vec4(vec3(0.217637), 1.0);
    }
    let uv_color = materials.color_uv[id];
    let uv_spec = materials.spec_uv[id];
    let inv_scale = select(1.0, 1.0 / max(v.part_scale, 0.0001), options.x > 0.5);
    let c = textureSample(tile_atlas, repeat_sampler,
        (v.uv * uv_color.xy + uv_color.zw) * inv_scale, i32(options.y)).rgb;
    let spec = textureSample(tile_atlas, repeat_sampler,
        (v.uv * uv_spec.xy + uv_spec.zw) * inv_scale, i32(options.z)).a;
    let tint = materials.tint[id];
    let p = materials.spec[id];
    let noise_uv = v.uv * materials.speckle_scale_bias.xy / max(v.part_scale, 0.0001);
    let noise = textureSample(speckle_tex, repeat_sampler, noise_uv).r;
    let speckle = 1.0 - pow(1.0 - noise, 2.2);
    return vec4(pow(c, vec3(tint.w)) * tint.rgb,
        pow(spec, p.y) * p.x * mix(1.0, speckle, materials.detail[id].x));
}

fn ground_glow(params: vec4<f32>, y: f32, normal_y: f32, shine: f32) -> f32 {
    let atten = (1.0 + shine) * clamp((params.x - y) / params.x, 0.0, 1.0);
    let surround = params.z * pow(atten, params.w);
    return atten * clamp(2.0 * surround - normal_y, 0.0, 1.0) * params.y;
}

fn ambient_light(surface: vec4<f32>, n: vec3<f32>, direction: vec3<f32>, height: f32,
    group: u32, day: f32, grunge_amount: f32) -> vec3<f32> {
    let controls = materials.fresnel_reflection[group];
    let mix_amounts = materials.ambient_mix[group];
    let fresnel_base = 1.0 - clamp(dot(n, -direction), 0.0, 1.0);
    let outside = pow(fresnel_base, controls.y);
    let ambient_color = mix(
        mix(materials.ambient_inside_night[group].rgb, materials.ambient_inside_day[group].rgb, day),
        mix(materials.ambient_outside_night[group].rgb, materials.ambient_outside_day[group].rgb, day), outside);
    let reflect_color = mix(
        mix(materials.reflect_inside_night[group].rgb, materials.reflect_inside_day[group].rgb, day),
        mix(materials.reflect_outside_night[group].rgb, materials.reflect_outside_day[group].rgb, day), outside);
    let cube_normal = n;
    let diffuse = mix(textureSampleLevel(ambient_night, clamp_sampler, cube_normal, 0.0).rgb,
        textureSampleLevel(ambient_day, clamp_sampler, cube_normal, 0.0).rgb, day);
    let ambient = diffuse * ambient_color * mix(vec3(1.0), surface.rgb, mix_amounts.x);

    let refl = reflect(direction, n);
    let spec_power = surface.w;
    let under_spec = pow(clamp(-refl.y, 0.0, 1.0), 4.0) * controls.z;
    let bounce = mix(frame.night_fog.rgb * ground_glow(materials.under_night, height, n.y, 2.0 * under_spec),
        frame.day_fog.rgb * ground_glow(materials.under_day, height, n.y, 0.2 * under_spec), day);
    let surface_weight = mix(0.7, 1.3, pow(clamp(spec_power, 0.0, 1.0), 0.35))
        * mix(0.8, 1.3, clamp(dot(surface.rgb, vec3(0.3, 0.59, 0.11)), 0.0, 1.0));

    let speckle = materials.reflect_speckle[group];
    let rough = vec3(sin(spec_power), cos(spec_power * 3.0),
        sin(spec_power * 1.5) + cos(spec_power / 2.0));
    let r = normalize(refl + rough * speckle.z * spec_power);
    let reflection = mix(textureSampleLevel(reflect_night, clamp_sampler, r, 0.0).rgb,
        textureSampleLevel(reflect_day, clamp_sampler, r, 0.0).rgb, day);
    let shiny = mix(textureSampleLevel(sky_night, clamp_sampler, r, 0.0).rgb,
        textureSampleLevel(sky_day, clamp_sampler, r, 0.0).rgb, day);
    let reflected = mix(reflection * controls.z, shiny * controls.w, pow(fresnel_base, controls.x));
    let response = clamp(mix(speckle.x, speckle.y, spec_power), 0.0, 1.0);
    let specular = reflected * reflect_color * response * mix(vec3(1.0), surface.rgb, mix_amounts.y);
    let contrast = materials.contrast[group];
    return clamp(contrast.x * pow(max(vec3(0.0), (bounce * surface_weight
        + grunge_amount * (ambient + specular)) * contrast.z), vec3(contrast.y)), vec3(0.0), vec3(1.0));
}

fn directional_light(surface: vec4<f32>, n: vec3<f32>, normal_len: f32, direction: vec3<f32>,
    group: u32, day: f32, grunge_amount: f32, shadow: f32) -> vec3<f32> {
    let light = normalize(vec3(1.0, -1.0, 1.0));
    let ambient_color = mix(materials.sun_ambient_night.rgb, materials.sun_ambient_day.rgb, day);
    let ambient = ambient_color * surface.rgb;
    let diffuse_color = mix(materials.sun_diffuse_night.rgb, materials.sun_diffuse_day.rgb, day);
    let diffuse = diffuse_color * surface.rgb * max(0.0, dot(-light, n));
    let spec = materials.sun_spec[group];
    let controls = materials.sun_controls[group];
    let response = clamp(mix(controls.y, controls.z, surface.w), 0.0, 1.0);
    let highlight = pow(max(0.0, dot(reflect(light, n), -direction)), spec.w / (controls.x + 0.2));
    let specular = min(materials.sun_spec_max[group].rgb, spec.rgb * highlight
        * pow(normal_len, materials.sun_shadow.y) * response * mix(vec3(1.0), surface.rgb, controls.w));
    let rim = ambient_color * (1.0 - pow(clamp(dot(n, -direction), 0.0, 1.0), 0.2));
    let lit = grunge_amount * (ambient + (diffuse + rim + specular * 1.5) * shadow);
    let night = materials.sun_grade_night;
    let daylight = materials.sun_grade_day;
    return mix(pow(max(lit, vec3(0.0)), vec3(night.w)) * night.rgb,
        pow(max(lit, vec3(0.0)), vec3(daylight.w)) * daylight.rgb, day);
}

struct GBuffer {
    @location(0) color: vec4<f32>,
    @location(1) normal: vec4<f32>,
    @location(2) surface: vec4<f32>,
};

@fragment
fn city_fs(v: Fragment) -> GBuffer {
    let id = u32((i32(v.flags.y) - 1) & 31);
    let view = v.world - frame.eye_time.xyz;
    let distance = length(view);
    let dir = view / max(distance, 0.001);
    let day = frame.direction_day.w;
    var n = normalize(v.normal);
    var norm_length = 1.0;
    if v.flags.x >= 0.0 {
        let eye_depth = max(1.0, dot(view, frame.direction_day.xyz));
        let bias = materials.speckle_scale_bias.z / eye_depth;
        let sample_n = textureSampleBias(normal_maps, repeat_sampler, v.uv, i32(v.flags.x), bias).rgb * 2.0 - 1.0;
        let normal_transform = mat3x3(v.normal_x, v.normal_y, v.normal_z);
        n = normalize(normal_transform * sample_n);
        norm_length = length(sample_n);
    }
    var surface = vec4(v.color.rgb, 0.0);
    if v.flags.w == 1.0 {
        surface = vec4(0.0);
    } else if v.flags.w == 2.0 {
        surface = textureSample(car_map, repeat_sampler, v.uv);
    } else if v.flags.x >= 0.0 {
        surface = grunge(v, id);
    }
    let albedo = surface.rgb;
    let group = id % 4u;
    let up = 0.48 + 0.52 * clamp(n.y, 0.0, 1.0);
    let shade = max(dot(n, normalize(vec3(-1.0, 1.0, -1.0))), 0.0);
    let shadow = sun_visibility(v.world);
    let grunge_amount = max(materials.grunge_height.y, clamp(v.world.y / materials.grunge_height.x, 0.0, 1.0));
    var lit = ambient_light(surface, n, dir, v.world.y, group, day, grunge_amount)
        + directional_light(surface, n, norm_length, dir, group, day, grunge_amount, shadow);
    let beam = smoothstep(0.9, 0.994, dot(dir, frame.direction_day.xyz));
    lit += frame.settings.w * beam * albedo * max(0.0, dot(n, -dir)) * 2.5 * exp(-distance / 65.0);
    let white = frame.settings.y == 2.0 || (frame.settings.y == 1.0 && v.clip.x > frame.settings.x * 0.5);
    if white {
        lit = vec3(0.28 + up * 0.15 + shade * shadow * 0.34);
    }
    var rgb = lit;
    let width = max(fwidth(v.edge), vec3(0.001));
    let bary = smoothstep(vec3(0.0), width * 1.05, v.edge);
    if frame.settings.z > 0.0 && v.flags.w == 0.0 {
        rgb = mix(rgb, vec3(0.12, 0.73, 0.90), (1.0 - min(bary.x, min(bary.y, bary.z))) * 0.76);
    }
    let valid = (v.flags.w != 1.0 && !white);
    return GBuffer(vec4(rgb, 1.0), vec4(n, f32(valid)), surface);
}

struct Screen {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};
@vertex
fn sky_vs(@builtin(vertex_index) vertex: u32) -> Screen {
    let p = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u)) * 2.0 - 1.0;
    return Screen(vec4(p, 1.0, 1.0), p);
}
@fragment
fn atmosphere_fs(v: Screen) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let pixel = vec2<i32>(v.pos.xy);
    let depth = textureLoad(scene_depth, pixel, 0);
    let overlay = textureLoad(light_overlays, pixel, 0).rgb;
    let world = world_at(v.pos.xy, depth, size);
    let dir = normalize(world - frame.eye_time.xyz);
    if depth == 1.0 { return vec4(sky_color(dir) + overlay, 1.0); }
    let fog = atmosphere(world, dir);
    var ao = 0.0;
    if frame.settings.y == 0.0 || (frame.settings.y == 1.0 && v.pos.x <= frame.settings.x * 0.5) {
        ao = ambient_occlusion(v.pos.xy, depth, size, world);
    }
    return vec4(fog.rgb * fog.a + overlay, mix(fog.a, 1.0, ao));
}

@fragment
fn smoke_fs(v: Fragment) -> @location(0) vec4<f32> {
    let distance = length(v.world - frame.eye_time.xyz);
    let day = frame.direction_day.w;
    let uv = v.uv + vec2(0.00897, -0.07063) * (frame.eye_time.w + v.world.x * 0.32);
    let density = textureSample(cloud_map, repeat_sampler, (uv * vec2(1.0, 4.0)).yx);
    let facing = max(0.0, dot(normalize(v.normal), normalize(frame.eye_time.xyz - v.world)));
    let falloff = pow(max(0.0, 1.0 - v.uv.y), 2.0);
    let haze = 1.0 - clamp(pow(distance / frame.fog.x, frame.fog.y), 0.0, 1.0);
    let color = mix(vec3(0.47, 0.56, 0.65), vec3(0.83, 0.79, 0.72), day);
    let alpha = density.a * min(0.68, pow(facing, 3.0) * 2.0 * falloff) * haze
        * clamp((distance - 1.0) * 0.025, 0.0, 1.0);
    if frame.settings.y == 2.0 || (frame.settings.y == 1.0 && v.clip.x > frame.settings.x * 0.5) {
        discard;
    }
    return vec4(color, alpha);
}
