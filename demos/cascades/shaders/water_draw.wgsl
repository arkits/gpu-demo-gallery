// ParticleWaterVSMakeSprite + ParticleWaterPSAnimTexture (each particle as six
// vertices, as the original duplicated it 3x then 2x), and the wiggly-particle
// texture (ParticleWaterWiggle.*). Uses common.wgsl and the WaterCB of
// water.wgsl (repeated here).

struct Particle {
    pos: vec4<f32>,
    vel: vec4<f32>,
    params: vec4<f32>,
}

struct WaterCB {
    emitter: vec4<f32>,
    life: vec4<f32>,
    life2: vec4<f32>,
    move0: vec4<f32>,
    move1: vec4<f32>,
    move2: vec4<f32>,
    draw0: vec4<f32>,
    draw1: vec4<f32>,
    draw2: vec4<f32>,
    draw3: vec4<f32>,
    draw4: vec4<f32>,
    draw5: vec4<f32>,
    time: vec4<f32>,
    frame: vec4<f32>,
    click_dir: vec4<f32>,
    click_origin: vec4<f32>,
    start_xz: vec4<f32>,
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    eye: vec4<f32>,
}

struct Lights {
    col: array<vec4<f32>, 3>,
    avg: vec4<f32>,
    dir: array<vec4<f32>, 3>,
}

@group(0) @binding(0) var<uniform> rock: RockCB;
@group(0) @binding(1) var<uniform> w: WaterCB;
@group(0) @binding(2) var<storage, read> parts: array<Particle>;
@group(0) @binding(3) var<storage, read> wet: array<u32>;
@group(0) @binding(4) var ambo_tex: texture_3d<f32>;
@group(0) @binding(5) var field_tex: texture_3d<f32>;
@group(0) @binding(6) var linear_repeat: sampler;
@group(0) @binding(7) var<uniform> lights: Lights;
@group(0) @binding(8) var spec_cube: texture_cube<f32>;
@group(0) @binding(9) var sprite_tex: texture_2d<f32>;
@group(0) @binding(10) var sliding_tex: texture_2d<f32>;
@group(0) @binding(11) var mist_tex: texture_2d<f32>;
@group(0) @binding(12) var falling_tex: texture_2d<f32>;

const PI: f32 = 3.14159265358979;
const GLOBAL_COLOR_SCALE: f32 = 0.5;
// mults[24] of the sprite shader's ShaderCB: forward, sideways, u, v per corner.
const FWD = array<f32, 6>(1.0, 1.0, -1.0, 1.0, -1.0, -1.0);
const SIDE = array<f32, 6>(1.0, -1.0, 1.0, -1.0, 1.0, -1.0);
const TU = array<f32, 6>(0.0, 1.0, 0.0, 1.0, 0.0, 1.0);
const TV = array<f32, 6>(1.0, 1.0, 0.0, 1.0, 0.0, 0.0);

var<private> rseed: f32;

fn seed_rng(s: f32) {
    rseed *= fract(PI * s);
    if rseed == 0.0 {
        rseed = fract(w.time.x);
    }
}

fn my_random_direction(n: f32) -> vec3<f32> {
    return normalize(vec3<f32>(fract(n * 324.406566430), fract(n * 335.58764024), fract(n * 313.65497627)) * 2.0 - 1.0);
}

fn f(b: bool) -> f32 { return select(0.0, 1.0, b); }
fn is_emitter(p: vec4<f32>) -> bool { return p.w < 1.5; }
fn is_water(p: vec4<f32>) -> bool { return p.w > 1.5 && p.w < 3.5; }
fn is_mist(p: vec4<f32>) -> bool { return p.w > 3.5; }
fn is_falling(p: vec4<f32>) -> bool { return p.w > 1.5 && p.w < 2.5; }
fn is_small_mist(p: vec4<f32>) -> bool { return p.w > 3.5 && p.w < 4.5; }
fn is_big_mist(p: vec4<f32>) -> bool { return p.w > 4.5; }
fn since_mode_change(p: vec4<f32>) -> f32 { return w.time.x - p.z; }

