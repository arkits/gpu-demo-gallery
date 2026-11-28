// The waterfalls: ParticleWaterIncludes.gsh, ParticleWaterUpdateInclude.xsh
// (update and spawning, as a compute pass whose outputs keep the stream-out
// order through a prefix sum), the add/auto/load emitter shaders, the wetness
// passes, the wiggly sprite texture and the sprites (ParticleWaterVSMakeSprite,
// ParticleWaterPSAnimTexture). Uses common.wgsl.

const PI: f32 = 3.14159265358979;
const MAX_EMITTED: u32 = 11u;
const MAX_NEW_EMITTERS: u32 = 46u;
const T_UNINIT: f32 = 0.0;
const T_EMITTER: f32 = 1.0;
const T_FALLING: f32 = 2.0;
const T_SLIDING: f32 = 3.0;
const T_MIST_SMALL: f32 = 4.0;
const T_MIST_BIG: f32 = 5.0;

struct Particle {
    pos: vec4<f32>,
    vel: vec4<f32>,
    params: vec4<f32>,
}

struct WaterCB {
    // emitterStreamRandomness, emitterSprayRandomness, emitRate, emitScale
    emitter: vec4<f32>,
    // EmitterLifetime, avgWaterLifetime, avgBigMistLifetime, avgSmallMistLifetime
    life: vec4<f32>,
    // lifetimeRandomSpread
    life2: vec4<f32>,
    // particleSpeedMultiplier, gravityForce, airResistanceAmt, particleMass
    move0: vec4<f32>,
    // particleSlidingRandomness, particleFallingRandomness, mistDriftMultiplier, particleBounceRandomness
    move1: vec4<f32>,
    // particleBounceDampening, collisionMistVelocityThreshold, collisionMistChance, fallingMistChance
    move2: vec4<f32>,
    // particleStreakWidth, particleStreakLength, particleSlidingWidth, particleSlidingLength
    draw0: vec4<f32>,
    // fallingWaterOpacity, slidingWaterOpacity, waterFadeOutSpeed, slidingFallingTransitionTime
    draw1: vec4<f32>,
    // smallMistOpacity, bigMistOpacity, bigMistSize, smallMistSize
    draw2: vec4<f32>,
    // mistGrowthRate, smallMistFadeInSpeed, bigMistFadeInSpeed, smallMistFadeOutSpeed
    draw3: vec4<f32>,
    // bigMistFadeOutSpeed, slidingBumpAmt, slidingBumpExp, fallingBumpAmt
    draw4: vec4<f32>,
    // fallingBumpExp
    draw5: vec4<f32>,
    // appUpdatedPerFrameCB.time: animated time, real time, step, 0
    time: vec4<f32>,
    // .x randomSeed, .y particles in, .z 1 to add a clicked emitter, .w 1 for an auto emitter
    frame: vec4<f32>,
    click_dir: vec4<f32>,
    click_origin: vec4<f32>,
    // .xy startXZ; .z capacity; .w emitters to load
    start_xz: vec4<f32>,
    view_proj: mat4x4<f32>,
    view: mat4x4<f32>,
    eye: vec4<f32>,
}

@group(0) @binding(0) var<uniform> rock: RockCB;
@group(0) @binding(1) var<uniform> w: WaterCB;

var<private> rseed: f32;

fn seed_rng(s: f32) {
    rseed *= fract(PI * s);
    if rseed == 0.0 {
        rseed = fract(w.time.x);
    }
}

fn urand() -> f32 {
    rseed = (((7271.2651132 * (rseed + 0.12345678945687)) % 671.0) + 1.0) / 671.0;
    return rseed;
}

fn rand_neg1to1() -> f32 {
    return 2.0 * urand() - 1.0;
}

fn random_direction() -> vec3<f32> {
    let x = rand_neg1to1();
    let y = rand_neg1to1();
    let z = rand_neg1to1();
    return normalize(vec3<f32>(x, y, z));
}

fn my_random_direction(n: f32) -> vec3<f32> {
    return normalize(vec3<f32>(fract(n * 324.406566430), fract(n * 335.58764024), fract(n * 313.65497627)) * 2.0 - 1.0);
}

