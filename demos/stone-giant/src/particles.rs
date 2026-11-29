//! Particle effects: BitSquid's data-driven particle VM.
//!
//! An effect is (duration, clouds). A cloud holds its particles as channels in
//! structure-of-arrays form (each op names a channel by its byte offset within
//! one particle), an emitter matrix, and three op lists: initializers (run on
//! spawned particles, 0x4ac9c0), simulators (every frame, 0x4af5e0) and vertex
//! writers (build the billboard vertices, 0x4aa790). Spawning goes through
//! events that the system applies after simulating (0x479280).

use std::rc::Rc;

use glam::{Mat4, Vec3, Vec4};

use crate::res::reader::Rd;

#[derive(Clone, Debug)]
pub struct Op {
    pub kind: u32,
    pub w: Vec<u32>,
}

impl Op {
    fn u(&self, i: usize) -> u32 {
        self.w.get(i).copied().unwrap_or(0)
    }
    fn f(&self, i: usize) -> f32 {
        f32::from_bits(self.u(i))
    }
    fn curve(&self, at: usize) -> Curve<'_> {
        Curve(&self.w[at.min(self.w.len())..])
    }
}

/// 10 key times then 10 values (0x4c0100); unused keys are at 10000.
struct Curve<'a>(&'a [u32]);

impl Curve<'_> {
    fn t(&self, i: usize) -> f32 {
        f32::from_bits(self.0.get(i).copied().unwrap_or(0x461c_4000))
    }
    fn v(&self, i: usize) -> f32 {
        f32::from_bits(self.0.get(10 + i).copied().unwrap_or(0))
    }
    fn at(&self, x: f32) -> f32 {
        let mut i = 0;
        while i < 9 && self.t(i + 1) <= x && x != self.t(i + 1) {
            i += 1;
        }
        let (t0, t1) = (self.t(i), self.t(i + 1));
        if t0 == t1 {
            return self.v(i);
        }
        let s = (x - t0) / (t1 - t0);
        self.v(i + 1) * s + self.v(i) * (1.0 - s)
    }
    /// 10 times then 10 vec3 values (0x4c0170).
    fn at3(&self, x: f32) -> Vec3 {
        let mut i = 0;
        while i < 9 && self.t(i + 1) <= x && x != self.t(i + 1) {
            i += 1;
        }
        let v = |k: usize| {
            let g = |j: usize| f32::from_bits(self.0.get(10 + 3 * k + j).copied().unwrap_or(0));
            Vec3::new(g(0), g(1), g(2))
        };
        let (t0, t1) = (self.t(i), self.t(i + 1));
        if t0 == t1 {
            return v(i);
        }
        let s = (x - t0) / (t1 - t0);
        v(i) * (1.0 - s) + v(i + 1) * s
    }
}

/// Words per op, including the kind.
fn init_len(k: u32) -> usize {
    [3, 4, 6, 4, 8, 4, 2].get(k as usize).copied().unwrap_or(2)
}
fn sim_len(k: u32) -> usize {
    [3, 3, 0x1a, 5, 6, 0x19, 6, 7, 7, 0x25, 8, 0x17, 0x16, 7, 8]
        .get(k as usize)
        .copied()
        .unwrap_or(2)
}
fn writer_len(k: u32) -> usize {
    [3, 4, 3, 0x1b, 0x42, 3, 3, 3, 7, 2, 7]
        .get(k as usize)
        .copied()
        .unwrap_or(2)
}
/// State bytes a simulator keeps (493f60's state pointer).
fn sim_state(k: u32) -> usize {
    match k {
        8 => 4,
        9 | 11 | 12 => 8,
        13 => 4,
        _ => 0,
    }
}

#[derive(Clone, Debug)]
pub struct Visualizer {
    pub material: u32,
    pub sort: bool,
    /// (component, type, set): position 0, color 5, texcoord 4; types 0 float,
    /// 1 float2, 2 float3, 3 float4, 4 ubyte4. Offsets are sequential.
    pub channels: Vec<(u32, u32, u32)>,
    pub stride: u32,
    pub writers: Vec<Op>,
}