fn wet_at(p: vec3<i32>, n: vec3<i32>) -> f32 {
    let q = ((p % n) + n) % n;
    return f32(wet[(q.z * n.y + q.y) * n.x + q.x] & 255u) / 255.0;
}

fn wetness(uvw: vec3<f32>) -> f32 {
    let n = vec3<i32>(i32(rock.voxel_dim.x) / 2, i32(rock.voxel_dim.z) / 2, i32(rock.voxel_dim.y) / 2);
    let t = uvw * vec3<f32>(n) - 0.5;
    let b = floor(t);
    let fr = t - b;
    let i = vec3<i32>(b);
    let c00 = mix(wet_at(i, n), wet_at(i + vec3<i32>(1, 0, 0), n), fr.x);
    let c10 = mix(wet_at(i + vec3<i32>(0, 1, 0), n), wet_at(i + vec3<i32>(1, 1, 0), n), fr.x);
    let c01 = mix(wet_at(i + vec3<i32>(0, 0, 1), n), wet_at(i + vec3<i32>(1, 0, 1), n), fr.x);
    let c11 = mix(wet_at(i + vec3<i32>(0, 1, 1), n), wet_at(i + vec3<i32>(1, 1, 1), n), fr.x);
    return mix(mix(c00, c10, fr.y), mix(c01, c11, fr.y), fr.z);
}

struct V2F {
    @builtin(position) pos: vec4<f32>,
    @location(0) vel: vec4<f32>,
    @location(1) world: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) tex: vec2<f32>,
    @location(4) params: vec4<f32>,
    @location(5) window: vec4<f32>,
}

fn path_normal(v: vec3<f32>) -> vec3<f32> {
    let side = vec3<f32>(v.x, 0.0, v.z);
    let n = normalize(v).y * normalize(side) + length(side) * vec3<f32>(0.0, -1.0, 0.0);
    return -n;
}