fn is_emitter(p: vec4<f32>) -> bool { return p.w < 1.5; }
fn is_water(p: vec4<f32>) -> bool { return p.w > 1.5 && p.w < 3.5; }
fn is_mist(p: vec4<f32>) -> bool { return p.w > 3.5; }
fn is_falling(p: vec4<f32>) -> bool { return p.w > 1.5 && p.w < 2.5; }
fn is_sliding(p: vec4<f32>) -> bool { return p.w > 2.5 && p.w < 3.5; }
fn is_big_mist(p: vec4<f32>) -> bool { return p.w > 4.5; }
fn f(b: bool) -> f32 { return select(0.0, 1.0, b); }

fn age_of(p: vec4<f32>) -> f32 { return w.time.x - p.x; }
fn life_left(p: vec4<f32>) -> f32 { return p.y - w.time.x; }
fn since_mode_change(p: vec4<f32>) -> f32 { return w.time.x - p.z; }

fn water_death(p: vec4<f32>, r: f32) -> vec4<f32> {
    let lo = 1.0 - w.life2.x;
    let hi = 1.0 + w.life2.x;
    let life = mix(w.life.y * lo, w.life.y * hi, r);
    return vec4<f32>(p.x, p.x + life, p.z, p.w);
}

fn in_box(c: vec3<f32>, lo: vec3<f32>, hi: vec3<f32>) -> bool {
    return c.x > lo.x && c.x < hi.x && c.y > lo.y && c.y < hi.y && c.z > lo.z && c.z < hi.z;
}

fn top() -> f32 { return rock.look_at.y + 3.0; }
fn bottom() -> f32 { return rock.look_at.y - 3.0; }
const EDGE: f32 = 1.01;

// --- compute: update and spawn -------------------------------------------------

@group(0) @binding(2) var<storage, read> src: array<Particle>;
// How many particles `src` holds (its [count, 1, 0, 0, vertices, 1, 0, 0]).
@group(0) @binding(14) var<storage, read> src_count: array<u32>;
@group(0) @binding(3) var<storage, read_write> temp: array<Particle>;
@group(0) @binding(4) var<storage, read_write> counts: array<u32>;
@group(0) @binding(5) var field_tex: texture_3d<f32>;
@group(0) @binding(6) var ambo_tex: texture_3d<f32>;
@group(0) @binding(7) var linear_repeat: sampler;
@group(0) @binding(8) var floater_tex: texture_3d<f32>;
@group(0) @binding(9) var near_cxy_wz: sampler;

fn height(c: vec3<f32>) -> f32 {
    let uvw = ws_to_uvw(rock, c);
    return -textureSampleLevel(field_tex, linear_repeat, uvw, 0.0).x;
}

fn gradient(c: vec3<f32>) -> vec3<f32> {
    let uvw = ws_to_uvw(rock, c);
    let g = textureSampleLevel(ambo_tex, linear_repeat, uvw, 0.0).xyz * 2.0 - 1.0;
    return normalize(-g);
}

fn snap(p0: vec3<f32>) -> vec3<f32> {
    var pos = p0;
    let tiny = rock.ws_voxel_size.x / 4.0;
    for (var i = 3; i > 0; i--) {
        let d = normalize(gradient(pos));
        let fw = pos + tiny * d;
        let bw = pos - tiny * d;
        let fh = height(fw);
        let bh = height(bw);
        var t = bh / (bh - fh);
        t = clamp(t, -1.0, 2.0);
        pos = mix(bw, fw, vec3<f32>(t));
    }
    return pos;
}

fn apply_forces(v: vec3<f32>, forces: vec3<f32>) -> vec3<f32> {
    return v + forces / w.move0.w * w.time.z;
}

fn move_particle(pos: vec3<f32>, v: vec3<f32>, r: f32) -> vec3<f32> {
    return pos + v * w.time.z * w.move0.x * (0.45 + 0.55 * r);
}

fn air_resistance(v: vec3<f32>, p: Particle) -> vec3<f32> {
    let mist_drag = f(is_mist(p.params)) * 1.0 * p.vel.w;
    let cd = w.move0.z * (1.0 + mist_drag);
    let l = length(v);
    return cd * 1.0 * (l * l * normalize(v)) * 1.0;
}

fn becomes_mist(p: Particle, chance: f32) -> bool {
    let d = abs(p.vel.w - urand());
    return is_water(p.params) && d < chance;
}

fn put(i: u32, k: u32, p: Particle) {
    temp[i * MAX_EMITTED + k] = p;
}

