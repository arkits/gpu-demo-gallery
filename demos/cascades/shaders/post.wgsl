// Full-screen passes: decal2D_scale (copy), downsample_glow, lineblur,
// composite (glow, rainbow, saturation, fade) and the overlays (help and
// about pictures, the NVIDIA logo, "press F1").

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

struct Post {
    // lineblur: blurAxisAndTexelBias; downsample: unused.
    axis: vec4<f32>,
    // source texture size and its inverse.
    src: vec4<f32>,
    // .x glow_str, .y brightness.
    glow: vec4<f32>,
    rainbow_color: vec4<f32>,
    rainbow_dir: vec4<f32>,
    inv_view_proj: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> sliders: Sliders;
@group(0) @binding(1) var<uniform> post: Post;
@group(0) @binding(2) var tex: texture_2d<f32>;
@group(0) @binding(3) var tex2: texture_2d<f32>;
@group(0) @binding(4) var linear_clamp: sampler;
@group(0) @binding(5) var spectrum: texture_2d<f32>;

const GLOBAL_COLOR_SCALE: f32 = 0.5;
const SOFTNESS: f32 = 0.32;

struct V2F {
    @builtin(position) pos: vec4<f32>,
    @location(0) tex: vec2<f32>,
}

@vertex
fn vs_full(@builtin(vertex_index) v: u32) -> V2F {
    let xy = vec2<f32>(f32((v << 1u) & 2u), f32(v & 2u));
    var o: V2F;
    o.pos = vec4<f32>(xy * 2.0 - 1.0, 0.5, 1.0);
    o.tex = vec2<f32>(xy.x, 1.0 - xy.y);
    return o;
}

@fragment
fn fs_copy(v: V2F) -> @location(0) vec4<f32> {
    return textureSample(tex, linear_clamp, v.tex);
}

@fragment
fn fs_downsample(v: V2F) -> @location(0) vec4<f32> {
    let t1 = v.tex;
    let t2 = post.src.zw;
    var sum = textureSample(tex, linear_clamp, t1 + t2 * vec2<f32>(-1.0, -1.0)).xyz;
    sum += textureSample(tex, linear_clamp, t1 + t2 * vec2<f32>(-1.0, 1.0)).xyz;
    sum += textureSample(tex, linear_clamp, t1 + t2 * vec2<f32>(1.0, -1.0)).xyz;
    sum += textureSample(tex, linear_clamp, t1 + t2 * vec2<f32>(1.0, 1.0)).xyz;
    sum *= 1.0 / 4.0;
    sum /= GLOBAL_COLOR_SCALE;
    sum = min(vec3<f32>(1.55), sum);
    var o = (sum - 1.03) * 3.3;
    o = max(vec3<f32>(0.0), o);
    o += sum * mix(1.0, SOFTNESS, post.glow.x);
    var w = textureSample(tex2, linear_clamp, t1 + t2 * vec2<f32>(-1.0, -1.0)).x;
    w += textureSample(tex2, linear_clamp, t1 + t2 * vec2<f32>(-1.0, 1.0)).x;
    w += textureSample(tex2, linear_clamp, t1 + t2 * vec2<f32>(1.0, -1.0)).x;
    w += textureSample(tex2, linear_clamp, t1 + t2 * vec2<f32>(1.0, 1.0)).x;
    return vec4<f32>(o, w * 0.25);
}

@fragment
fn fs_lineblur(v: V2F) -> @location(0) vec4<f32> {
    let t1 = v.tex + post.src.zw * (post.axis.zw - 0.0);
    let t2 = post.axis.xy * post.src.zw * 2.9;
    let w1 = 0.25;
    let w2 = 0.50;
    let w3 = 0.75;
    var sum = vec4<f32>(0.0);
    for (var k = -11; k <= 11; k++) {
        let s = textureSample(tex, linear_clamp, t1 + t2 * f32(2 * k));
        let a = abs(k);
        if a >= 9 {
            sum = vec4<f32>(sum.xyz + s.xyz * w1, sum.w);
        } else if a >= 6 {
            sum = vec4<f32>(sum.xyz + s.xyz * w2, sum.w);
        } else if a >= 3 {
            sum += s * w3;
        } else {
            sum += s;
        }
    }
    let xyz = sum.xyz * (1.0 / (5.0 + 6.0 * (w3 + w2 + w1)));
    let ww = sum.w * (1.0 / (5.0 + 6.0 * w3));
    return vec4<f32>(xyz, ww);
}

fn add_rainbow(uv_in: vec2<f32>) -> vec3<f32> {
    let uv = vec2<f32>(uv_in.x, 1.0 - uv_in.y);
    var p1 = post.inv_view_proj * vec4<f32>(uv * 2.0 - 1.0, 1.0, 1.0);
    var p2 = post.inv_view_proj * vec4<f32>(uv * 2.0 - 1.0, 0.99994, 1.0);
    p1 /= p1.w;
    p2 /= p2.w;
    let pt_to_eye = normalize(p2.xyz - p1.xyz);
    let pt_to_light = post.rainbow_dir.xyz;
    let t = dot(pt_to_eye, pt_to_light);
    let off = (t - 0.743) * 85.6;
    let covers = sliders.rainbow_degrees;
    let dist = clamp(0.5 + off / covers, 0.0, 1.0);
    let cut = clamp((pt_to_light.y - pt_to_eye.y) * 4.0, 0.0, 1.0);
    let c = textureSample(spectrum, linear_clamp, vec2<f32>(dist, 0.5));
    return c.xyz * (c.a * cut);
}

@fragment
fn fs_composite(v: V2F) -> @location(0) vec4<f32> {
    let uv = v.tex;
    var b = textureSample(tex2, linear_clamp, uv);
    b /= GLOBAL_COLOR_SCALE;
    let glow = textureSample(tex, linear_clamp, uv);
    var ret = mix(b.xyz, b.xyz * (1.0 - SOFTNESS) + glow.xyz, vec3<f32>(post.glow.x));
    let lum = clamp(ret.x * 0.33 + ret.y * 0.37 + ret.z * 0.30, 0.0, 1.0);
    let mist = glow.w * (0.35 - 0.25 * lum) * 3.0 * sliders.rainbow_strength;
    ret += add_rainbow(uv) * mist * post.rainbow_color.xyz * 0.7;
    let grey = dot(ret, vec3<f32>(0.33, 0.37, 0.30));
    ret = mix(vec3<f32>(grey), ret, vec3<f32>(sliders.color_saturation * 1.15));
    return vec4<f32>(ret * post.glow.y, 1.0);
}

// Overlays: a picture at a rectangle in clip space, alpha blended.
struct Overlay {
    // clip-space rectangle x0, y0, x1, y1
    rect: vec4<f32>,
    // .x opacity, .y streak (logo), .z time
    misc: vec4<f32>,
}

@group(1) @binding(0) var<uniform> ov: Overlay;
@group(1) @binding(1) var ov_tex: texture_2d<f32>;

@vertex
fn vs_overlay(@builtin(vertex_index) v: u32) -> V2F {
    let c = vec2<f32>(f32(v & 1u), f32((v >> 1u) & 1u));
    var o: V2F;
    o.pos = vec4<f32>(mix(ov.rect.xy, ov.rect.zw, c), 0.5, 1.0);
    // v = 1 at the top: pictures are stored from the bottom row.
    o.tex = c;
    return o;
}

@fragment
fn fs_picture(v: V2F) -> @location(0) vec4<f32> {
    var r = textureSample(ov_tex, linear_clamp, v.tex);
    r.w *= ov.misc.x;
    return r;
}

@fragment
fn fs_logo(v: V2F) -> @location(0) vec4<f32> {
    var c = textureSample(ov_tex, linear_clamp, v.tex);
    c.w *= clamp(ov.misc.x, 0.0, 1.0);
    let period = 25.0;
    var t = (v.tex.x + v.tex.y) * 0.01 - ov.misc.z / period;
    t = fract(t);
    t = clamp(1.5 - abs(t - 0.5) * 999.0, 0.0, 1.0);
    c = vec4<f32>(c.xyz * (1.0 + t * ov.misc.y), c.w);
    return c;
}
