// rock.vsh / rock.psh (with lighting.h, gen_fog.h, sliders.h) and the depth
// prepass rock_zfirst. UBER_QUALITY 0: parallax 12/6 steps at mip 1, fixed
// parallax basis, light cubes.

struct Sliders {
    bump_scale: f32,
    parallax_depth: f32,
    parallax_distance: f32,
    fog_density: f32,
    vine_thickness: f32,
    diffuse_light: f32,
    spec_light: f32,
    light_wrap: f32,
    color_saturation: f32,
    texture_scale: f32,
    rainbow_degrees: f32,
    rainbow_strength: f32,
    ambient_occlusion_exp: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
}

struct Lights {
    col: array<vec4<f32>, 3>,
    avg: vec4<f32>,
    dir: array<vec4<f32>, 3>,
}

struct RockDraw {
    view_proj: mat4x4<f32>,
    noise_xform1: mat4x4<f32>,
    eye: vec4<f32>,
    // .x animated time, .y real time.
    time: vec4<f32>,
    planar_scales: vec4<f32>,
    bump_scales: vec4<f32>,
    disp_scales: vec4<f32>,
    // .x anisotropy-sampler mip bias (args), .y zbias, .z wireframe.
    misc: vec4<f32>,
}

@group(0) @binding(0) var<uniform> rock: RockCB;
@group(0) @binding(1) var<uniform> sliders: Sliders;
@group(0) @binding(2) var<uniform> lights: Lights;
@group(0) @binding(3) var<uniform> rd: RockDraw;
@group(0) @binding(4) var noise_vol1: texture_3d<f32>;
@group(0) @binding(5) var noise_vol2: texture_3d<f32>;
@group(0) @binding(6) var noise_vol3: texture_3d<f32>;
// rockWetnessVelTexA (RGBA8, half the volume's size) as words: WebGPU allows
// only 16 sampled textures in a stage and the original used 17, so this one is
// filtered by hand (LinearRepeat).
@group(0) @binding(7) var<storage, read> wetness_vol: array<u32>;
@group(0) @binding(8) var grad_ambo_tex: texture_3d<f32>;
@group(0) @binding(9) var diffuse_cube: texture_cube<f32>;
@group(0) @binding(10) var spec_cube: texture_cube<f32>;
@group(0) @binding(11) var linear_repeat: sampler;
@group(0) @binding(12) var aniso: sampler;

@group(1) @binding(0) var lichen1: texture_2d<f32>;
@group(1) @binding(1) var lichen2: texture_2d<f32>;
@group(1) @binding(2) var lichen3: texture_2d<f32>;
@group(1) @binding(3) var lichen1_bump: texture_2d<f32>;
@group(1) @binding(4) var lichen2_bump: texture_2d<f32>;
@group(1) @binding(5) var lichen3_bump: texture_2d<f32>;
@group(1) @binding(6) var lichen1_disp: texture_2d<f32>;
@group(1) @binding(7) var lichen2_disp: texture_2d<f32>;
@group(1) @binding(8) var lichen3_disp: texture_2d<f32>;
@group(1) @binding(9) var color_detail: texture_2d<f32>;
@group(1) @binding(10) var bump_detail: texture_2d<f32>;

const GLOBAL_COLOR_SCALE: f32 = 0.5;
const MASTER_TEX_SCALE: f32 = 1.45;
const MASTER_TEX_SCALE_SOFT: f32 = 1.0;
const PARALLAX_MIP_LEVEL: f32 = 1.0;

struct VIn {
    @location(0) pos_ambo: vec4<f32>,
    @location(1) normal: vec4<f32>,
}

struct V2F {
    @builtin(position) pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) ws_fog: vec4<f32>,
    @location(2) noise_ambo: vec4<f32>,
    // Barycentric corner weights, for the wireframe.
    @location(3) bary: vec3<f32>,
}