@compute @workgroup_size(64)
fn cs_update(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    let n = src_count[0];
    if i >= n {
        return;
    }
    let inp = src[i];
    rseed = w.frame.x;
    let my = inp.vel.w;
    seed_rng(my * w.time.x * ((1.0 + f32(i % 100u)) * 0.01));
    var p = inp;
    var life = life_left(p.params);
    var out = 0u;
    if is_emitter(p.params) {
        let age = age_of(p.params);
        if life > 0.0 {
            put(i, out, p);
            out++;
        }
        let pulse = 1.0 + 0.25 * (sin(7.51 * w.time.x * my) + sin(4.21 * w.time.x * my + 0.3) + sin(2.23 * w.time.x * my + 0.67));
        var count = i32(min(f32(MAX_EMITTED), p.pos.w * w.time.z * pulse * w.emitter.w));
        count = i32(f32(count) * saturate(age * 0.5));
        count = i32(f32(count) * saturate(life * 0.2));
        var np: Particle;
        np.params = vec4<f32>(w.time.x, 0.0, w.time.x, T_SLIDING);
        for (var k = 0; k < count; k++) {
            np.pos = vec4<f32>(p.pos.xyz, 1.0);
            let v = (p.vel.xyz + random_direction() * w.emitter.y) * (pulse * pulse);
            np.vel = vec4<f32>(v, urand());
            np.params = water_death(np.params, urand());
            if out < MAX_EMITTED {
                put(i, out, np);
                out++;
            }
        }
    } else {
        if w.time.z > 0.0 {
            var forces = vec3<f32>(0.0);
            let old_pos = inp.pos.xyz;
            let old_vel = inp.vel.xyz;
            let lo = vec3<f32>(-EDGE, bottom(), -EDGE);
            let hi = vec3<f32>(EDGE, top(), EDGE);
            if is_sliding(p.params) {
                if in_box(old_pos, lo, hi) {
                    let n = gradient(old_pos);
                    var sg = vec3<f32>(0.0, w.move0.y, 0.0) - n * -n.y;
                    let sgd = normalize(sg);
                    let sgl = length(sg);
                    sg = sgd * mix(abs(w.move0.y), sgl, 0.25);
                    var friction = (-old_vel) * 3.0;
                    friction *= 0.5 + my;
                    forces += sg;
                    forces += friction;
                    forces += my_random_direction(my) * w.move1.x;
                    let nv = apply_forces(old_vel, forces);
                    p.vel = vec4<f32>(nv, p.vel.w);
                    p.pos = vec4<f32>(move_particle(old_pos, nv, my), p.pos.w);
                    let speed = length(nv);
                    let snapped = snap(p.pos.xyz);
                    let under = 0.25 + 1.5 * urand();
                    let falling = normalize(nv).y < -0.97 && height(move_particle(p.pos.xyz, nv, my)) > 0.0;
                    if !falling && length(snapped - p.pos.xyz) / w.time.z < speed / 2.0 && gradient(snapped).y < under / speed {
                        p.pos = vec4<f32>(snapped, p.pos.w);
                        p.vel = vec4<f32>(normalize(snapped - old_pos) * length(nv), p.vel.w);
                    } else {
                        p.params = vec4<f32>(p.params.x, p.params.y, w.time.x, T_FALLING);
                    }
                } else {
                    p.params = vec4<f32>(p.params.x, p.params.y, w.time.x, T_FALLING);
                }
            } else {
                let mist = f(is_mist(p.params));
                forces += vec3<f32>(0.0, mix(w.move0.y, w.move0.y * 0.01, mist), 0.0);
                forces -= air_resistance(old_vel, p);
                forces += my_random_direction(my) * w.move1.y * mix(1.0, w.move1.z, mist);
                let nv = apply_forces(old_vel, forces);
                let npos = move_particle(old_pos, nv, my);
                if in_box(old_pos, lo, hi) {
                    let oh = height(old_pos);
                    let nh = height(npos);
                    let ng = gradient(npos);
                    if nh <= 0.0 {
                        if dot(nv, ng) <= 0.0 {
                            p.vel = vec4<f32>(nv, p.vel.w);
                            p.pos = vec4<f32>(npos, p.pos.w);
                        } else {
                            let t = nh / (nh - oh);
                            let cpos = snap(mix(npos, old_pos, vec3<f32>(t)));
                            let sn = gradient(cpos);
                            let refl = reflect(nv, sn);
                            let speed = length(nv);
                            var sv = nv - sn * dot(normalize(vec3<f32>(0.0, 1.0, 0.0) * nv), sn) * speed;
                            sv = normalize(sv) * mix(speed, length(sv), 0.5);
                            if is_water(p.params) {
                                p.pos = vec4<f32>(move_particle(cpos, t * sv, my), p.pos.w);
                                p.params.z = w.time.x;
                                var chance = w.move2.z;
                                chance *= saturate(age_of(p.params) * 0.33);
                                chance *= saturate(w.move2.y * length(p.vel.xyz));
                                if becomes_mist(p, chance) {
                                    p.params.w = T_MIST_SMALL;
                                    var mv = random_direction() * speed;
                                    if dot(mv, sn) < 0.0 {
                                        mv *= -1.0;
                                    }
                                    mv.y *= 0.75;
                                    p.vel = vec4<f32>(mv, p.vel.w);
                                    p.params.x = w.time.x;
                                    let op = saturate(life * w.draw1.z);
                                    life = op * w.life.w;
                                    p.params.y = w.time.x + life;
                                } else {
                                    p.vel = vec4<f32>(sv * w.move2.x, p.vel.w);
                                    p.params.w = T_SLIDING;
                                }
                            } else {
                                p.vel = vec4<f32>(refl, p.vel.w);
                                p.pos = vec4<f32>(move_particle(cpos, t * refl, my), p.pos.w);
                            }
                        }
                    } else {
                        p.vel = vec4<f32>(nv, p.vel.w);
                        p.pos = vec4<f32>(npos, p.pos.w);
                        let chance = w.move2.w * w.time.z * since_mode_change(p.params);
                        if becomes_mist(p, chance) {
                            p.params.w = T_MIST_BIG;
                            p.params.x = w.time.x;
                            let op = saturate(life * w.draw1.z);
                            life = op * w.life.z;
                            p.params.y = w.time.x + life;
                        }
                    }
                } else {
                    p.vel = vec4<f32>(nv, p.vel.w);
                    p.pos = vec4<f32>(npos, p.pos.w);
                }
            }
        }
        let box_lo = vec3<f32>(-3.0, bottom(), -3.0);
        let box_hi = vec3<f32>(3.0, top(), 3.0);
        if life > 0.0 && in_box(p.pos.xyz, box_lo, box_hi) {
            put(i, out, p);
            out++;
        }
    }
    counts[i] = out;
}

