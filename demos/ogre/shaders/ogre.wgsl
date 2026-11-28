//! The demo's programs (`shaders/` in the installer), line by line:
//! `colorBumpSpec.vp30` / `colorBumpSpec.fp30asm` (bump_v, bump_f),
//! `colorBumpSpecOcc.vp30` / `.fp30asm` (bump_occ_v, bump_occ_f),
//! `colorBumpSpecDisplace.vp30` (bump_displace_v), `colorBumpDiffuse.fp30`
//! (bump_diffuse_f), `shadow.vp30` / `.fp30`, `background.vp20` / `.fp30`
//! and `transform.vp20` for the shadow pass. Matrices follow OpenGL; the
//! host turns clip depth into wgpu's 0..1 range. fp30 "X" (fixed) results
//! are clamped to [-2, 2) as the hardware does.

struct Globals {
    /// World direction to the light (`LightParam` property 4).
    light_dir: vec4f,
    /// `viewInv._14_24_34_44`: the eye in the world.
    eye: vec4f,
};

struct Draw {
    model_view_proj: mat4x4f,
    model: mat4x4f,
    /// Object to shadow map window coordinates (OpenGL's, t upwards).
    shadow: mat4x4f,
    /// The shadow pass's `modelViewProj`.
    light_mvp: mat4x4f,
    diffuse: vec4f,
    specular: vec4f,
    ambient: vec4f,
    shadow_ambient: vec2f,
    bump_scale: vec2f,
    displace: f32,
    /// 1: alpha test (GL_GREATER 128/255).
    flags: u32,
    _pad: vec2f,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_compare: sampler_comparison;
@group(1) @binding(0) var<uniform> d: Draw;
@group(2) @binding(0) var diff_tex: texture_2d<f32>;
@group(2) @binding(1) var bump_tex: texture_2d<f32>;
@group(2) @binding(2) var phong_tex: texture_2d<f32>;
@group(2) @binding(3) var diff_sampler: sampler;
@group(2) @binding(4) var bump_sampler: sampler;
@group(2) @binding(5) var phong_sampler: sampler;

struct In {
    @location(0) coord: vec3f,
    @location(1) normal: vec3f,
    @location(2) tangent: vec4f,
    @location(3) texture: vec2f,
    @location(4) occlusion: f32,
};

/// `v2fConnectorTS`.
struct TS {
    @builtin(position) hpos: vec4f,
    @location(0) texture: vec2f,
    @location(1) shadow: vec4f,
    @location(2) light_dir: vec3f,
    @location(3) half_angle: vec3f,
    /// COL0: clamped to [0, 1] like a color interpolant.
    @location(4) occlusion: vec4f,
};

fn vec_mul(m: mat4x4f, v: vec3f) -> vec3f {
    return (m * vec4f(v, 0.0)).xyz;
}

/// The shared body of the three bump vertex programs; `tn` picks
/// cross(T, N) (Occ, Displace) over cross(N, T) (plain).
fn bump(in: In, p: vec4f, tn: bool) -> TS {
    var out: TS;
    let n = normalize(vec_mul(d.model, in.normal));
    var t = normalize(vec_mul(d.model, in.tangent.xyz));
    var b: vec3f;
    if (tn) {
        b = in.tangent.w * normalize(cross(t, n));
    } else {
        b = in.tangent.w * normalize(cross(n, t));
    }
    t = t * d.bump_scale.x;
    b = b * d.bump_scale.y;
    let l = g.light_dir.xyz;
    out.light_dir = vec3f(dot(l, t), dot(l, b), dot(l, n));
    let pos_world = d.model * p;
    let eye_vec = normalize(g.eye.xyz - pos_world.xyz);
    let h = normalize(l + eye_vec);
    out.half_angle = vec3f(dot(h, t), dot(h, b), dot(h, n));
    out.texture = in.texture;
    out.occlusion = vec4f(clamp(in.occlusion, 0.0, 1.0));
    out.shadow = d.shadow * p;
    out.hpos = d.model_view_proj * p;
    return out;
}

@vertex
fn bump_v(in: In) -> TS {
    return bump(in, vec4f(in.coord, 1.0), false);
}

@vertex
fn bump_occ_v(in: In) -> TS {
    return bump(in, vec4f(in.coord, 1.0), true);
}

@vertex
fn bump_displace_v(in: In) -> TS {
    return bump(in, vec4f(in.coord + d.displace * in.normal, 1.0), true);
}

fn x(v: vec3f) -> vec3f {
    return clamp(v, vec3f(-2.0), vec3f(2.0));
}

fn x1(v: f32) -> f32 {
    return clamp(v, -2.0, 2.0);
}

/// TXP with a depth compare: 1 where lit. The map wraps to its border
/// (`wrapU/V` 2), which would shadow everything outside the light's view,
/// but captures of the original on GeForce FX show the ground lit to the
/// horizon, so outside the map counts as lit [V by video].
fn shadow_test(c: vec4f) -> f32 {
    let p = c.xyz / c.w;
    let lit = textureSampleCompareLevel(shadow_map, shadow_compare, vec2f(p.x, 1.0 - p.y), p.z);
    let inside = all(p.xy >= vec2f(0.0)) && all(p.xy <= vec2f(1.0)) && p.z <= 1.0;
    return select(1.0, lit, inside);
}

/// `normalizeCube`: the bump vector made unit length (remapped maps arrive
/// signed).
fn bump_normal(uv: vec2f) -> vec3f {
    let n = textureSample(bump_tex, bump_sampler, uv).xyz * 2.0 - 1.0;
    return normalize(n);
}

@fragment
fn bump_f(v: TS) -> @location(0) vec4f {
    let h0 = bump_normal(v.texture);
    let h1 = textureSample(diff_tex, diff_sampler, v.texture);
    let s = shadow_test(v.shadow);
    let h3 = vec2f(x1(dot(h0, v.light_dir)), x1(dot(h0, v.half_angle)));
    let factor = x1(d.shadow_ambient.y * s + d.shadow_ambient.x);
    let lighting = textureSample(phong_tex, phong_sampler, h3);
    var c = x(lighting.xyz * h1.xyz);
    let spec = x1(x1(lighting.w * h1.w) * s);
    c = x(c * d.diffuse.xyz);
    c = x(c * factor);
    c = x(d.ambient.xyz * h1.xyz + c);
    return vec4f(x(vec3f(spec) + c), 1.0);
}

@fragment
fn bump_occ_f(v: TS) -> @location(0) vec4f {
    let h0 = bump_normal(v.texture);
    let h1 = textureSample(diff_tex, diff_sampler, v.texture);
    let s = shadow_test(v.shadow);
    let h3 = vec2f(x1(dot(h0, v.light_dir)), x1(dot(h0, v.half_angle)));
    let factor = x1(d.shadow_ambient.y * s + d.shadow_ambient.x);
    let lighting = textureSample(phong_tex, phong_sampler, h3);
    var c = x(lighting.xyz * h1.xyz);
    c = x(c * d.diffuse.xyz);
    c = x(c * factor);
    var spec = x1(lighting.w * s);
    spec = x1(spec * h1.w);
    c = x(spec * d.specular.xyz + c);
    let ambient = x(v.occlusion.xyz * d.ambient.xyz);
    return vec4f(x(ambient * h1.xyz + c), 1.0);
}

@fragment
fn bump_diffuse_f(v: TS) -> @location(0) vec4f {
    let n = textureSample(bump_tex, bump_sampler, v.texture).xyz * 2.0 - 1.0;
    let color = textureSample(diff_tex, diff_sampler, v.texture);
    let s = shadow_test(v.shadow);
    let factor = x1(d.shadow_ambient.x + d.shadow_ambient.y * s);
    let diffuse = max(0.0, x1(dot(n, v.light_dir)));
    let c = d.ambient.xyz * color.xyz + diffuse * color.xyz * d.diffuse.xyz * factor;
    if ((d.flags & 1u) != 0u && color.w <= 128.0 / 255.0) {
        discard;
    }
    return vec4f(x(c), color.w);
}

/// `shadow.vp30`: the ground, with four shadow samples.
struct Ground {
    @builtin(position) hpos: vec4f,
    @location(0) tex0: vec2f,
    @location(1) tex1: vec4f,
    @location(2) tex2: vec4f,
    @location(3) tex3: vec4f,
    @location(4) tex4: vec4f,
};

@vertex
fn shadow_v(in: In) -> Ground {
    var out: Ground;
    let p = vec4f(in.coord, 1.0);
    let shadow = d.shadow * p;
    let blur_width = 4.0;
    let shadow_map_size = 1024.0;
    let k = vec4f(1.0 / shadow_map_size) * shadow.w * blur_width;
    out.tex0 = in.texture;
    out.tex1 = shadow + k * vec4f(-0.5, -1.0, 1.0, 0.0);
    out.tex2 = shadow + k * vec4f(1.0, -0.5, 1.0, 0.0);
    out.tex3 = shadow + k * vec4f(0.5, 1.0, 1.0, 0.0);
    out.tex4 = shadow + k * vec4f(-1.0, 0.5, 1.0, 0.0);
    out.hpos = d.model_view_proj * p;
    return out;
}

@fragment
fn shadow_f(v: Ground) -> @location(0) vec4f {
    let w = 0.25;
    var s = shadow_test(v.tex1) * w;
    s = s + shadow_test(v.tex2) * w;
    s = s + shadow_test(v.tex3) * w;
    s = s + shadow_test(v.tex4) * w;
    let c = textureSample(diff_tex, diff_sampler, v.tex0);
    return vec4f(c.xyz * (0.6 + 0.4 * s), c.w);
}

struct Bg {
    @builtin(position) hpos: vec4f,
    @location(0) texture: vec2f,
};

@vertex
fn bg_v(in: In) -> Bg {
    var out: Bg;
    out.hpos = d.model_view_proj * vec4f(in.coord, 1.0);
    out.texture = in.texture;
    return out;
}

@fragment
fn bg_f(v: Bg) -> @location(0) vec4f {
    return textureSample(diff_tex, diff_sampler, v.texture);
}

/// `transform.vp20`, the shadow pass's override.
@vertex
fn transform_v(in: In) -> @builtin(position) vec4f {
    return d.light_mvp * vec4f(in.coord, 1.0);
}