fn gen_fog(p: vec3<f32>, eye: vec3<f32>) -> f32 {
    let v = p - eye;
    let dist = length(v);
    let e = v / dist;
    let r = 1.08;
    let t = dot(e, -vec3<f32>(eye.x, eye.y - p.y, eye.z));
    let g = eye + e * t;
    let gc = vec3<f32>(g.x, g.y - p.y, g.z);
    let d_sqr = dot(gc, gc);
    let x = sqrt(r * r - d_sqr);
    let entrance = g - x * e;
    let depth = min(length(entrance - p), dist);
    return saturate(depth * 0.25 * 1.19 * sliders.fog_density * 1.05 - 0.06);
}

fn apply_fog(color: vec3<f32>, fog: f32) -> vec3<f32> {
    let fog_col = lights.avg.xyz * 0.8;
    let ray = mix(fog_col, vec3<f32>(0.7, 0.7, 1.0) * 1.2 * lights.avg.w, vec3<f32>(min(fog * 0.8, 0.45)));
    return mix(color, ray, vec3<f32>(fog));
}

@vertex
fn vs_rock(a: VIn, @builtin(vertex_index) vid: u32) -> V2F {
    var o: V2F;
    let k = vid % 3u;
    o.bary = vec3<f32>(f32(k == 0u), f32(k == 1u), f32(k == 2u));
    let wc = vec4<f32>(a.pos_ambo.xyz, 1.0);
    var pc = rd.view_proj * wc;
    pc.z += pc.w * rd.misc.y;
    o.pos = pc;
    o.normal = a.normal.xyz;
    o.ws_fog = vec4<f32>(wc.xyz, gen_fog(wc.xyz, rd.eye.xyz));
    o.noise_ambo = vec4<f32>((rd.noise_xform1 * vec4<f32>(a.pos_ambo.xyz, 0.0)).xyz, a.pos_ambo.w);
    return o;
}

@vertex
fn vs_zfirst(a: VIn) -> @builtin(position) vec4<f32> {
    return rd.view_proj * vec4<f32>(a.pos_ambo.xyz, 1.0);
}

fn add_parallax(coord1: vec2<f32>, which: i32, e: vec3<f32>, strength: f32, its: i32, its2: i32) -> vec3<f32> {
    var h = 1.0;
    var uv = coord1;
    var ddh = 1.0 / f32(its);
    let dd_texels_max = -e.xy * strength;
    let dduv_max = 1.0 / 1024.0 * dd_texels_max;
    var dduv = dduv_max / f32(its);
    var prev_hits = 0.0;
    var hit_h = 0.0;
    for (var it = 0; it < its; it++) {
        h -= ddh;
        uv += dduv;
        let h_tex = disp(which, uv);
        let first = saturate((h_tex - h - prev_hits) * 4999999.0);
        hit_h += first * h;
        prev_hits += first;
    }
    h = hit_h + ddh - 0.0085;
    uv = coord1 + dduv_max * (1.0 - h);
    let x = 1.0 / f32(its2);
    ddh *= x;
    dduv *= x;
    prev_hits = 0.0;
    hit_h = 0.0;
    for (var it2 = 0; it2 < its2; it2++) {
        h -= ddh;
        uv += dduv;
        let h_tex = disp(which, uv);
        let first = saturate((h_tex - h - prev_hits) * 4999999.0);
        hit_h += first * h;
        prev_hits += first;
    }
    let h1 = hit_h - ddh;
    let h2 = hit_h;
    let v1 = disp(which, coord1 + dduv_max * (1.0 - h1));
    let v2 = disp(which, coord1 + dduv_max * (1.0 - h2));
    let t_interp = saturate((v1 - h1) / (h2 + v1 - h1 - v2) - 1.0);
    hit_h = h1 + t_interp * (h2 - h1);
    return vec3<f32>(coord1 + dduv_max * (1.0 - hit_h), hit_h);
}