fn in_column(c: vec3<f32>) -> bool {
    let uvw = ws_to_uvw(rock, c);
    return uvw.x > 0.0 && uvw.x < 1.0 && uvw.y > 0.0 && uvw.y < 1.0;
}

fn floater_ok(pos: vec3<f32>) -> bool {
    var u = ws_to_uvw(rock, pos);
    u = vec3<f32>(u.xy * ((rock.voxel_dim.x - 1.0) / rock.voxel_dim.x) + 0.5 * rock.inv_voxel_dim_m1.xz, u.z + 0.5 * rock.inv_voxel_dim.y);
    var v = textureSampleLevel(floater_tex, near_cxy_wz, u, 0.0).x;
    v = saturate((v - 0.9) * 99999.0);
    return v > 0.5;
}

fn intersect(start: vec3<f32>, dir: vec3<f32>, floaters: bool) -> vec4<f32> {
    let step = 0.01;
    var t = 0.0;
    var pos = start;
    let dest = start + length(start.xz) * dir * 2.0;
    while t < 100.0 && !in_column(pos) {
        t += step;
        pos = mix(start, dest, vec3<f32>(t));
    }
    let edge = pos;
    t = 0.0;
    var keep = in_column(pos);
    var hit = false;
    while keep {
        if t > 5.0 || !in_column(pos) {
            hit = false;
            keep = false;
        } else if height(pos) <= 0.0 {
            if !floaters || floater_ok(pos) {
                keep = false;
                hit = true;
            }
        }
        if hit {
            t -= step;
        } else {
            t += step;
        }
        if keep || hit {
            pos = mix(edge, dest, vec3<f32>(t));
        }
    }
    return vec4<f32>(pos, f(hit));
}

