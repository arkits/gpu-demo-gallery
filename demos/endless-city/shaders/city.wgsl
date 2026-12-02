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
    reflect_ao_size: vec4<f32>,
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
    sun_filter: vec4<f32>,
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
@group(1) @binding(4) var world_normals: texture_2d<f32>;
@group(1) @binding(5) var surfaces: texture_2d<f32>;
@group(1) @binding(6) var occlusion_map: texture_2d<f32>;
@group(1) @binding(10) var point_sprites: texture_2d<f32>;

fn world_at(pixel: vec2<f32>, depth_value: f32, size: vec2<f32>) -> vec3<f32> {
    let ndc = pixel / size * vec2(2.0, -2.0) + vec2(-1.0, 1.0);
    let p = frame.inverse_view_proj * vec4(ndc, depth_value, 1.0);
    return p.xyz / p.w;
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

fn world_position(v: Vertex) -> vec3<f32> {
    let world = v.origin.xyz + mat3x3(v.basis_x.xyz, v.basis_y.xyz, v.basis_z.xyz) * v.position;
    let id = i32(v.flags.y) & 255;
    if (id & 224) != 0 && v.flags.w == 0.0 {
        let phase = (world.x - v.block.x + world.z - v.block.y) * 0.0025 + 1.5707963 * f32((id >> 5) - 1);
        let t = 0.1 * frame.eye_time.w + phase;
        return world + vec3(2.5 * (sin(t * 1.25 + 1.0) + sin(t * 0.55)),
            5.0 * sin(t * 0.5), 2.5 * (sin(t * 0.35 + 2.0) + sin(t * 0.95)));
    }
    return world;
}

fn fragment_vertex(v: Vertex, world: vec3<f32>) -> Fragment {
    let x = v.basis_x.xyz;
    let y = v.basis_y.xyz;
    let z = v.basis_z.xyz;
    let nx = cross(y, z);
    let sign = select(-1.0, 1.0, dot(x, nx) >= 0.0);
    let adjoint = mat3x3(nx * sign, cross(z, x) * sign, cross(x, y) * sign);
    var o: Fragment;
    o.world = world;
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
fn city_vs(v: Vertex) -> Fragment {
    return fragment_vertex(v, world_position(v));
}

@vertex
fn shadow_vs(v: Vertex) -> @builtin(position) vec4<f32> {
    return shadow_proj * vec4(world_position(v), 1.0);
}

struct ControlPoint {
    position_u: vec4<f32>,
    normal_v: vec4<f32>,
};
struct Placement {
    model: mat4x4<f32>,
    color: vec4<f32>,
    flags: vec4<f32>,
    block: vec4<f32>,
};
@group(1) @binding(7) var<storage, read> control_points: array<ControlPoint>;
@group(1) @binding(8) var<storage, read> tess_instances: array<Placement>;
@group(1) @binding(9) var<storage, read> tess_jobs: array<vec4<u32>>;
// The tessellator's points and triangle corners, for the wireframe only.
@group(1) @binding(10) var<storage, read> tess_points: array<vec2<u32>>;
@group(1) @binding(11) var<storage, read> tess_corners: array<u32>;

struct DomainVertex {
    attributes: Vertex,
    world: vec3<f32>,
};
fn domain_vertex(record: vec2<u32>, index: u32) -> DomainVertex {
    let job = tess_jobs[record.x & 65535u];
    let instance = tess_instances[job.z];
    let first = job.x + (record.x >> 16u) * 3u;
    let a = control_points[first];
    let b = control_points[first + 1u];
    let c = control_points[first + 2u];
    let coord = vec2(record.y & 65535u, record.y >> 16u);
    var uv = vec2<f32>(coord) / 65536.0;
    if coord.x == 65535u && coord.y == 0u { uv.x = 1.0; }
    if coord.y == 65535u && coord.x == 0u { uv.y = 1.0; }
    let w = 1.0 - uv.x - uv.y;

    var v: Vertex;
    v.basis_x = instance.model[0];
    v.basis_y = instance.model[1];
    v.basis_z = instance.model[2];
    v.origin = instance.model[3];
    v.block = instance.block.xy;
    v.color = instance.color;
    v.flags = instance.flags;
    v.uv = vec2(a.position_u.w, a.normal_v.w) * uv.x +
        vec2(b.position_u.w, b.normal_v.w) * uv.y + vec2(c.position_u.w, c.normal_v.w) * w;
    v.normal = a.normal_v.xyz * uv.x + b.normal_v.xyz * uv.y + c.normal_v.xyz * w;
    v.edge = vec3(f32(index % 3u == 0u), f32(index % 3u == 1u), f32(index % 3u == 2u));

    v.position = a.position_u.xyz;
    let p0 = world_position(v);
    v.position = b.position_u.xyz;
    let p1 = world_position(v);
    v.position = c.position_u.xyz;
    let p2 = world_position(v);
    let sample = textureSampleLevel(displacement, repeat_sampler, v.uv, i32(v.flags.x), 0.0);
    let offset = (instance.model * vec4((sample.xyz * 2.0 - 1.0) * sample.w, 0.0)).xyz;
    return DomainVertex(v, p0 * uv.x + p1 * uv.y + p2 * w + offset);
}

@vertex
fn city_tess_vs(@location(0) record: vec2<u32>, @builtin(vertex_index) index: u32) -> Fragment {
    let vertex = domain_vertex(record, index);
    return fragment_vertex(vertex.attributes, vertex.world);
}

// A tessellated part far enough away for every patch to stay one triangle: the
// corners are where the domain shader would put them.
fn flat_position(v: Vertex) -> vec3<f32> {
    let sample = textureSampleLevel(displacement, repeat_sampler, v.uv, i32(v.flags.x), 0.0);
    let offset = mat3x3(v.basis_x.xyz, v.basis_y.xyz, v.basis_z.xyz) * ((sample.xyz * 2.0 - 1.0) * sample.w);
    return world_position(v) + offset;
}

@vertex
fn city_flat_vs(v: Vertex) -> Fragment {
    return fragment_vertex(v, flat_position(v));
}

@vertex
fn shadow_flat_vs(v: Vertex) -> @builtin(position) vec4<f32> {
    return shadow_proj * vec4(flat_position(v), 1.0);
}

// The wireframe needs to know which corner of its triangle a vertex is, which a
// point shared between triangles cannot say: here every corner is its own vertex.
@vertex
fn city_tess_wire_vs(@builtin(vertex_index) index: u32) -> Fragment {
    let vertex = domain_vertex(tess_points[tess_corners[index]], index);
    return fragment_vertex(vertex.attributes, vertex.world);
}

@vertex
fn shadow_tess_vs(@location(0) record: vec2<u32>, @builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    return shadow_proj * vec4(domain_vertex(record, index).world, 1.0);
}

// PoissonShadow16 from shaders.xsh, applied as in dirLight.psh.
const POISSON_16 = array<vec2<f32>, 16>(
    vec2(-0.94201624, -0.39906216), vec2(0.94558609, -0.76890725),
    vec2(-0.094184101, -0.92938870), vec2(0.34495938, 0.29387760),
    vec2(-0.91588581, 0.45771432), vec2(-0.81544232, -0.87912464),
    vec2(-0.38277543, 0.27676845), vec2(0.97484398, 0.75648379),
    vec2(0.44323325, -0.97511554), vec2(0.53742981, -0.47373420),
    vec2(-0.26496911, -0.41893023), vec2(0.79197514, 0.19090188),
    vec2(-0.24188840, 0.99706507), vec2(-0.81409955, 0.91437590),
    vec2(0.19984126, 0.78641367), vec2(0.14383161, -0.14100790),
);

fn sun_visibility(world: vec3<f32>) -> f32 {
    let c = shadow_proj * vec4(world, 1.0);
    let a = abs(c.xyz);
    if a.x > 1.0 || a.y > 1.0 || a.z > 1.0 {
        return 1.0;
    }
    let edge = min(min(1.0 - a.x, 1.0 - a.y), (1.0 - a.z) * 2.0);
    let uv = c.xy * vec2(0.5, -0.5) + 0.5;
    let depth = c.z + materials.sun_shadow.x;
    var sum = 0.0;
    for (var i = 0u; i < 16u; i++) {
        sum += textureSampleCompareLevel(sun_map, sun_sampler, uv + POISSON_16[i] * materials.sun_filter.x, depth);
    }
    let shadow = sum / 16.0 + saturate(1e10 * saturate(depth - 1.0));
    return mix(1.0, shadow, pow(smoothstep(0.0, materials.sun_shadow.z, edge), materials.sun_shadow.w));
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
    group: u32, day: f32, grunge_amount: f32, ao: f32) -> vec3<f32> {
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
    let ao_ambient = 1.0 - ao * mix_amounts.z;
    let ao_reflection = 1.0 - ao * materials.reflect_ao_size[group] * mix_amounts.w;
    let ambient = diffuse * ambient_color * mix(vec3(1.0), surface.rgb, mix_amounts.x) * ao_ambient;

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
    let specular = reflected * reflect_color * response * mix(vec3(1.0), surface.rgb, mix_amounts.y) * ao_reflection;
    let contrast = materials.contrast[group];
    return clamp(contrast.x * pow(max(vec3(0.0), (bounce * surface_weight * ao_ambient
        + grunge_amount * (ambient + specular)) * contrast.z), vec3(contrast.y)), vec3(0.0), vec3(1.0));
}

fn directional_light(surface: vec4<f32>, n: vec3<f32>, normal_len: f32, direction: vec3<f32>,
    group: u32, day: f32, grunge_amount: f32, shadow: f32, ao: f32) -> vec3<f32> {
    let light = normalize(vec3(1.0, -1.0, 1.0));
    let ambient_color = mix(materials.sun_ambient_night.rgb, materials.sun_ambient_day.rgb, day);
    let ambient = ambient_color * surface.rgb * (1.0 - ao);
    let diffuse_color = mix(materials.sun_diffuse_night.rgb, materials.sun_diffuse_day.rgb, day);
    let spec = materials.sun_spec[group];
    let controls = materials.sun_controls[group];
    let diffuse = diffuse_color * surface.rgb * max(0.0, dot(-light, n)) * (1.0 - ao * controls.x);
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
    @location(0) normal: vec4<f32>,
    @location(1) surface: vec4<f32>,
};

@fragment
fn city_fs(v: Fragment) -> GBuffer {
    let id = u32((i32(v.flags.y) - 1) & 31);
    let view = v.world - frame.eye_time.xyz;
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
    var coverage = 0.0;
    if frame.settings.z > 0.0 && v.flags.w == 0.0 {
        let width = max(fwidth(v.edge), vec3(0.001));
        let bary = smoothstep(vec3(0.0), width * 1.05, v.edge);
        coverage = 1.0 - min(bary.x, min(bary.y, bary.z));
    }
    let tag = select(f32(id + 1u), 33.0, v.flags.w == 1.0);
    return GBuffer(vec4(n * max(norm_length, 0.001), tag + coverage * 0.5), surface);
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
fn shade_fs(v: Screen) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let pixel = vec2<i32>(v.pos.xy);
    let depth = textureLoad(scene_depth, pixel, 0);
    if depth == 1.0 { return vec4(0.0); }
    let packed = textureLoad(world_normals, pixel, 0);
    let tag = u32(floor(packed.w));
    let wire = fract(packed.w) * 1.52;
    let surface = textureLoad(surfaces, pixel, 0);
    let normal_len = min(length(packed.xyz), 1.0);
    let n = normalize(packed.xyz);
    let world = world_at(v.pos.xy, depth, size);
    let view = world - frame.eye_time.xyz;
    let distance = max(length(view), 0.001);
    let dir = view / distance;
    let day = frame.direction_day.w;
    let white = frame.settings.y == 2.0 || (frame.settings.y == 1.0 && v.pos.x > size.x * 0.5);
    let ao = textureSampleLevel(occlusion_map, clamp_sampler, v.pos.xy / size - 0.5 / vec2<f32>(textureDimensions(occlusion_map)), 0.0).r;
    let shadow = sun_visibility(world);
    var lit = vec3(0.0);
    if white {
        let up = 0.48 + 0.52 * clamp(n.y, 0.0, 1.0);
        let shade = max(dot(n, normalize(vec3(-1.0, 1.0, -1.0))), 0.0);
        lit = vec3(0.28 + up * 0.15 + shade * shadow * 0.34) * (1.0 - ao * 0.472119);
    } else if tag > 0u && tag != 33u {
        let group = (tag - 1u) % 4u;
        let grunge_amount = max(materials.grunge_height.y, clamp(world.y / materials.grunge_height.x, 0.0, 1.0));
        lit = ambient_light(surface, n, dir, world.y, group, day, grunge_amount, ao)
            + directional_light(surface, n, normal_len, dir, group, day, grunge_amount, shadow, ao);
        let beam = smoothstep(0.9, 0.994, dot(dir, frame.direction_day.xyz));
        lit += frame.settings.w * beam * surface.rgb * max(0.0, dot(n, -dir)) * 2.5 * exp(-distance / 65.0);
    }
    return vec4(mix(lit, vec3(0.12, 0.73, 0.90), wire), 1.0);
}

@fragment
fn atmosphere_fs(v: Screen) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let pixel = vec2<i32>(v.pos.xy);
    let depth = textureLoad(scene_depth, pixel, 0);
    let overlay = textureLoad(light_overlays, pixel, 0).rgb
        + textureSampleLevel(point_sprites, clamp_sampler, v.pos.xy / size, 0.0).rgb;
    let world = world_at(v.pos.xy, depth, size);
    let dir = normalize(world - frame.eye_time.xyz);
    if depth == 1.0 { return vec4(sky_color(dir) + overlay, 1.0); }
    let fog = atmosphere(world, dir);
    return vec4(fog.rgb * fog.a + overlay, fog.a);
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
