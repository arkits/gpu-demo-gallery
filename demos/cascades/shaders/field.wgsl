// build_field.{vsh,gsh,psh}: one thin slice of the density field per instance.
// The geometry shader only routed instances to 3D slices; here each slice is
// its own render pass.

struct FieldCB {
    offset_y: vec4<f32>,
    initial_qq_adj: vec4<f32>,
    pos_cyl_rad_inv: vec4<f32>,
    pos_cyl_dbz: vec4<f32>,
    pos_cyl_str: vec4<f32>,
    sag: vec4<f32>,
    ring_str: vec4<f32>,
    ring_freq: vec4<f32>,
    neg_cyl_str: vec4<f32>,
    neg_cyl_dbz: vec4<f32>,
    edge_clip_str: vec4<f32>,
    highfreq_roam_bias: vec4<f32>,
    prewarp_freq: vec4<f32>,
    prewarp_amp: vec4<f32>,
    high_freq_oct_att_freq: vec4<f32>,
    noise_freq: vec4<f32>,
    noise_amp: vec4<f32>,
    noise_amp_per_octave: array<vec4<f32>, 5>,
    noise_freq_per_octave: array<vec4<f32>, 5>,
    rot_per_octave: array<vec4<f32>, 5>,
    inv_scales_sum: vec4<f32>,
    cyl_holes_scale_and_amp: vec4<f32>,
    cyl_holes_prevalence: vec4<f32>,
    ring_vs_helix_bias: vec4<f32>,
    ring_and_helix_str: vec4<f32>,
    helix_freq: vec4<f32>,
    rand: array<vec4<f32>, 64>,
}

// Per thin slice: .x = world y, then the four pillar centres.
struct Slice {
    ypos: vec4<f32>,
    xc_yc: array<vec4<f32>, 2>,
}

@group(0) @binding(0) var<uniform> rock: RockCB;
@group(0) @binding(1) var<uniform> fd: FieldCB;
@group(0) @binding(2) var<storage, read> slices: array<Slice>;
@group(0) @binding(3) var noise0: texture_3d<f32>;
@group(0) @binding(4) var noise1: texture_3d<f32>;
@group(0) @binding(5) var noise2: texture_3d<f32>;
@group(0) @binding(6) var noise3: texture_3d<f32>;
@group(0) @binding(7) var linear_repeat: sampler;
@group(0) @binding(8) var nearest_repeat: sampler;

fn pillar(s: Slice, i: i32) -> vec2<f32> {
    let v = s.xc_yc[i / 2];
    if (i % 2) == 0 {
        return v.xy;
    }
    return v.zw;
}

fn smoothy(t: f32) -> f32 {
    return t * t * (3.0 - 2.0 * t);
}

fn lq_unsigned(uvw: vec3<f32>, t: texture_3d<f32>) -> f32 {
    return textureSample(t, linear_repeat, uvw).w;
}

fn lq_signed(uvw: vec3<f32>, t: texture_3d<f32>) -> f32 {
    return lq_unsigned(uvw, t) * 2.0 - 1.0;
}