// New emitters go after the particles' slots.
fn emit_base(slot: u32) -> u32 {
    let n = src_count[0];
    return u32(w.start_xz.z) * MAX_EMITTED + (slot - n) * MAX_NEW_EMITTERS;
}

// Emitters from a click (addEmitterShape) or the autopilot (autoEmitterShape),
// written after the updated particles: slot n (add) and n + 1 (auto).
fn plant(slot: u32, at: vec3<f32>) {
    let fudge = 2.0;
    var needed = ceil((w.emitter.z * min(w.time.z, 0.05) * fudge) / f32(MAX_EMITTED));
    needed = min(f32(MAX_NEW_EMITTERS), needed);
    var e: Particle;
    e.pos.w = w.emitter.z / needed;
    e.params = vec4<f32>(w.time.x, w.time.x + w.life.x, 30.0, T_EMITTER);
    var out = 0u;
    for (var i = i32(needed); i > 0; i--) {
        var pos = at + vec3<f32>(rand_neg1to1(), 0.0, rand_neg1to1()) * 0.002;
        pos = snap(pos);
        pos -= 0.01 * gradient(pos);
        e.pos = vec4<f32>(pos, e.pos.w);
        let rx = rand_neg1to1() * w.emitter.x;
        let rz = rand_neg1to1() * w.emitter.x;
        e.vel = vec4<f32>(rx, 0.0, rz, urand());
        if height(e.pos.xyz) > 0.0 && out < MAX_NEW_EMITTERS {
            temp[emit_base(slot) + out] = e;
            out++;
        }
    }
    counts[slot] = out;
}

@compute @workgroup_size(1)
fn cs_emit() {
    let n = src_count[0];
    counts[n] = 0u;
    counts[n + 1u] = 0u;
    if w.time.z <= 0.0 {
        return;
    }
    if w.frame.z > 0.5 {
        rseed = w.frame.x;
        seed_rng(4.5732 * fract(w.time.x * 279.31));
        let hit = intersect(w.click_origin.xyz, w.click_dir.xyz, false);
        if hit.w > 0.5 {
            plant(n, hit.xyz);
        }
    }
    if w.frame.w > 0.5 {
        rseed = w.frame.x;
        seed_rng(4.5732 * fract(w.time.x * 279.31));
        var valid = false;
        var first_dir = vec3<f32>(0.0);
        var first_hit = vec4<f32>(0.0);
        var plant_at = vec4<f32>(0.0);
        var finished = false;
        var total = 50;
        while total > 0 && !finished {
            var first = 10;
            while first > 0 && !valid {
                let rd = random_direction();
                let start = vec3<f32>(w.start_xz.x, rock.look_at.y + 0.5, w.start_xz.y) + urand() * rd * 2.0;
                first_dir = rock.look_at.xyz - vec3<f32>(0.0, 2.5, 0.0) - start;
                first_hit = intersect(start, first_dir, true);
                valid = first_hit.w > 0.5;
                first -= 1;
            }
            valid = false;
            var second = 3;
            while first > 0 && second > 0 && !valid {
                let bdir = mix(vec3<f32>(0.0, 1.0, 0.0), normalize(reflect(first_dir, gradient(first_hit.xyz))), vec3<f32>(0.5));
                let bstart = first_hit.xyz + random_direction() * 0.05;
                plant_at = intersect(bstart, bdir, true);
                valid = plant_at.w > 0.5;
                if length(plant_at.xz) > 0.7 {
                    valid = false;
                }
                if plant_at.y > rock.look_at.y - 0.5 {
                    valid = false;
                }
                second -= 1;
            }
            if second > 0 {
                finished = true;
            }
            total -= 1;
        }
        if total > 0 {
            plant(n + 1u, plant_at.xyz);
        }
    }
}

// Exclusive prefix sum of counts[0..n+2] into offsets; total at offsets[n+2].
@group(0) @binding(10) var<storage, read_write> offsets: array<u32>;
var<workgroup> partial: array<u32, 256>;