#[derive(Clone, Debug)]
pub struct CloudRes {
    pub capacity: u32,
    pub sizes: Vec<u32>,
    pub bytes: u32,
    pub matrix: Mat4,
    pub inits: Vec<Op>,
    pub sims: Vec<Op>,
    pub vis: Option<Visualizer>,
}

#[derive(Clone, Debug)]
pub struct Effect {
    pub duration: f32,
    pub clouds: Vec<CloudRes>,
}

fn ops(d: &[u8], at: usize, n: u32, len: fn(u32) -> usize) -> Vec<Op> {
    let mut r = Rd::at(d, at);
    (0..n)
        .map(|_| {
            let kind = r.u32();
            let w = (1..len(kind)).map(|_| r.u32()).collect();
            Op { kind, w }
        })
        .collect()
}

pub fn parse(d: &[u8]) -> Option<Effect> {
    let mut r = Rd::new(d);
    let duration = r.f32();
    let n = r.u32();
    let mut clouds = Vec::new();
    let mut c = 8usize;
    for _ in 0..n {
        let u = |o: usize| Rd::at(d, c + o).u32();
        let capacity = u(0);
        let nch = u(4).min(16);
        let bytes = u(8);
        let sizes = (0..nch as usize)
            .map(|i| d.get(c + 12 + i).copied().unwrap_or(0) as u32)
            .collect();
        let mut m = Rd::at(d, c + 0x1c);
        let matrix = m.mat4();
        let inits = ops(d, c + u(0x60) as usize, u(0x5c), init_len);
        let sims = ops(d, c + u(0x68) as usize, u(0x64), sim_len);
        let vis = (u(0x70) > 0).then(|| {
            let vt = c + u(0x74) as usize;
            let vb = vt + 4;
            let v = |o: usize| Rd::at(d, vb + o).u32();
            let nch = v(0x10).min(16);
            let channels = (0..nch as usize)
                .map(|i| (v(0x14 + 20 * i), v(0x18 + 20 * i), v(0x1c + 20 * i)))
                .collect();
            Visualizer {
                material: v(4),
                sort: d.get(vb + 0xc).copied().unwrap_or(0) != 0,
                channels,
                stride: v(0xdc),
                writers: ops(d, vb + v(0xe4) as usize, v(0xe0), writer_len),
            }
        });
        clouds.push(CloudRes {
            capacity,
            sizes,
            bytes,
            matrix,
            inits,
            sims,
            vis,
        });
        let size = u(0x78) as usize;
        if size == 0 {
            break;
        }
        c += size;
    }
    Some(Effect { duration, clouds })
}

/// The engine's particle random generator (Numerical Recipes LCG).
fn rnd(s: &mut u32) -> f32 {
    *s = s.wrapping_mul(0x19660d).wrapping_add(0x3c6e_f35f);
    *s as f32 * 2.328_306_4e-10
}

struct Cloud {
    res: CloudRes,
    count: u32,
    data: Vec<u8>,
    state: Vec<u32>,
    /// grid_collision: (origin x, origin y, cell, n, heights+normals)
    grid: Option<Grid>,
    /// Billboard vertices written this frame.
    pub vertices: Vec<u8>,
    pub vcount: u32,
}

pub struct Grid {
    pub x0: f32,
    pub y0: f32,
    pub cell: f32,
    pub n: i32,
    /// (height, normal)
    pub cells: Vec<(f32, Vec3)>,
    pub filled: bool,
}