fn disp(which: i32, uv: vec2<f32>) -> f32 {
    if which == 0 {
        return textureSampleLevel(lichen1_disp, linear_repeat, uv, PARALLAX_MIP_LEVEL).x;
    } else if which == 1 {
        return textureSampleLevel(lichen2_disp, linear_repeat, uv, PARALLAX_MIP_LEVEL).x;
    }
    return textureSampleLevel(lichen3_disp, linear_repeat, uv, PARALLAX_MIP_LEVEL).x;
}

fn wet_at(p: vec3<i32>, n: vec3<i32>) -> f32 {
    let q = ((p % n) + n) % n;
    let w = wetness_vol[(q.z * n.y + q.y) * n.x + q.x];
    return f32(w & 255u) / 255.0;
}

fn wetness(uvw: vec3<f32>) -> f32 {
    let n = vec3<i32>(i32(rock.voxel_dim.x) / 2, i32(rock.voxel_dim.z) / 2, i32(rock.voxel_dim.y) / 2);
    let t = uvw * vec3<f32>(n) - 0.5;
    let b = floor(t);
    let f = t - b;
    let i = vec3<i32>(b);
    let c00 = mix(wet_at(i, n), wet_at(i + vec3<i32>(1, 0, 0), n), f.x);
    let c10 = mix(wet_at(i + vec3<i32>(0, 1, 0), n), wet_at(i + vec3<i32>(1, 1, 0), n), f.x);
    let c01 = mix(wet_at(i + vec3<i32>(0, 0, 1), n), wet_at(i + vec3<i32>(1, 0, 1), n), f.x);
    let c11 = mix(wet_at(i + vec3<i32>(0, 1, 1), n), wet_at(i + vec3<i32>(1, 1, 1), n), f.x);
    return mix(mix(c00, c10, f.y), mix(c01, c11, f.y), f.z);
}

fn lichen_sample(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleBias(t, aniso, uv, rd.misc.x);
}

// 'w' draws the rock as lines over the black depth pass: Direct3D's wireframe
// fill, which WebGPU lacks, kept to the pixels along each triangle's edges.
fn on_edge(bary: vec3<f32>) -> bool {
    let w = fwidth(bary);
    let e = bary / max(w, vec3<f32>(1e-6));
    // Half a pixel each side: one pixel along shared edges.
    return min(e.x, min(e.y, e.z)) < 0.5;
}

@fragment
fn fs_rock(v: V2F) -> @location(0) vec4<f32> {
    let edge = on_edge(v.bary);
    if rd.misc.z > 0.0 && !edge {
        discard;
    }
    return shade_rock(v);
}