@compute @workgroup_size(256)
fn cs_scan(@builtin(local_invocation_index) li: u32) {
    let n = src_count[0] + 2u;
    let per = (n + 255u) / 256u;
    let begin = li * per;
    var sum = 0u;
    for (var k = 0u; k < per; k++) {
        let i = begin + k;
        if i < n {
            sum += counts[i];
        }
    }
    partial[li] = sum;
    workgroupBarrier();
    if li == 0u {
        var acc = 0u;
        for (var k = 0u; k < 256u; k++) {
            let v = partial[k];
            partial[k] = acc;
            acc += v;
        }
    }
    workgroupBarrier();
    var acc = partial[li];
    for (var k = 0u; k < per; k++) {
        let i = begin + k;
        if i < n {
            offsets[i] = acc;
            acc += counts[i];
        }
    }
    if li == 255u {
        offsets[n] = acc;
    }
}

@group(0) @binding(11) var<storage, read_write> dst: array<Particle>;
@group(0) @binding(12) var<storage, read_write> dst_count: array<u32>;

@compute @workgroup_size(64)
fn cs_scatter(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    let n = src_count[0];
    let cap = u32(w.start_xz.z);
    if i == 0u {
        let c = min(offsets[n + 2u], cap);
        dst_count[0] = c;
        dst_count[1] = 1u;
        dst_count[4] = c * 6u;
        dst_count[5] = 1u;
        dst_count[6] = 0u;
        dst_count[7] = 0u;
    }
    if i >= n + 2u {
        return;
    }
    let base = offsets[i];
    for (var k = 0u; k < counts[i]; k++) {
        let o = base + k;
        if o < cap {
            if i < n {
                dst[o] = temp[i * MAX_EMITTED + k];
            } else {
                dst[o] = temp[emit_base(i) + k];
            }
        }
    }
}

// --- wetness ---------------------------------------------------------------------

@group(0) @binding(13) var<storage, read_write> wet: array<atomic<u32>>;

fn wet_dims() -> vec3<i32> {
    return vec3<i32>(i32(rock.voxel_dim.x) / 2, i32(rock.voxel_dim.z) / 2, i32(rock.voxel_dim.y) / 2);
}

// ParticleWaterPSAgeWetness: a texel dries by one step at random; the seed
// uses the pixel's x and depth 0.5, so whole columns dry together.
@compute @workgroup_size(64)
fn cs_age(@builtin(global_invocation_id) gid: vec3<u32>) {
    let d = wet_dims();
    let total = u32(d.x * d.y * d.z);
    let i = gid.x;
    if i >= total {
        return;
    }
    let x = i32(i) % d.x;
    rseed = w.frame.x;
    seed_rng(15.123 * (f32(x) + 0.5) * 0.5 * w.time.x);
    let dry = step(urand(), 3.5 * w.time.z * 3.0);
    if dry > 0.0 {
        let v = atomicLoad(&wet[i]);
        if v > 0u {
            atomicStore(&wet[i], v - 1u);
        }
    }
}

// ParticleWaterGSUpdateWetness: each particle wets the texel under it (or a
// neighbour), one step of an 8-bit texture, saturating.
@compute @workgroup_size(64)
fn cs_wet(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    let n = dst_count[0];
    if i >= n {
        return;
    }
    let d = wet_dims();
    let p = dst[i].pos;
    var uv = p.xz;
    let depth_slices = rock.voxel_dim.y / 2.0;
    var rt = i32(u32(fract(p.y * rock.uvw_to_ws_y.y + rock.inv_voxel_dim.y) * (depth_slices - 1.0)));
    let spread = 1.53;
    let k = f32(i % 100u);
    rt += i32(round(sin(k * w.time.x * 10.0) * spread));
    uv.x += round(sin(k * w.time.x * 23.0) * spread) * rock.ws_voxel_size.x;
    uv.y += round(sin(k * w.time.x * 17.0) * spread) * rock.ws_voxel_size.x;
    // Clip space x and -y: texel column from x, row from z.
    let px = (uv.x * 0.5 + 0.5) * f32(d.x);
    let py = (uv.y * 0.5 + 0.5) * f32(d.y);
    if px < 0.0 || py < 0.0 || px >= f32(d.x) || py >= f32(d.y) || rt < 0 || rt >= d.z {
        return;
    }
    let idx = (rt * d.y + i32(py)) * d.x + i32(px);
    var old = atomicLoad(&wet[idx]);
    loop {
        if old >= 255u {
            break;
        }
        let r = atomicCompareExchangeWeak(&wet[idx], old, old + 1u);
        if r.exchanged {
            break;
        }
        old = r.old_value;
    }
}