impl Cloud {
    fn off(&self, ch: u32) -> usize {
        (self.res.capacity * ch) as usize
    }
    fn f(&self, ch: u32, i: usize) -> f32 {
        let o = self.off(ch) + i * 4;
        f32::from_le_bytes(self.data[o..o + 4].try_into().unwrap())
    }
    fn set_f(&mut self, ch: u32, i: usize, v: f32) {
        let o = self.off(ch) + i * 4;
        self.data[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn v(&self, ch: u32, i: usize) -> Vec4 {
        let o = self.off(ch) + i * 16;
        let g =
            |k: usize| f32::from_le_bytes(self.data[o + 4 * k..o + 4 * k + 4].try_into().unwrap());
        Vec4::new(g(0), g(1), g(2), g(3))
    }
    fn set_v(&mut self, ch: u32, i: usize, v: Vec4) {
        let o = self.off(ch) + i * 16;
        for k in 0..4 {
            self.data[o + 4 * k..o + 4 * k + 4].copy_from_slice(&v[k].to_le_bytes());
        }
    }
    /// 0x4ac210: swap-remove particle i.
    fn kill(&mut self, i: usize) {
        self.count -= 1;
        let last = self.count as usize;
        let mut base = 0usize;
        for &s in &self.res.sizes {
            let s = s as usize;
            let (a, b) = (base + i * s, base + last * s);
            self.data.copy_within(b..b + s, a);
            base += self.res.capacity as usize * s;
        }
    }
}

/// A spawn event: cloud, position, velocity, count (0x479280).
struct Spawn {
    cloud: u32,
    pos: Vec3,
    vel: Vec3,
    count: u32,
}

/// A playing effect.
pub struct System {
    pub effect: Rc<Effect>,
    pub name: u64,
    pub t: f32,
    /// Pose (BitSquid row-vector memory loaded as glam column-major).
    pub pose: Mat4,
    pub velocity: Vec3,
    pub spawning: bool,
    clouds: Vec<Cloud>,
    rng: u32,
}

pub struct View {
    pub camera_pos: Vec3,
    pub camera_forward: Vec3,
}

impl System {
    pub fn new(effect: Rc<Effect>, name: u64, pose: Mat4, seed: u32) -> System {
        let clouds = effect
            .clouds
            .iter()
            .map(|c| {
                let state = c.sims.iter().map(|s| sim_state(s.kind) / 4).sum::<usize>();
                Cloud {
                    res: c.clone(),
                    count: 0,
                    data: vec![0; (c.capacity * c.bytes) as usize],
                    state: vec![0; state.max(1)],
                    grid: None,
                    vertices: Vec::new(),
                    vcount: 0,
                }
            })
            .collect();
        System {
            effect,
            name,
            t: 0.0,
            pose,
            velocity: Vec3::ZERO,
            spawning: true,
            clouds,
            rng: seed,
        }
    }

    pub fn finished(&self) -> bool {
        self.t >= self.effect.duration && self.clouds.iter().all(|c| c.count == 0)
    }

    pub fn particle_count(&self) -> u32 {
        self.clouds.iter().map(|c| c.count).sum()
    }

    /// The emitter's world matrix for a cloud: cloud matrix, then the pose.
    fn emitter(&self, ci: usize) -> Mat4 {
        self.pose * self.clouds[ci].res.matrix
    }

    /// One update: simulate every cloud, then apply the spawn events.
    pub fn update(&mut self, dt: f32, ground: &dyn Fn(Vec3) -> Option<(f32, Vec3)>) {
        self.t += dt;
        let sys_t = (self.t / self.effect.duration).clamp(0.0, 1.0);
        let mut events = Vec::new();
        for ci in 0..self.clouds.len() {
            let m = self.emitter(ci);
            self.simulate(ci, dt, sys_t, m, &mut events, ground);
        }
        for e in events {
            if !self.spawning {
                continue;
            }
            let ci = e.cloud as usize;
            if ci >= self.clouds.len() {
                continue;
            }
            // The event's position replaces the system pose's translation.
            let mut pose = self.pose;
            pose.w_axis = e.pos.extend(1.0);
            let m = pose * self.clouds[ci].res.matrix;
            self.spawn(ci, m, e.vel, e.count);
        }
    }

    /// 0x493aa0: add `n` particles and run the initializers on them.
    fn spawn(&mut self, ci: usize, m: Mat4, vel: Vec3, n: u32) {
        let c = &mut self.clouds[ci];
        let n = n.min(c.res.capacity - c.count);
        let first = c.count as usize;
        c.count += n;
        let end = c.count as usize;
        let inits = c.res.inits.clone();
        let rng = &mut self.rng;
        for op in &inits {
            let ch = op.u(0);
            match op.kind {
                0 => {
                    let size = op.u(1) as usize;
                    let o = c.off(ch);
                    c.data[o + first * size..o + end * size].fill(0);
                }
                1 => {
                    for i in first..end {
                        let (a, b) = (op.f(1), op.f(2));
                        let v = rnd(rng) * (b - a) + a;
                        c.set_f(ch, i, v);
                    }
                }
                2 => {
                    // velocity_cone: speed in [1,2], theta in [3,4], phi uniform.
                    for i in first..end {
                        let s = rnd(rng) * (op.f(2) - op.f(1)) + op.f(1);
                        let th = op.f(3) + rnd(rng) * (op.f(4) - op.f(3));
                        let r = c_rnd(rng);
                        let phi = r * 1.462_918_1e-9;
                        let l = Vec3::new(
                            phi.cos() * th.sin() * s,
                            phi.sin() * th.sin() * s,
                            th.cos() * s,
                        );
                        let w = m.transform_vector3(l) + vel;
                        c.set_v(ch, i, w.extend(0.0));
                    }
                }
                3 => {
                    // position_sphere: radius in [1,2], theta in [-pi, pi).
                    let centre = m.w_axis.truncate();
                    for i in first..end {
                        let r = rnd(rng) * (op.f(2) - op.f(1)) + op.f(1);
                        let th = c_rnd(rng) * 1.462_918_1e-9 - std::f32::consts::PI;
                        let phi = c_rnd(rng) * 1.462_918_1e-9;
                        let p = centre
                            + Vec3::new(
                                phi.cos() * th.sin() * r,
                                phi.sin() * th.sin() * r,
                                th.cos() * r,
                            );
                        c.set_v(ch, i, p.extend(0.0));
                    }
                }
                4 => {
                    for i in first..end {
                        let x = rnd(rng) * (op.f(4) - op.f(1)) + op.f(1);
                        let y = rnd(rng) * (op.f(5) - op.f(2)) + op.f(2);
                        let z = rnd(rng) * (op.f(6) - op.f(3)) + op.f(3);
                        let p = m.transform_point3(Vec3::new(x, y, z));
                        c.set_v(ch, i, p.extend(0.0));
                    }
                }
                5 => {
                    for i in first..end {
                        let (a, b) = (op.u(1) as i32, op.u(2) as i32);
                        let v =
                            ((b - a + 1) as f64 * c_rnd(rng) as f64 * 2.328_306_436_538_696_3e-10
                                + a as f64)
                                .floor();
                        c.set_f(ch, i, v as f32);
                    }
                }
                6 => {
                    for i in first..end {
                        c.set_v(ch, i, vel.extend(0.0));
                    }
                }
                _ => {}
            }
        }
    }

    fn simulate(
        &mut self,
        ci: usize,
        dt: f32,
        sys_t: f32,
        m: Mat4,
        events: &mut Vec<Spawn>,
        ground: &dyn Fn(Vec3) -> Option<(f32, Vec3)>,
    ) {
        let sys_vel = self.velocity;
        let rng_global = &mut self.rng;
        let c = &mut self.clouds[ci];
        let sims = c.res.sims.clone();
        let mut st = 0usize;
        for op in &sims {
            let words = sim_state(op.kind) / 4;
            let s0 = st;
            st += words;
            match op.kind {
                0 => {
                    // age_age: kill when age passes life.
                    let (age, life) = (op.u(0), op.u(1));
                    let mut i = 0;
                    while i < c.count as usize {
                        let a = c.f(age, i) + dt;
                        c.set_f(age, i, a);
                        if a > c.f(life, i) {
                            c.kill(i);
                        } else {
                            i += 1;
                        }
                    }
                }
                1 => {
                    for i in 0..c.count as usize {
                        let p = c.v(op.u(0), i) + c.v(op.u(1), i) * dt;
                        c.set_v(op.u(0), i, p);
                    }
                }
                2 => {
                    let over_system = op.u(0x18) & 0xff != 0;
                    let k_sys = op.curve(4).at(sys_t);
                    for i in 0..c.count as usize {
                        let k = if over_system {
                            k_sys
                        } else {
                            op.curve(4).at(c.f(op.u(2), i) / c.f(op.u(3), i))
                        };
                        let p = c.v(op.u(0), i) + c.v(op.u(1), i) * (k * dt);
                        c.set_v(op.u(0), i, p);
                    }
                }
                3 => {
                    let a = Vec4::new(op.f(1), op.f(2), op.f(3), 0.0);
                    for i in 0..c.count as usize {
                        let v = c.v(op.u(0), i) + a * dt;
                        c.set_v(op.u(0), i, v);
                    }
                }
                4 => {
                    // advance_frame: frame += fps·dt, looping or clamping at the last.
                    let (first, last, looping, fps) =
                        (op.u(1), op.u(2), op.u(3) & 0xff != 0, op.f(4));
                    for i in 0..c.count as usize {
                        let mut f = c.f(op.u(0), i) + fps * dt;
                        if (f.round_ties_even() as i64 as u32) > last {
                            f = if looping {
                                f - (last - first + 1) as f32
                            } else {
                                last as f32
                            };
                        }
                        c.set_f(op.u(0), i, f);
                    }
                }
                5 => {
                    for i in 0..c.count as usize {
                        let k = op.curve(4).at(c.f(op.u(2), i) / c.f(op.u(3), i));
                        let v = k * c.f(op.u(1), i) * dt + c.f(op.u(0), i);
                        c.set_f(op.u(0), i, v);
                    }
                }
                6 => {
                    // plane_collision at the emitter's height + offset.
                    let z = m.w_axis.z + op.f(2);
                    let (rest, keep) = (op.f(3), 1.0 - op.f(4));
                    for i in 0..c.count as usize {
                        let mut v = c.v(op.u(1), i);
                        if c.v(op.u(0), i).z < z && v.z < 0.0 {
                            v = Vec4::new(keep * v.x, keep * v.y, keep * -(rest * v.z), keep * v.w);
                            c.set_v(op.u(1), i, v);
                        }
                    }
                }
                7 => {
                    // trail_spawn: per particle, `rate` per second into cloud op[3].
                    let acc = op.f(1).round_ties_even() as u32;
                    for i in 0..c.count as usize {
                        let a = op.f(2) * dt + c.f(acc, i);
                        c.set_f(acc, i, a);
                        if a > 1.0 {
                            let n = a.round_ties_even() as u32;
                            let p = c.v(op.u(0), i);
                            events.push(Spawn {
                                cloud: op.u(3),
                                pos: p.truncate(),
                                vel: p.truncate() * op.f(5),
                                count: n,
                            });
                            c.set_f(acc, i, a - n as f32);
                        }
                    }
                }
                9 => {
                    // wind: four noise octaves plus base wind, per-particle jitter.
                    let state_t = f32::from_bits(c.state[s0]);
                    if state_t == 0.0 {
                        *rng_global = rng_global.wrapping_mul(0x19660d).wrapping_add(0x3c6e_f35f);
                        c.state[s0 + 1] = *rng_global;
                    }
                    let t = state_t + dt;
                    c.state[s0] = t.to_bits();
                    let seed = c.state[s0 + 1];
                    let mut w = Vec3::ZERO;
                    for k in 0..4u32 {
                        let n = noise(op.f(8 + k as usize) * t, k ^ seed);
                        w += n * op.f(4 + k as usize);
                    }
                    let base = m.transform_vector3(Vec3::new(op.f(0xd), op.f(0xe), op.f(0xf)));
                    let wind = w + base;
                    let amp = op.f(0xc);
                    let jt = t.round_ties_even() as i64 as u32;
                    for i in 0..c.count as usize {
                        let j = hash2(jt, (i as u32) ^ seed);
                        let k = op.curve(0x10).at(c.f(op.u(1), i) / c.f(op.u(2), i));
                        let g = k * dt * op.f(3);
                        let v = c.v(op.u(0), i);
                        let target = (j * amp + wind).extend(0.0);
                        c.set_v(op.u(0), i, v + (target - v) * g);
                    }
                }
                10 => {
                    // warp_box: clamp positions into the emitter box.
                    let t = m.w_axis.truncate();
                    let lo = t + Vec3::new(op.f(1), op.f(2), op.f(3));
                    let hi = t + Vec3::new(op.f(4), op.f(5), op.f(6));
                    for i in 0..c.count as usize {
                        let p = c.v(op.u(0), i);
                        let q = p.truncate().clamp(lo, hi);
                        c.set_v(op.u(0), i, q.extend(p.w.max(0.0)));
                    }
                }
                11 => {
                    // rate_spawn: emit curve(system t)·rate per second.
                    let acc = curve_at(&op.w[1..], sys_t) * op.f(0) * dt
                        + f32::from_bits(c.state[s0 + 1]);
                    c.state[s0 + 1] = acc.to_bits();
                    let n = (acc - c.state[s0] as f32).round_ties_even() as i64;
                    c.state[s0] = (c.state[s0] as i64 + n) as u32;
                    if n > 0 {
                        events.push(Spawn {
                            cloud: op.u(0x15),
                            pos: m.w_axis.truncate(),
                            vel: sys_vel,
                            count: n as u32,
                        });
                    }
                }
                12 => {
                    // burst_spawn: up to ten (time, count) bursts, one per frame.
                    let next = c.state[s0];
                    let t = dt + f32::from_bits(c.state[s0 + 1]);
                    c.state[s0 + 1] = t.to_bits();
                    if next < 10 {
                        let bt = op.f(next as usize * 2);
                        if bt <= t && t != bt {
                            let n = op.u(next as usize * 2 + 1);
                            events.push(Spawn {
                                cloud: op.u(0x14),
                                pos: m.w_axis.truncate(),
                                vel: sys_vel,
                                count: n,
                            });
                            c.state[s0] = next + 1;
                        }
                    }
                }
                13 => {
                    // grid_collision: ground heights sampled below the emitter.
                    if c.grid.is_none() {
                        let (size, n) = (op.f(4), op.u(5) as i32);
                        let x0 = m.w_axis.x - size * 0.5;
                        let y0 = m.w_axis.y - size * 0.5;
                        let cell = size / ((n - 1).max(1)) as f32;
                        let mut cells = vec![(f32::MIN, Vec3::Z); (n * n) as usize];
                        for gy in 0..n {
                            for gx in 0..n {
                                let p = Vec3::new(
                                    x0 + gx as f32 * cell,
                                    y0 + gy as f32 * cell,
                                    m.w_axis.z,
                                );
                                if let Some(h) = ground(p) {
                                    cells[(gy * n + gx) as usize] = h;
                                }
                            }
                        }
                        c.grid = Some(Grid {
                            x0,
                            y0,
                            cell,
                            n,
                            cells,
                            filled: true,
                        });
                    }
                    let g = c.grid.as_ref().unwrap();
                    let (fric, rest) = (op.f(2), 1.0 - op.f(3));
                    let mut hits = Vec::new();
                    for i in 0..c.count as usize {
                        let p = c.v(op.u(0), i);
                        let gx = ((p.x - g.x0) * (1.0 / g.cell)) as i32;
                        let gy = ((p.y - g.y0) * (1.0 / g.cell)) as i32;
                        if gx < 0 || gx >= g.n || gy < 0 || gy >= g.n {
                            continue;
                        }
                        let (h, nrm) = g.cells[(gy * g.n + gx) as usize];
                        let v = c.v(op.u(1), i);
                        if p.z < h && v.z < 0.0 {
                            let d = v.truncate().dot(nrm);
                            let k = -(rest + fric);
                            hits.push((i, (nrm * d * k).extend(0.0) + v * rest));
                        }
                    }
                    for (i, v) in hits {
                        c.set_v(op.u(1), i, v);
                    }
                }
                14 => {
                    // velocity_threshold: slow particles settle (0x4ae410).
                    for i in 0..c.count as usize {
                        let lim = c.f(op.u(1), i) - op.f(5);
                        let v = c.v(op.u(2), i);
                        let mut a = c.f(op.u(0), i);
                        if v.length_squared() < op.f(3) && op.f(4) < a && a < lim {
                            a += (op.f(6) - 1.0) * dt;
                            if lim < a {
                                a = lim;
                            }
                            c.set_f(op.u(0), i, a);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Runs the vertex writers (0x492b90) into each cloud's vertex array.
    pub fn write_vertices(&mut self, view: &View, sys_t_override: Option<f32>) {
        let sys_t = sys_t_override.unwrap_or((self.t / self.effect.duration).clamp(0.0, 1.0));
        for c in &mut self.clouds {
            let Some(vis) = c.res.vis.clone() else {
                continue;
            };
            let stride = vis.stride as usize;
            let n = c.count as usize;
            c.vertices.clear();
            c.vertices.resize(n * stride, 0);
            let mut vn = n;
            for op in &vis.writers {
                match op.kind {
                    0 => {
                        let d = op.u(1) as usize;
                        for i in 0..vn {
                            let v = c.v(op.u(0), i);
                            for k in 0..3 {
                                put_f(&mut c.vertices, i * stride + d + 4 * k, v[k]);
                            }
                        }
                    }
                    1 => {
                        let d = op.u(1) as usize + 4 * op.u(2) as usize;
                        for i in 0..vn {
                            c.vertices[i * stride + d..i * stride + d + 4]
                                .copy_from_slice(&op.u(0).to_le_bytes());
                        }
                    }
                    2 => {
                        let d = op.u(1) as usize;
                        for i in 0..vn {
                            c.vertices[i * stride + d..i * stride + d + 4]
                                .copy_from_slice(&op.u(0).to_le_bytes());
                        }
                    }
                    3 => {
                        let d = op.u(3) as usize;
                        let over_system = op.u(0x18) & 0xff != 0;
                        let comp = op.u(0x19);
                        let ks = op.curve(4).at(sys_t);
                        for i in 0..vn {
                            let k = if over_system {
                                ks
                            } else {
                                op.curve(4).at(c.f(op.u(1), i) / c.f(op.u(2), i))
                            };
                            let v = c.f(op.u(0), i) * k;
                            if comp < 2 {
                                put_f(&mut c.vertices, i * stride + d + 4 * comp as usize, v);
                            } else {
                                put_f(&mut c.vertices, i * stride + d, v);
                                put_f(&mut c.vertices, i * stride + d + 4, v);
                            }
                        }
                    }
                    4 => {
                        let d = op.u(0x3e) as usize;
                        let scaled = op.u(0x3f) & 0xff != 0;
                        for i in 0..vn {
                            let x = c.f(op.u(0), i) / c.f(op.u(1), i);
                            let a = op.curve(2).at(x);
                            let mut col = op.curve(0x16).at3(x);
                            if scaled {
                                let s = c.f(op.u(0x40), i);
                                col = (col * s).clamp(Vec3::ZERO, Vec3::splat(255.0));
                            }
                            let px = (((a.sqrt() * 255.0) as i32 as u32 & 0xff) << 24)
                                | ((col.x as i32 as u32 & 0xff) << 16)
                                | ((col.y as i32 as u32 & 0xff) << 8)
                                | (col.z as i32 as u32 & 0xff);
                            c.vertices[i * stride + d..i * stride + d + 4]
                                .copy_from_slice(&px.to_le_bytes());
                        }
                    }
                    5 => {
                        let d = op.u(1) as usize;
                        for i in 0..vn {
                            let v = c.f(op.u(0), i);
                            put_f(&mut c.vertices, i * stride + d, v);
                        }
                    }
                    6 => {
                        // rotate_by_velocity: angle of the velocity across the view.
                        let d = op.u(1) as usize;
                        for i in 0..vn {
                            let v = c.v(op.u(0), i).truncate();
                            let a = (-(v.dot(view.camera_forward))).atan();
                            put_f(&mut c.vertices, i * stride + d, a);
                        }
                    }
                    7 => {
                        let d = op.u(1) as usize;
                        for i in 0..vn {
                            let v = c.f(op.u(0), i).floor();
                            put_f(&mut c.vertices, i * stride + d, v);
                        }
                    }
                    8 => {
                        // distance_fade on the alpha byte (offset + 3).
                        let d = op.u(1) as usize + 3;
                        let (near, near_fade, far, far_fade) = (op.f(2), op.f(3), op.f(4), op.f(5));
                        for i in 0..vn {
                            let p = c.v(op.u(0), i).truncate();
                            let z = (p - view.camera_pos).dot(view.camera_forward);
                            let a = &mut c.vertices[i * stride + d];
                            if z < near || far < z {
                                *a = 0;
                            } else if z < near_fade + near {
                                *a = (((z - near) / near_fade) * *a as f32) as i32 as u8;
                            } else if far - far_fade < z {
                                *a = (((far - z) / far_fade) * *a as f32) as i32 as u8;
                            }
                        }
                    }
                    9 => {
                        // opacity_kill: drop vertices with zero alpha (swap with last).
                        let d = op.u(0) as usize + 3;
                        let mut i = 0;
                        while i < vn {
                            if c.vertices[i * stride + d] == 0 {
                                vn -= 1;
                                let (a, b) = (i * stride, vn * stride);
                                c.vertices.copy_within(b..b + stride, a);
                            } else {
                                i += 1;
                            }
                        }
                    }
                    10 => {
                        let d = op.u(1) as usize + 4;
                        let (s0, s1, l0, l1) = (op.f(2), op.f(3), op.f(4), op.f(5));
                        for i in 0..vn {
                            let sp = c.v(op.u(0), i).length();
                            let k = ((sp - s0) * ((l1 - l0) / (s1 - s0)) + l0)
                                .clamp(l0.min(l1), l1.max(l0));
                            let o = i * stride + d;
                            let v = get_f(&c.vertices, o) * k;
                            put_f(&mut c.vertices, o, v);
                        }
                    }
                    _ => {}
                }
            }
            c.vertices.truncate(vn * stride);
            c.vcount = vn as u32;
            if vis.sort && vn > 1 {
                // Back to front along the camera's forward axis.
                let mut keys: Vec<(f32, usize)> = (0..vn)
                    .map(|i| {
                        let p = Vec3::new(
                            get_f(&c.vertices, i * stride),
                            get_f(&c.vertices, i * stride + 4),
                            get_f(&c.vertices, i * stride + 8),
                        );
                        ((p - view.camera_pos).dot(view.camera_forward), i)
                    })
                    .collect();
                keys.sort_by(|a, b| b.0.total_cmp(&a.0));
                let old = c.vertices.clone();
                for (k, (_, i)) in keys.iter().enumerate() {
                    c.vertices[k * stride..(k + 1) * stride]
                        .copy_from_slice(&old[i * stride..(i + 1) * stride]);
                }
            }
        }
    }

    /// (material hash, visualizer, vertices, count) per drawable cloud.
    pub fn batches(&self) -> impl Iterator<Item = (&Visualizer, &[u8], u32)> {
        self.clouds
            .iter()
            .filter(|c| c.vcount > 0)
            .filter_map(|c| c.res.vis.as_ref().map(|v| (v, &c.vertices[..], c.vcount)))
    }
}

fn put_f(b: &mut [u8], o: usize, v: f32) {
    if let Some(s) = b.get_mut(o..o + 4) {
        s.copy_from_slice(&v.to_le_bytes());
    }
}
fn get_f(b: &[u8], o: usize) -> f32 {
    b.get(o..o + 4)
        .map_or(0.0, |s| f32::from_le_bytes(s.try_into().unwrap()))
}

/// Raw LCG step as a float in [0, 2^32) (for the 2π/2^32 angle scale).
fn c_rnd(s: &mut u32) -> f32 {
    *s = s.wrapping_mul(0x19660d).wrapping_add(0x3c6e_f35f);
    *s as f32
}

fn curve_at(w: &[u32], x: f32) -> f32 {
    Curve(w).at(x)
}

/// 0x4ae240: two values in [-1, 1) from a hashed LCG, z = 0.
fn hash2(a: u32, b: u32) -> Vec3 {
    let s1 = (a ^ b).wrapping_mul(0x19660d).wrapping_add(0x3c6e_f35f);
    let s2 = s1.wrapping_mul(0x19660d).wrapping_add(0x3c6e_f35f);
    Vec3::new(
        s1 as f32 * 4.656_613e-10 - 1.0,
        s2 as f32 * 4.656_613e-10 - 1.0,
        0.0,
    )
}

/// 0x4ae4d0: smoothstep value noise between integer lattice points.
fn noise(x: f32, seed: u32) -> Vec3 {
    let i = x as i32;
    let a = hash2(i as u32, seed);
    let b = hash2((x + 1.0) as i32 as u32, seed);
    let f = x - i as f32;
    let s = (3.0 - f * 2.0) * f * f;
    a * (1.0 - s) + b * s
}