fn shade_rock(v: V2F) -> vec4<f32> {
    let ao_scale = 1.0;
    let uvw = ws_to_uvw(rock, v.ws_fog.xyz);
    let wet_sample = wetness(uvw);
    let n_orig = normalize(v.normal);
    let pre_noise = textureSample(noise_vol1, linear_repeat, v.noise_ambo.xyz * 0.167);

    var occlusion = saturate(pow(v.noise_ambo.w * 2.0, sliders.ambient_occlusion_exp * 1.6) * ao_scale);

    let wetness = saturate((wet_sample - 0.05) / 0.9);
    let wetness1 = saturate(wetness * 5.0 - 0.0);
    let wetness2 = saturate(wetness * 3.0 - 1.8);
    let wetness3 = saturate(wetness * 4.0 - 3.0);

    let tmp = rd.eye.xyz - v.ws_fog.xyz;
    let e = normalize(tmp);
    let ws_dist = length(tmp);

    var moss_str = (abs(n_orig.zyx) - 0.2) * 7.0;
    moss_str = max(moss_str, vec3<f32>(0.0));
    var mcs = pow(moss_str, vec3<f32>(3.0));
    mcs /= vec3<f32>(mcs.x + mcs.y + mcs.z);

    let ts = sliders.texture_scale;
    var coord1 = v.ws_fog.xy * 1.5 * rd.planar_scales.x * ts * MASTER_TEX_SCALE;
    var coord2 = v.ws_fog.xz * 1.5 * rd.planar_scales.y * ts * MASTER_TEX_SCALE;
    var coord3 = v.ws_fog.yz * 1.5 * rd.planar_scales.z * ts * MASTER_TEX_SCALE;

    let pd1 = 0.40 * sliders.parallax_distance / MASTER_TEX_SCALE_SOFT;
    let pd2 = 0.85 * sliders.parallax_distance / MASTER_TEX_SCALE_SOFT;
    let parallax_effect = saturate((pd2 - ws_dist) / (pd2 - pd1));
    if parallax_effect > 0.0 {
        let e2 = e * parallax_effect;
        let its = 12;
        let its2 = 6;
        let str_mults = saturate3((abs(n_orig.zyx) - 0.4) * 3.0);
        let pstr = rd.disp_scales.xyz * str_mults * sliders.parallax_depth * MASTER_TEX_SCALE_SOFT * 1.0;
        var ph = vec3<f32>(0.0);
        let inv_signs = 1.0 - 2.0 * saturate3(n_orig * 999.0);
        if pstr.x * mcs.x > 0.0 {
            let c0 = n_orig * inv_signs.z;
            let c1 = vec3<f32>(0.0, -c0.z, c0.y);
            let c2 = vec3<f32>(c1.y * c0.z - c0.y * c1.z, c1.z * c0.x, -c1.y * c0.x);
            let d = c0 * e2.z + c1 * e2.y - c2 * e2.x;
            let r = add_parallax(coord1, 0, d, pstr.x, its, its2);
            coord1 = r.xy;
            ph.x = r.z;
        }
        if pstr.y * mcs.y > 0.0 {
            let c0 = n_orig * inv_signs.y;
            let c1 = vec3<f32>(-c0.y, c0.x, 0.0);
            let c2 = vec3<f32>(c1.y * c0.z, -c0.z * c1.x, c0.y * c1.x - c1.y * c0.x);
            let d = c0 * e2.y + c1 * e2.x - c2 * e2.z;
            let r = add_parallax(coord2, 1, d.xzy, pstr.y, its, its2);
            coord2 = r.xy;
            ph.y = r.z;
        }
        if pstr.z * mcs.z > 0.0 {
            let c0 = n_orig * inv_signs.x;
            let c1 = vec3<f32>(c0.z, 0.0, -c0.x);
            let c2 = vec3<f32>(-c0.y * c1.z, c1.z * c0.x - c1.x * c0.z, c1.x * c0.y);
            let d = c0 * e2.x + c1 * e2.z - c2 * e2.y;
            let r = add_parallax(coord3, 2, d.yzx, pstr.z, its, its2);
            coord3 = r.xy;
            ph.z = r.z;
        }
        let blended = dot(mcs, ph);
        occlusion *= mix(1.0, 0.77 + 0.23 * saturate(blended), parallax_effect);
    }

    let col1 = lichen_sample(lichen1, coord1);
    let col2 = lichen_sample(lichen2, coord2);
    let col3 = lichen_sample(lichen3, coord3);
    var b1 = vec3<f32>(lichen_sample(lichen1_bump, coord1 * vec2<f32>(1.0, -1.0)).xy - 0.5, 0.0);
    let b2s = lichen_sample(lichen2_bump, coord2 * vec2<f32>(1.0, -1.0)).xy - 0.5;
    var b2 = vec3<f32>(b2s.x, 0.0, b2s.y);
    let b3s = lichen_sample(lichen3_bump, coord3 * vec2<f32>(1.0, -1.0)).xy - 0.5;
    var b3 = vec3<f32>(0.0, b3s.x, b3s.y);

    var moss_col_mult: f32;
    {
        var dcm: vec3<f32>;
        var duv = 8.0 * ts * MASTER_TEX_SCALE;
        let bump = 0.65;
        var s = lichen_sample(bump_detail, coord1 * duv);
        b1 = vec3<f32>(b1.xy + (s.xy - 0.5) * bump, b1.z);
        dcm.x = s.z;
        s = lichen_sample(bump_detail, coord2 * duv);
        b2 = vec3<f32>(b2.x + (s.x - 0.5) * bump, b2.y, b2.z + (s.y - 0.5) * bump);
        dcm.y = s.z;
        s = lichen_sample(bump_detail, coord3 * duv);
        b3 = vec3<f32>(b3.x, b3.y + (s.x - 0.5) * bump, b3.z + (s.y - 0.5) * bump);
        dcm.z = s.z;
        duv *= 8.37;
        dcm.x *= lichen_sample(color_detail, coord1 * duv).x;
        dcm.y *= lichen_sample(color_detail, coord2 * duv).x;
        dcm.z *= lichen_sample(color_detail, coord3 * duv).x;
        moss_col_mult = dot(dcm, mcs);
        moss_col_mult *= 256.0 / 233.0;
    }
    b1.x = -b1.x;
    b2.x = -b2.x;
    b3.y = -b3.y;

    var moss_color = col1 * mcs.x + col2 * mcs.y + col3 * mcs.z;
    moss_color *= moss_col_mult;
    var moss_bump = b1 * (mcs.x * rd.bump_scales.x) + b2 * (mcs.y * rd.bump_scales.y) + b3 * (mcs.z * rd.bump_scales.z);

    let spread = 0.10;
    moss_color = vec4<f32>(moss_color.xyz * ((1.0 - spread) + (spread * 2.0) * pre_noise.xyz), moss_color.w);

    var diffuse_col = moss_color.xyz;
    let wet_mult = vec3<f32>(0.39, 0.43, 0.42) * 1.28;
    diffuse_col *= 1.0 + (wet_mult - 1.0) * wetness1;

    var n: vec3<f32>;
    {
        moss_bump *= sliders.bump_scale * 1.15;
        n = normalize(n_orig + moss_bump);
        let magic = n * 0.8;
        let freqs = vec3<f32>(1.511, 0.811, 0.160);
        let amps = vec3<f32>(0.933, 0.633, 0.333);
        let speeds = vec3<f32>(0.717, 0.301, 0.130);
        let ty = rd.time.y;
        let ax = rd.noise_xform1[1].xyz;
        let c = v.noise_ambo.xyz;
        let w0 = textureSampleBias(noise_vol2, linear_repeat, c * freqs.x * 56.0 + ax * ty * speeds.x * 1.4 + magic, 0.8).xyz;
        let w1 = textureSampleBias(noise_vol1, linear_repeat, c.yzx * freqs.y * 56.0 + ax.yzx * ty * speeds.y * 1.4 + magic, 0.8).xyz;
        let w2 = textureSampleBias(noise_vol3, linear_repeat, c.zxy * freqs.z * 56.0 + ax.zxy * ty * speeds.z * 1.4 + magic, 0.8).xyz;
        let wn = (w0 * 2.0 - 1.0) * amps.x + (w1 * 2.0 - 1.0) * amps.y + (w2 * 2.0 - 1.0) * amps.z;
        n = normalize(n + wetness3 * wn * 0.7);
    }

    var light: vec3<f32>;
    var col_refl: vec3<f32>;
    {
        let edn = dot(e, n);
        light = textureSample(diffuse_cube, linear_repeat, n).xyz;
        let refl_wetness = wetness2 * 0.3;
        let rock_spec = moss_color.w * 0.2 * 1.05;
        let r = normalize(2.0 * n * edn - e);
        col_refl = textureSample(spec_cube, linear_repeat, r).xyz;
        col_refl *= refl_wetness + rock_spec;
        let lo = 0.19 * ao_scale * 1.06;
        let hi = 0.38 * ao_scale * 1.06;
        col_refl *= saturate((v.noise_ambo.w - lo) * (1.0 / (hi - lo)));
    }
    var final_color = (light * occlusion * 1.1 * diffuse_col * 1.20 + col_refl * 2.1 * 1.33) * 0.96;
    final_color = apply_fog(final_color, v.ws_fog.w);
    return vec4<f32>(final_color * GLOBAL_COLOR_SCALE, 0.0);
}

@fragment
fn fs_zfirst() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}
