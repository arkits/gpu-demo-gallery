// DragonFlyb67bv4(_SUPER_LO).vsh, DragonFlyb83bv4.vsh, DragonFlyWing.vsh and
// DragonFly.psh. Matrices are column-major: HLSL mul(M, v) is M * v, and
// vecMul(M, v) is the upper 3x3 of M times v.

struct Globals {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // .x wing_opacity, .y wireframe.
    misc: vec4<f32>,
}

@group(0) @binding(0) var<uniform> g: Globals;
// DF_model_mats.modelMat, one per particle.
@group(0) @binding(1) var<storage, read> model_mat: array<mat4x4<f32>>;
// DF_remap_info.index of the three levels of detail, 64 apart; the instance
// number carries the offset.
@group(0) @binding(2) var<storage, read> remap: array<u32>;
@group(0) @binding(3) var<storage, read> skin1: array<mat4x4<f32>>;
@group(0) @binding(4) var<storage, read> skin2: array<mat4x4<f32>>;
// wingMat 1-4 then midWingMat 1-4, 64 apart.
@group(0) @binding(5) var<storage, read> wing_mats: array<mat4x4<f32>>;
@group(0) @binding(6) var diffuse_cube: texture_cube<f32>;
@group(0) @binding(7) var spec_cube: texture_cube<f32>;
@group(0) @binding(8) var cube_sampler: sampler;
@group(0) @binding(9) var linear_clamp: sampler;
@group(0) @binding(10) var aniso: sampler;

@group(1) @binding(0) var color_tex: texture_2d<f32>;
@group(1) @binding(1) var bump_tex: texture_2d<f32>;
// .x which wing (0-3), for the wing shapes.
@group(1) @binding(2) var<uniform> shape: vec4<u32>;

const GLOBAL_COLOR_SCALE: f32 = 0.5;

struct Body {
    @location(0) weights: vec4<f32>,
    @location(1) bones: vec4<f32>,
    @location(2) pos: vec3<f32>,
    @location(3) normal: vec3<f32>,
    @location(4) tangent: vec3<f32>,
    @location(5) tex: vec2<f32>,
}

struct Wing {
    @location(2) pos: vec3<f32>,
    @location(3) normal: vec3<f32>,
    @location(4) tangent: vec3<f32>,
    @location(5) tex: vec2<f32>,
}

struct V2F {
    @builtin(position) proj: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangent: vec3<f32>,
    @location(3) binormal: vec3<f32>,
    @location(4) tex: vec2<f32>,
    @location(5) bary: vec3<f32>,
}

fn corner(vid: u32) -> vec3<f32> {
    let k = vid % 3u;
    return vec3<f32>(f32(k == 0u), f32(k == 1u), f32(k == 2u));
}

fn vec_mul(m: mat4x4<f32>, v: vec3<f32>) -> vec3<f32> {
    return mat3x3<f32>(m[0].xyz, m[1].xyz, m[2].xyz) * v;
}

fn ortho_normalize(i: vec3<f32>, base: vec3<f32>) -> vec3<f32> {
    return normalize(i - dot(i, base) * base);
}

fn body(a: Body, skin: mat4x4<f32>, inst: u32, vid: u32) -> V2F {
    let n_index = remap[inst];
    let m = model_mat[n_index];
    var world = skin * vec4<f32>(a.pos, 1.0);
    world = vec4<f32>((m * vec4<f32>(world.xyz, 1.0)).xyz, world.w);
    var o: V2F;
    o.proj = g.view_proj * world;
    let n = normalize(a.normal);
    let wn = vec_mul(m, vec_mul(skin, n));
    let t = ortho_normalize(a.tangent, n);
    let wt = vec_mul(m, vec_mul(skin, t));
    // The binormal passes through the model matrix a second time, as in the
    // original.
    let wb = vec_mul(m, normalize(cross(wt, wn)));
    o.world = world.xyz;
    o.normal = wn;
    o.tangent = wt;
    o.binormal = wb;
    o.tex = a.tex;
    o.bary = corner(vid);
    return o;
}