@vertex
fn vs_sprite(@builtin(vertex_index) vid: u32) -> V2F {
    let a = parts[vid / 6u];
    let corner = vid % 6u;
    let my = a.vel.w;
    rseed = w.frame.x;
    seed_rng(my * w.time.x * ((1.0 + f32(vid % 100u)) * 0.01));
    var o: V2F;
    let uvw = ws_to_uvw(rock, a.pos.xyz);
    let t = fract(uvw * rock.voxel_dim.xyz);
    let t2 = (3.0 - 2.0 * t) * t * t;
    let uvw2 = uvw + (t2 - t) * rock.inv_voxel_dim.xyz;
    let wet_sample = wetness(uvw);
    let ga = textureSampleLevel(ambo_tex, linear_repeat, uvw2, 0.0);
    let grad = normalize(ga.xyz * 2.0 - 1.0);
    let age = w.time.x - a.params.x;
    let mist = f(is_mist(a.params));
    o.vel = a.vel;
    o.world = a.pos.xyz;
    o.params = a.params;
    o.color = vec4<f32>(1.0);
    o.window = vec4<f32>(0.0);
    var len: f32;
    var wid: f32;
    if is_mist(a.params) {
        if is_small_mist(a.params) {
            let size = age * w.draw3.x * 3.0;
            len = size * w.draw2.w * 1.5;
            wid = size * w.draw2.w;
            o.color.w *= w.draw2.x;
        } else {
            let mistness = mist * saturate(age * w.draw3.x * my);
            len = mix(w.draw0.y, w.draw2.z * 1.5, mistness);
            wid = mix(w.draw0.x, w.draw2.z * 0.5, mistness);
            o.color.w *= w.draw2.y;
        }
    } else {
        len = w.draw0.y;
        wid = w.draw0.x;
        o.color.w *= saturate(wet_sample * 25.0);
    }
    wid *= mix(1.0, 2.0, saturate((since_mode_change(a.params) - 1.0) * 0.2));
    {
        let extra = mist * my * 0.5;
        let var_ = 1.0 + (my - 0.5);
        wid *= var_;
        len *= var_ + extra;
    }
    var quad: vec4<f32>;
    var pj_normal: vec3<f32>;
    {
        let ws = vec4<f32>(a.pos.xyz, 1.0);
        let ws2 = ws + vec4<f32>(a.vel.xyz, 0.0);
        let p1 = w.view_proj * ws;
        let p2 = w.view_proj * ws2;
        var fwd = mix(p2.xy - p1.xy, vec2<f32>(0.0, 1.0), vec2<f32>(mist));
        let stretch = mix(length(fwd), 1.0, mist);
        fwd = normalize(fwd);
        let side = vec2<f32>(fwd.y, -fwd.x);
        let down = vec4<f32>(fwd, 0.0, 0.0) * stretch * len;
        let sidec = vec4<f32>(side, 0.0, 0.0) * (1.0 + stretch) * 0.5 * wid;
        quad = p1 + down * FWD[corner] + sidec * SIDE[corner];
        pj_normal = path_normal(a.vel.xyz);
    }
    if is_water(a.params) {
        var quad_world: vec4<f32>;
        var ws_normal: vec3<f32>;
        {
            let sw = w.draw0.z * (1.2 + 0.5 * my);
            let sl = w.draw0.w * (0.7 + 0.5 * my);
            let ws = vec4<f32>(a.pos.xyz, 1.0);
            let fwd = a.vel.xyz;
            ws_normal = grad;
            let side = cross(normalize(fwd), ws_normal);
            let q = ws + vec4<f32>(fwd, 0.0) * sl * FWD[corner] + vec4<f32>(side, 0.0) * sw * SIDE[corner];
            quad_world = w.view_proj * q;
            // g_mWorldView._31_32_33_34: the view matrix's third row.
            let row = vec4<f32>(w.view[0].z, w.view[1].z, w.view[2].z, w.view[3].z);
            quad_world.z += 0.00028 / dot(vec4<f32>(q.xyz, 1.0), row);
        }
        if is_falling(a.params) {
            let tsm = w.time.x - a.params.z;
            var lerp_amt = (tsm / w.draw1.w) * my;
            lerp_amt = saturate(lerp_amt);
            quad = mix(quad_world, quad, vec4<f32>(lerp_amt));
            o.color = vec4<f32>(mix(ws_normal, pj_normal, vec3<f32>(saturate((lerp_amt + 0.001) * 100.0))), o.color.w);
            {
                let la = saturate(since_mode_change(a.params) * (0.2 + 0.1 * my));
                let eye_dist = distance(w.eye.xyz, a.pos.xyz);
                let grow = smoothstep(0.7, 4.0, eye_dist);
                o.window.x = mix(0.33, 0.75 - grow * 0.15, la);
                o.window.y = mix(0.25, 1.0 - grow * 0.6, la);
                o.window.z = (1.0 - o.window.x) * my;
                o.window.w = (1.0 - o.window.y) * fract(34.141592 * my);
            }
        } else {
            quad = quad_world;
            o.color = vec4<f32>(ws_normal, o.color.w);
        }
    }
    {
        o.color.w *= 1.0 - f(is_emitter(a.params));
        o.color.w *= saturate(ga.w * 2.0);
        let life = a.params.y - w.time.x;
        let water_in = saturate(age);
        let water_out = saturate(life * w.draw1.z);
        let mist_in = saturate(age * mix(w.draw3.y, w.draw3.z, f(is_big_mist(a.params))));
        let mist_out = saturate(life * mix(w.draw3.w, w.draw4.x, f(is_big_mist(a.params))));
        let fade = mix(min(water_in, water_out), min(mist_in, mist_out), mist);
        o.color.w *= fade;
    }
    o.tex = vec2<f32>(TU[corner], TV[corner]);
    o.pos = quad;
    return o;
}

struct Out {
    @location(0) col: vec4<f32>,
    @location(1) waterness: vec4<f32>,
}

fn spec_light(r: vec3<f32>) -> vec3<f32> {
    return textureSample(spec_cube, linear_repeat, r).xyz;
}

fn foo(r: vec3<f32>, e: f32) -> f32 {
    var d = dot(r, lights.dir[0].xyz);
    d = sin(d * 25.0);
    return pow(saturate(d), e) * 2.5 * lights.col[0].w;
}