fn hq_signed(uvw: vec3<f32>, t: texture_3d<f32>) -> f32 {
    var ijk = uvw * NOISE_LATTICE_SIZE;
    let dijk = ijk - floor(ijk);
    ijk = ijk - dijk;
    let base = (ijk + 0.25) / NOISE_LATTICE_SIZE;
    let st = vec2<f32>(0.0, 1.0 / NOISE_LATTICE_SIZE);
    var q1: vec4<f32>;
    var q2: vec4<f32>;
    var deltas = vec4<f32>(dijk, dijk.z - 1.0);
    var s = textureSample(t, nearest_repeat, base + st.xxx);
    q1.x = s.w - dot(s.xyz, deltas.xyz);
    s = textureSample(t, nearest_repeat, base + st.xxy);
    q2.x = s.w - dot(s.xyz, deltas.xyw);
    deltas.x = dijk.x - 1.0;
    s = textureSample(t, nearest_repeat, base + st.yxx);
    q1.y = s.w - dot(s.xyz, deltas.xyz);
    s = textureSample(t, nearest_repeat, base + st.yxy);
    q2.y = s.w - dot(s.xyz, deltas.xyw);
    deltas.y = dijk.y - 1.0;
    s = textureSample(t, nearest_repeat, base + st.yyx);
    q1.w = s.w - dot(s.xyz, deltas.xyz);
    s = textureSample(t, nearest_repeat, base + st.yyy);
    q2.w = s.w - dot(s.xyz, deltas.xyw);
    deltas.x = dijk.x;
    s = textureSample(t, nearest_repeat, base + st.xyx);
    q1.z = s.w - dot(s.xyz, deltas.xyz);
    s = textureSample(t, nearest_repeat, base + st.xyy);
    q2.z = s.w - dot(s.xyz, deltas.xyw);
    let f = (3.0 - 2.0 * dijk) * dijk * dijk;
    q1 = mix(q1, q2, vec4<f32>(f.z));
    let a = mix(q1.xy, q1.zw, vec2<f32>(f.y));
    let r = mix(a.x, a.y, f.x);
    return r * 2.0 - 1.0;
}

fn hq_unsigned(uvw: vec3<f32>, t: texture_3d<f32>) -> f32 {
    return hq_signed(uvw, t) * 0.5 + 0.5;
}