fn bone(b: f32) -> u32 {
    return u32(b);
}

@vertex
fn vs_super_lo(a: Body, @builtin(instance_index) inst: u32, @builtin(vertex_index) vid: u32) -> V2F {
    return body(a, skin1[3], inst, vid);
}

@vertex
fn vs_lo(a: Body, @builtin(instance_index) inst: u32, @builtin(vertex_index) vid: u32) -> V2F {
    let c = 1.0 / (a.weights.x + a.weights.y);
    let skin = a.weights.x * c * skin1[bone(a.bones.x)] + a.weights.y * c * skin1[bone(a.bones.y)];
    return body(a, skin, inst, vid);
}

@vertex
fn vs_hi(a: Body, @builtin(instance_index) inst: u32, @builtin(vertex_index) vid: u32) -> V2F {
    let skin = a.weights.x * skin2[bone(a.bones.x)] + a.weights.y * skin2[bone(a.bones.y)]
        + a.weights.z * skin2[bone(a.bones.z)] + a.weights.w * skin2[bone(a.bones.w)];
    return body(a, skin, inst, vid);
}

@vertex
fn vs_wing(a: Wing, @builtin(instance_index) inst: u32, @builtin(vertex_index) vid: u32) -> V2F {
    let n_index = remap[inst];
    let k = shape.x;
    let wing = wing_mats[k * 64u + n_index];
    let mid = wing_mats[(4u + k) * 64u + n_index];
    let obj = vec4<f32>(a.pos, 1.0);
    let l = saturate(abs(obj.x) * 0.08);
    let world = mix(wing * obj, mid * obj, vec4<f32>(l));
    var o: V2F;
    o.proj = g.view_proj * world;
    let n = normalize(a.normal);
    let wn = vec_mul(wing, n);
    let t = ortho_normalize(a.tangent, n);
    let wt = vec_mul(wing, t);
    o.world = world.xyz;
    o.normal = wn;
    o.tangent = wt;
    o.binormal = normalize(cross(wt, wn));
    o.tex = a.tex;
    o.bary = corner(vid);
    return o;
}

fn saturate(x: f32) -> f32 {
    return clamp(x, 0.0, 1.0);
}

// The wing shader samples both maps with LinearRepeat_Aniso, the body with
// LinearClamp.
fn shade(v: V2F, bump: vec2<f32>, sample: vec4<f32>, is_wing: bool) -> vec4<f32> {
    let n0 = normalize(v.normal);
    let n = normalize(n0 + bump.x * normalize(v.tangent) + bump.y * normalize(v.binormal));
    var diffuse = sample.xyz;
    if !is_wing {
        diffuse *= 0.7;
    }
    let light = textureSample(diffuse_cube, cube_sampler, n).xyz;
    let spec_mag = diffuse.y * 0.25;
    let e = normalize(g.eye.xyz - v.world);
    let edn = dot(e, n);
    let r = normalize(2.0 * n * edn - e);
    let spec = textureSample(spec_cube, cube_sampler, r).xyz * 4.0;
    var opacity = 1.0;
    if is_wing {
        let max_opacity = 0.8;
        let min_opacity = 0.35;
        opacity = max_opacity - (max_opacity - min_opacity) * saturate((sample.z - 0.45) * 3.0);
        let dist = length(g.eye.xyz - v.world);
        opacity *= mix(g.misc.x, 1.0, saturate((dist - 0.055) * 9.0));
        diffuse *= 0.3;
    }
    return vec4<f32>((diffuse * light + spec_mag * spec) * GLOBAL_COLOR_SCALE, opacity);
}

// 'w': drawBugsPass in wireframe, as edges of each triangle.
fn wire_cut(bary: vec3<f32>) -> bool {
    let w = fwidth(bary);
    let e = bary / max(w, vec3<f32>(1e-6));
    return g.misc.y > 0.0 && min(e.x, min(e.y, e.z)) >= 0.5;
}