@fragment
fn fs_sprite(v: V2F) -> Out {
    let uvw = ws_to_uvw(rock, v.world);
    let ic = v.color;
    let my = v.vel.w;
    var tc = v.tex;
    var o: Out;
    // Every sample first: WGSL needs them in uniform control flow.
    let mist_s = textureSample(mist_tex, linear_repeat, v.tex);
    let rockv = textureSample(field_tex, linear_repeat, uvw).x;
    rseed = w.frame.x;
    seed_rng(my * w.time.x);
    let slice_w = 0.5;
    let sx = (1.0 - slice_w) * my;
    let sy = my - w.time.x * (1.0 + my) * 1.5;
    let stc = v.tex * slice_w + vec2<f32>(sx, sy);
    let nm = textureSample(sliding_tex, linear_repeat, stc);
    var spr = v.tex;
    spr.x *= v.window.x;
    spr.y *= v.window.y;
    spr.x += v.window.z;
    spr.y += v.window.w;
    let sprite = textureSample(sprite_tex, linear_repeat, spr);
    let fall_n = textureSample(falling_tex, linear_repeat, spr);
    let normal = ic.xyz;
    let binormal = normalize(v.vel.xyz);
    let tangent = normalize(cross(normal, binormal));
    let view_vec = -normalize(w.eye.xyz - v.world);
    let edge = saturate(5.0 * (0.5 - max(abs(0.5 - v.tex.x), abs(0.5 - v.tex.y))));
    var bumped_s = vec3<f32>(0.0);
    {
        var bump = nm.xy * 2.0 - 1.0;
        bump *= 2.5 + (0.5 * my - 0.5);
        bumped_s = normalize(normal + bump.x * tangent + bump.y * binormal);
        bumped_s += my_random_direction(my) * 0.5;
    }
    let rs = reflect(view_vec, normalize(-bumped_s));
    let slide_spec_col = spec_light(rs);
    if is_mist(v.params) {
        var a = mix(mist_s.x, mist_s.y, f(is_big_mist(v.params)));
        a *= ic.w;
        a *= saturate(rockv * -10.0);
        o.col = vec4<f32>(GLOBAL_COLOR_SCALE, GLOBAL_COLOR_SCALE, GLOBAL_COLOR_SCALE, a);
        o.waterness = vec4<f32>(vec3<f32>(1.0), o.col.w * 3.0);
        return o;
    }
    tc.x = mix(1.0 - tc.x, tc.x, step(my, 0.5));
    var sliding: vec4<f32>;
    sliding = vec4<f32>(vec3<f32>(1.0), nm.w * edge * w.draw1.y);
    {
        let s = dot(vec3<f32>(0.3, 0.59, 0.11), slide_spec_col);
        sliding = vec4<f32>(sliding.xyz + s, sliding.w + w.draw4.y * s * edge * w.draw1.y);
    }
    var final_ = sliding;
    let fall = f(is_falling(v.params));
    if fall > 0.0 {
        var sv = vec4<f32>(vec3<f32>(1.0), sprite.w * edge * w.draw1.x);
        {
            let bump = fall_n.xy * 2.0 - 1.0;
            var bn = normal + bump.x * tangent + bump.y * binormal;
            bn.y *= 0.025;
            let r = reflect(view_vec, bn);
            let fs = foo(r, w.draw5.x) * sprite.z;
            sv = vec4<f32>(sv.xyz + fs, sv.w);
            var added = w.draw4.w * fs;
            added *= edge * w.draw1.x;
            added *= distance(w.eye.xyz, v.world) * 0.5;
            sv.w += added;
        }
        let tsm = w.time.x - v.params.z;
        let la = saturate((tsm / w.draw1.w) * my);
        final_ = mix(sliding, sv, vec4<f32>(la));
        let up = saturate(tsm * 1.43);
        let down = saturate((2.0 - tsm) * 0.5);
        final_.w *= 1.0 + min(down, up) * 0.5 * fall;
    }
    final_.w *= ic.w;
    final_ = vec4<f32>(final_.xyz * GLOBAL_COLOR_SCALE, final_.w);
    o.col = final_;
    o.waterness = vec4<f32>(vec3<f32>(mix(0.05, 1.0, fall)), o.col.w * 4.0);
    return o;
}