@fragment
fn fs_field(q: Quad) -> @location(0) vec4<f32> {
    let tex = q.pos.xy / vec2<f32>(rock.voxel_dim.x, rock.voxel_dim.z);
    let sl = slices[q.inst];
    let ws = vec3<f32>(tex.x * 2.0 - 1.0, sl.ypos.x, tex.y * 2.0 - 1.0);
    var qq = fd.initial_qq_adj.x;

    let x = ws.x;
    var y = ws.y + fd.offset_y.x;
    let z = ws.z;
    let true_rad_squared = x * x + z * z;
    let true_rad = sqrt(true_rad_squared);
    var my_rad: f32;

    for (var i = 1; i < 4; i++) {
        let c = pillar(sl, i);
        let dx = x - c.x;
        let dz = z - c.y;
        my_rad = sqrt(dx * dx + dz * dz);
        let t = my_rad * fd.pos_cyl_rad_inv.x;
        var contrib = 1.0 / t - 1.0;
        contrib *= fd.pos_cyl_str.x;
        qq += max(contrib, 0.0);
    }

    my_rad = true_rad;
    y -= my_rad * fd.sag.x;

    var ring_vs_helix = saturate(0.5 + 1.0 * cos(y * 1.3) + fd.ring_vs_helix_bias.x);
    ring_vs_helix = smoothy(ring_vs_helix);

    {
        let ring_str = fd.ring_str.x;
        var t_cliff = y * fd.ring_freq.x * 0.9 + 100.0;
        t_cliff = 0.5 + 0.5 * cos(t_cliff);
        qq += pow(t_cliff, 4.0) * ring_str * saturate(3.0 - 3.0 * true_rad) * ring_vs_helix
            * fd.ring_and_helix_str.x;
    }
    {
        let helix_att = saturate(1.0 / (true_rad * true_rad * 3.5 + 0.1)) * saturate(true_rad * 15.0);
        let ang = y * fd.helix_freq.x;
        let v = vec2<f32>(cos(ang), sin(ang));
        qq += dot(v, normalize(vec2<f32>(x, z))) * 0.34 * helix_att * (1.0 - ring_vs_helix)
            * fd.ring_and_helix_str.x;
    }

    let c0 = pillar(sl, 0);
    let dx = x - c0.x;
    let dz = z - c0.y;
    let my_rad_squared = dx * dx + dz * dz;
    my_rad = sqrt(my_rad_squared);
    qq -= 1.0 / (my_rad * my_rad_squared + fd.neg_cyl_dbz.x) * fd.neg_cyl_str.x;
    qq -= 0.18 * saturate(1.0 - 10.0 * my_rad_squared);

    let t2 = true_rad;
    if t2 > 0.58 {
        qq -= (0.42 / (1.0 - min(t2 * 1.03, 0.999)) - 1.0) * fd.edge_clip_str.x;
    }

    var x2 = x * fd.noise_freq.x;
    var y2 = y * fd.noise_freq.x;
    var z2 = z * fd.noise_freq.x;
    let ws_unwarped = vec4<f32>(x2, y2, z2, 1.0);

    let v_prewarp = vec4<f32>(vec3<f32>(x, y, z) * 0.005, 1.0);
    let vt0 = (rock.prewarp[0] * v_prewarp).xyz * fd.prewarp_freq.x;
    let vt1 = (rock.prewarp[1] * v_prewarp).xyz * fd.prewarp_freq.x;
    var pw: vec4<f32>;
    pw.x = lq_signed(vt0, noise1) + lq_signed(vt1, noise2);
    pw.y = lq_signed(vt0, noise2) + lq_signed(vt1, noise0);
    pw.z = lq_signed(vt0, noise3) + lq_signed(vt1, noise1);
    pw.w = lq_unsigned(vt0 * 5.0, noise0);
    let amt = fd.prewarp_amp.x;
    x2 += amt * pw.x;
    y2 += amt * pw.y;
    z2 += amt * pw.z;

    pw.x = lq_unsigned(vt0 * 5.0 * 1.1, noise1);
    let highest_freq_mult = saturate(pw.x * 1.6 - 0.4);
    let second_highest_freq_mult = saturate(pw.x * 1.6 + 0.1);

    let wc = vec4<f32>(x2, y2, z2, 1.0);

    // Gopher holes / slices.
    {
        // float4 * float3 truncates to float3, so mul() ignores the translation.
        let oc = (rock.octave[1] * vec4<f32>(wc.xyz * fd.cyl_holes_scale_and_amp.xyz, 0.0)).xyz;
        var t = hq_unsigned(oc * 0.05, noise0);
        let zz = 0.6 * (1.0 - fd.cyl_holes_prevalence.x);
        t = saturate(t * (1.0 + zz) - zz);
        t = t * t * (3.0 - 2.0 * t);
        let dqq = -saturate(t * t * 10.0) * 0.3;
        qq += dqq * fd.cyl_holes_scale_and_amp.w * 0.4;
    }

    // Radial fingers.
    {
        let px = length(wc.xz);
        let py = atan(wc.z / wc.x);
        var fingers = sin(py * 6.0) * sin(wc.y * 7.0);
        fingers *= 0.05;
        fingers *= px;
        qq += fingers;
    }

    var nv = 0.0;
    let fm = 0.090 * 0.5 * 1.05;
    let am = 0.240 * 8.0 * 0.5;
    // As above: no translation for the first octave.
    let low_sc = vec3<f32>(1.0, 2.0, 1.0);
    var oc = (rock.octave[0] * vec4<f32>(wc.xyz * low_sc, 0.0)).xyz * 1.0;
    nv += lq_signed(oc * fm, noise0) * fd.noise_amp_per_octave[0].x;
    oc = (rock.octave[1] * wc).xyz * 1.36;
    nv += lq_signed(oc * fm, noise1) * fd.noise_amp_per_octave[1].x * 1.1;
    oc = (rock.octave[2] * ws_unwarped).xyz * pow(1.36, 2.0);
    nv += lq_signed(oc * fm, noise2) * fd.noise_amp_per_octave[2].x * second_highest_freq_mult * 1.2 * 0.9;
    oc = (rock.octave[3] * ws_unwarped).xyz * pow(1.36, 3.0);
    nv += lq_signed(oc * fm, noise3) * fd.noise_amp_per_octave[3].x * highest_freq_mult * 1.0;
    let impact = nv * fd.inv_scales_sum.x * fd.noise_amp.x * am * 0.9;
    qq -= impact;

    var qq2 = abs(qq);
    qq2 = 1.0 - 1.0 / (qq2 + 1.0);
    qq = qq2 * (saturate(qq * 99999.0) * 2.0 - 1.0);
    qq = (saturate((qq * 5.0) * 0.5 + 0.5) * 2.0 - 1.0) / 5.0;
    return vec4<f32>(qq);
}
