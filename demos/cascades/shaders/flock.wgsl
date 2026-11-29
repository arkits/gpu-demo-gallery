// flockEmitter.gsh and flockUpdate.gsh (with flockIncludes.xsh) as compute:
// one particle per invocation, eleven floats each as stream-out wrote them
// (position 4, velocity 3, params 4). Prefixed by common.wgsl.

struct Flock {
    particle_speed_multiplier: f32,
    long_term_goal_strength: f32,
    flocking_look_ahead_distance: f32,
    flocking_awareness: f32,
    long_term_goal1: vec4<f32>,
    long_term_goal2: vec4<f32>,
    // .xyz wsLookAt_of_non_bug_cam, .w bugCamEnabled.
    look: vec4<f32>,
    min_flocking_velocity: f32,
    max_flocking_velocity: f32,
    emitter_spray_randomness: f32,
    random_seed: f32,
    time: vec4<f32>,
    // .x particles to update.
    count: vec4<u32>,
}

@group(0) @binding(0) var<uniform> rock: RockCB;
@group(0) @binding(1) var<uniform> f: Flock;
@group(0) @binding(2) var<storage, read_write> p: array<f32>;
@group(0) @binding(3) var rock_volume: texture_3d<f32>;
@group(0) @binding(4) var linear_repeat: sampler;

const NUM_DIRECTION_TESTS: i32 = 100;

var<private> seed: f32;

fn urand() -> f32 {
    seed = fract(seed * 31.4159265358979);
    return seed;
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

fn is_in_rock_box(c: vec3<f32>) -> bool {
    let top = rock.look_at.y + 3.0;
    let bottom = rock.look_at.y - 3.0;
    return c.x > -1.0 && c.x < 1.0 && c.y > bottom && c.y < top && c.z > -1.0 && c.z < 1.0;
}

fn lookup_in_rock_volume(c: vec3<f32>) -> f32 {
    let uvw = ws_to_uvw(rock, c);
    if is_in_rock_box(c) {
        return textureSampleLevel(rock_volume, linear_repeat, uvw, 0.0).x;
    }
    return -1.0;
}

fn suitability(pos: vec3<f32>) -> f32 {
    var s = 1.0;
    let rock_value = lookup_in_rock_volume(pos);
    s -= clamp(rock_value * 100.0, -2.0, 1.0);
    return s;
}

fn long_term_goal(pos: vec3<f32>, my_rand: f32, id: f32) -> vec3<f32> {
    let vertical_offset_amt = 0.2;
    let d1 = distance(pos, f.long_term_goal1.xyz);
    let d2 = distance(pos, f.long_term_goal2.xyz);
    var goal = mix(f.long_term_goal1.xyz, f.long_term_goal2.xyz, saturate((d1 - d2) * 50000.0));
    goal.y += saturate(id) * sin(my_rand * f.time.x * 0.35) * vertical_offset_amt;
    goal = mix(goal, vec3<f32>(0.0, f.look.y, 0.0), 0.5 * f.look.w);
    return goal;
}

fn put(i: u32, pos: vec4<f32>, vel: vec3<f32>, params: vec4<f32>) {
    let b = i * 11u;
    p[b] = pos.x;
    p[b + 1u] = pos.y;
    p[b + 2u] = pos.z;
    p[b + 3u] = pos.w;
    p[b + 4u] = vel.x;
    p[b + 5u] = vel.y;
    p[b + 6u] = vel.z;
    p[b + 7u] = params.x;
    p[b + 8u] = params.y;
    p[b + 9u] = params.z;
    p[b + 10u] = params.w;
}

@compute @workgroup_size(64)
fn cs_emit(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x;
    if id >= 50u {
        return;
    }
    seed = fract(f.time.x) * (1.0 + f32(id % 100u)) / 101.0;
    let pos = vec4<f32>(rock.look_at.xyz, 1.0);
    let vel = random_direction() * f.emitter_spray_randomness;
    let params = vec4<f32>(urand(), 0.0, 0.0, 0.0);
    put(id, pos, vel, params);
}

@compute @workgroup_size(64)
fn cs_update(@builtin(global_invocation_id) g: vec3<u32>) {
    let id = g.x;
    if id >= f.count.x {
        return;
    }
    seed = fract(f.time.x) * (1.0 + f32(id % 99u)) / 100.0;
    let b = id * 11u;
    let params = vec4<f32>(p[b + 7u], p[b + 8u], p[b + 9u], p[b + 10u]);
    var old_pos = vec3<f32>(p[b], p[b + 1u], p[b + 2u]);
    let old_vel = vec3<f32>(p[b + 4u], p[b + 5u], p[b + 6u]);
    // Jump halfway to the viewing height when far from it.
    if abs(old_pos.y - f.look.y) > 4.0 {
        old_pos.y = mix(old_pos.y, f.look.y, 0.5);
    }
    var tests = vec3<f32>(0.0);
    for (var i = 0; i < NUM_DIRECTION_TESTS; i++) {
        let x = rand_neg1to1();
        let y = rand_neg1to1();
        let z = rand_neg1to1();
        var dir = old_vel + vec3<f32>(x, y, z) * length(old_vel);
        dir *= f.flocking_look_ahead_distance;
        let s = suitability(old_pos + dir * f.time.z * f.particle_speed_multiplier);
        tests += dir * s;
    }
    tests /= f32(NUM_DIRECTION_TESTS);
    var wanna = tests;
    let goal_dir = normalize(long_term_goal(old_pos, params.x, f32(id)) - old_pos);
    wanna += goal_dir * f.long_term_goal_strength * (sin(f.time.x * params.x) * 0.15 + 0.9);
    let forces = wanna * f.flocking_awareness;
    var vel = old_vel + forces * f.time.z;
    let speed = clamp(length(vel), f.min_flocking_velocity, f.max_flocking_velocity);
    vel = speed * normalize(vel);
    let pos = old_pos + vel * f.time.z * f.particle_speed_multiplier * (0.7 + 0.3 * params.x);
    put(id, vec4<f32>(pos, 1.0), vel, params);
}