@fragment
fn fs_body(v: V2F) -> @location(0) vec4<f32> {
    if wire_cut(v.bary) {
        discard;
    }
    let bump = (textureSample(bump_tex, linear_clamp, v.tex).xy * 2.0 - 1.0) * 2.3;
    return shade(v, bump, textureSample(color_tex, linear_clamp, v.tex), false);
}

@fragment
fn fs_wing(v: V2F) -> @location(0) vec4<f32> {
    if wire_cut(v.bary) {
        discard;
    }
    let bump = (textureSample(bump_tex, aniso, v.tex).xy * 2.0 - 1.0) * 9.0;
    return shade(v, bump, textureSample(color_tex, aniso, v.tex), true);
}

// flockMakePlane.gsh and flockDrawPlane.psh: each particle as a paper plane
// (the 'P' debug view), twelve vertices from the flock buffer.
@group(2) @binding(0) var<storage, read> flock: array<f32>;

struct Plane {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn vs_plane(@builtin(vertex_index) vid: u32) -> Plane {
    let b = (vid / 12u) * 11u;
    let k = vid % 12u;
    let size = 0.5;
    let plane_length = 0.1 * size;
    let plane_height = 0.02 * size;
    let plane_width = 0.1 * size;
    let shoulder_width = 0.03 * size;
    let pos = vec3<f32>(flock[b], flock[b + 1u], flock[b + 2u]);
    let dir = normalize(vec3<f32>(flock[b + 4u], flock[b + 5u], flock[b + 6u]));
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let side = cross(dir, up);
    let tip = pos + dir * plane_length / 2.0;
    let butt = pos - dir * plane_length / 2.0 - up * plane_height / 2.0;
    let rs = pos - dir * plane_length / 2.0 + up * plane_height / 2.0 + side * shoulder_width / 2.0;
    let ls = pos - dir * plane_length / 2.0 + up * plane_height / 2.0 - side * shoulder_width / 2.0;
    let rw = pos - dir * plane_length / 2.0 + up * plane_height / 4.0 + side * plane_width / 2.0;
    let lw = pos - dir * plane_length / 2.0 + up * plane_height / 4.0 - side * plane_width / 2.0;
    var tri: array<vec3<f32>, 12> = array<vec3<f32>, 12>(tip, rw, rs, tip, rs, butt, tip, butt, ls, tip, ls, lw);
    let t = k / 3u;
    // The normal of each face, from the shoulder and wing tips as the
    // geometry shader takes them.
    var n: vec3<f32>;
    var base: vec3<f32>;
    let wing_color = vec3<f32>(1.5);
    let body_color = vec3<f32>(0.75);
    if t == 0u {
        n = normalize(cross(normalize(tip - rw), normalize(tip - rs)));
        base = wing_color;
    } else if t == 1u {
        n = normalize(cross(normalize(tip - butt), normalize(tip - rs)));
        base = body_color;
    } else if t == 2u {
        n = normalize(cross(normalize(tip - ls), normalize(tip - butt)));
        base = body_color;
    } else {
        n = normalize(cross(normalize(tip - lw), normalize(tip - ls)));
        base = wing_color;
    }
    let light_amt = 0.5;
    let d = textureSampleLevel(diffuse_cube, cube_sampler, n, 0.0).xyz;
    var o: Plane;
    o.color = vec4<f32>(base * ((1.0 - light_amt) + light_amt * d), 1.0);
    o.pos = g.view_proj * vec4<f32>(tri[k], 1.0);
    return o;
}

struct PlaneOut {
    @location(0) color: vec4<f32>,
    @location(1) rainbow: vec4<f32>,
}

@fragment
fn fs_plane(v: Plane) -> PlaneOut {
    var o: PlaneOut;
    o.color = v.color;
    o.rainbow = vec4<f32>(0.0);
    return o;
}
