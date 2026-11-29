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
    diffuse: array<vec4<f32>, 4>,
    diffuse_night: array<vec4<f32>, 4>,
    specular: array<vec4<f32>, 4>,
    specular_night: array<vec4<f32>, 4>,
    under_day: vec4<f32>,
    under_night: vec4<f32>,
    vignette: vec4<f32>,
};
@group(0) @binding(11) var<uniform> materials: Materials;
@group(0) @binding(12) var ambient_night: texture_cube<f32>;
@group(0) @binding(13) var ambient_day: texture_cube<f32>;
@group(0) @binding(14) var reflect_night: texture_cube<f32>;
@group(0) @binding(15) var reflect_day: texture_cube<f32>;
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
    let direction = cube_direction(dir);
    let night = pow(textureSampleLevel(sky_night, clamp_sampler, direction, 0.0).rgb,
        vec3(frame.night_tint.w)) * frame.night_tint.rgb;
    let day = pow(textureSampleLevel(sky_day, clamp_sampler, direction, 0.0).rgb,
        vec3(frame.day_tint.w)) * frame.day_tint.rgb;
    let sun = max(0.0, dot(dir, normalize(vec3(-1.0, 1.0, -1.0))));
    return mix(night, day, frame.direction_day.w)
        + (pow(sun, 6000.0) + 0.5 * pow(sun, 50.0)) * clamp(5.0 * frame.direction_day.w - 4.0, 0.0, 1.0);
}

fn cube_direction(d: vec3<f32>) -> vec3<f32> {
    return vec3(d.x, d.y, -d.z);
}

fn vignette(pixel: vec2<f32>) -> f32 {
    let size = vec2(frame.settings.x, frame.gamma.y);
    let radius = materials.vignette.z;
    let center = (pixel / size - vec2(0.5)) * vec2(size.x / size.y, 1.0);
    let edge = 1.0 - smoothstep(radius * materials.vignette.y, radius, length(center));
    return mix(1.0, edge, materials.vignette.x);
}

fn color_output(linear: vec3<f32>) -> vec3<f32> {
    let exposed = max(linear, vec3(0.0));
    return mix(exposed, pow(exposed, vec3(1.0 / 2.2)), frame.gamma.x);
}

fn fogged(lit: vec3<f32>, world: vec3<f32>, dir: vec3<f32>, distance: f32) -> vec3<f32> {
    let haze = clamp(pow(max(0.0, distance - 75.0) / frame.fog.x, frame.fog.y), 0.0, 1.0);
    let night_ground = frame.night_fog.rgb;
    let day_ground = frame.day_fog.rgb;
    let terrain_color = mix(night_ground, day_ground, frame.direction_day.w);
    let mid = (world + frame.eye_time.xyz) * 0.5;
    let drift = sin(mid.x * 0.013 + mid.z * 0.006 + frame.eye_time.w * 0.12)
        * cos(mid.z * 0.009 - frame.eye_time.w * 0.08);
    let ground = pow(smoothstep(0.0, 1.0, (frame.fog.z - abs(world.y) + drift * 6.0) / frame.fog.z), frame.fog.w);
    let layer = clamp(((48.0 - world.y) / 48.0) * distance * 0.0015, 0.0, 0.62);
    return mix(mix(lit, terrain_color, max(ground, layer)), sky_color(dir), haze);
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
        let phase = (world.x + world.z) * 0.0025 + 1.5707963 * f32((id >> 5) - 1);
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
    o.part_scale = length(vec3(length(x), length(y), length(z)));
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
    let depth = c.z - 0.00065;
    let shadow = textureSampleCompare(sun_map, sun_sampler, uv, depth);
    return mix(1.0, shadow, smoothstep(0.0, 0.055, edge) * step(c.z, 1.0) * step(0.0, c.z));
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
    return vec4(pow(c, vec3(tint.w)) * tint.rgb, pow(spec, p.y) * p.x);
}

fn ground_glow(params: vec4<f32>, y: f32, normal_y: f32, shine: f32) -> f32 {
    let atten = (1.0 + shine) * clamp((params.x - y) / params.x, 0.0, 1.0);
    let surround = params.z * pow(atten, params.w);
    return atten * clamp(2.0 * surround - normal_y, 0.0, 1.0) * params.y;
}

@fragment
fn city_fs(v: Fragment) -> @location(0) vec4<f32> {
    let id = u32((i32(v.flags.y) - 1) & 31);
    let view = v.world - frame.eye_time.xyz;
    let distance = length(view);
    let dir = view / max(distance, 0.001);
    let day = frame.direction_day.w;
    var n = normalize(v.normal);
    if v.flags.x >= 0.0 && v.flags.z > 0.0 {
        let sample_n = textureSample(normal_maps, repeat_sampler, v.uv, i32(v.flags.x)).rgb * 2.0 - 1.0;
        let normal_transform = mat3x3(v.normal_x, v.normal_y, v.normal_z);
        n = normalize(normal_transform * sample_n);
    }
    var surface = vec4(v.color.rgb, 1.0);
    var emissive = vec3(0.0);
    if v.flags.w == 1.0 {
        surface = vec4(textureSample(tile_atlas, repeat_sampler, v.world.xz / 76.0, 0).rgb * 0.1, 0.4);
    } else if v.flags.w == 2.0 {
        surface = textureSample(car_map, repeat_sampler, v.uv);
        emissive = surface.rgb * (0.04 + 0.22 * (1.0 - day));
    } else if v.flags.x >= 0.0 {
        surface = grunge(v, id);
    }
    let albedo = surface.rgb;
    let sun = normalize(vec3(-1.0, 1.0, -1.0));
    let up = 0.48 + 0.52 * clamp(n.y, 0.0, 1.0);
    let shade = max(dot(n, sun), 0.0);
    let group = id % 4u;
    let cuben = cube_direction(n);
    let diffuse = mix(textureSample(ambient_night, clamp_sampler, cuben).rgb,
        textureSample(ambient_day, clamp_sampler, cuben).rgb, day);
    let diffuse_scale = mix(materials.diffuse_night[group].rgb * 0.28,
        materials.diffuse[group].rgb * 0.065, day);
    let r = reflect(dir, n);
    let reflected = cube_direction(r);
    let reflection = mix(textureSample(reflect_night, clamp_sampler, reflected).rgb,
        textureSample(reflect_day, clamp_sampler, reflected).rgb, day);
    let fresnel = pow(1.0 - max(0.0, dot(n, -dir)), 0.185874);
    let reflect_scale = mix(materials.specular_night[group].rgb, materials.specular[group].rgb, day);
    let scatter = pow(clamp(-r.y, 0.0, 1.0), 4.0) * 0.565;
    let bounce = mix(frame.night_fog.rgb * ground_glow(materials.under_night, v.world.y, n.y, scatter * 2.0),
        frame.day_fog.rgb * ground_glow(materials.under_day, v.world.y, n.y, scatter * 0.2), day);
    let specular = pow(max(0.0, dot(n, normalize(sun - dir))), 20.0);
    let shadow = sun_visibility(v.world);
    let base = albedo * (diffuse * diffuse_scale + vec3(0.07, 0.11, 0.21) * up + shade * shadow * day * 0.65);
    var lit = base + bounce * 0.28 + reflection * reflect_scale * mix(0.025 + 0.052 * fresnel, 0.08 + 0.10 * fresnel, day)
        * (0.35 + clamp(surface.w, 0.0, 1.0)) + specular * shadow * day * 0.14 + emissive;
    let night_balance = vec3(0.40, 0.61, 1.18);
    lit = mix(lit * night_balance, lit, day);
    // Dusk illumination has dense blue shadows and a broad, cool underglow.
    lit += bounce * (1.0 - day) * vec3(0.035, 0.095, 0.12);
    let beam = smoothstep(0.9, 0.994, dot(dir, frame.direction_day.xyz));
    lit += frame.settings.w * beam * albedo * max(0.0, dot(n, -dir)) * 2.5 * exp(-distance / 65.0);
    let white = frame.settings.y == 2.0 || (frame.settings.y == 1.0 && v.clip.x > frame.settings.x * 0.5);
    if white {
        lit = vec3(0.28 + up * 0.15 + shade * shadow * 0.34);
    }
    var rgb = color_output(fogged(lit, v.world, dir, distance));
    let width = max(fwidth(v.edge), vec3(0.001));
    let bary = smoothstep(vec3(0.0), width * 1.05, v.edge);
    if frame.settings.z > 0.0 && v.flags.w == 0.0 {
        rgb = mix(rgb, vec3(0.12, 0.73, 0.90), (1.0 - min(bary.x, min(bary.y, bary.z))) * 0.76);
    }
    return vec4(rgb * vignette(v.clip.xy), 1.0);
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
fn sky_fs(v: Screen) -> @location(0) vec4<f32> {
    let far = frame.inverse_view_proj * vec4(v.ndc, 1.0, 1.0);
    let dir = normalize(far.xyz / far.w - frame.eye_time.xyz);
    return vec4(color_output(sky_color(dir)) * vignette(v.pos.xy), 1.0);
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
    return vec4(color * vignette(v.clip.xy), alpha);
}
