//! The CUDA debris (`DebrisSystem`, host code `0x4c6270`…`0x4d5bb0`, kernels
//! `DebrisReset_k`, `DebrisDrop_k`, `DebrisUpdate_k` in `_rea/sled/ptx/2.ptx`), on the
//! CPU. Thousands of small chips per breakable object, drawn instanced by the
//! `Debris*.vsh` shaders from three rows of a 3 × 4 matrix per chip.
//!
//! Per chip: `pos` (xyz, age in w), `vel` (xyz, spin rate in w), `scl` (squared scales,
//! state in w: below 1e7 live, the bounce count picks the base rotation; 2e7 settled),
//! `rnd` (four uniform numbers fixed at creation). Chip i uses emitter i mod n.
//!
//! - Reset: a point in the emitter's box, velocity mixed from the emitter's two
//!   velocities by `resetVariability.x · rnd.w` plus `velocityVariability` noise, scales
//!   from `scaleVariability`; parked 1e6 below until it moves.
//! - Update: gravity, speed cap and damping (`gravity` x, y, z), then the ground: the
//!   terrain height texture (1485 · d^(1/2.2) − 1298.1, raised to the track berm by
//!   `updateVariability` on the track), offset by `collisionParams.w`. A chip under it
//!   is put on it and bounces off the texel normal with restitution `collisionParams.x`;
//!   slower than `.y` it settles, faster than `.z` the bounce counts and picks a new
//!   spin. Rotation: base `pre[(i + bounces) % 29]`, scaled, turned about x by age ·
//!   spin, then `post[i % 31]`.
//! - Drop: every live chip is put down on the ground and settles (the system's time
//!   is up, or the camera is farther than `cullDistTime.x` from its centre).

use crate::sliders::Sliders;
use glam::{Mat3, Vec3, Vec4};

const NUM_PRE: usize = 29;
const NUM_POST: usize = 31;
const LIVE: f32 = 1e7;
const SETTLED: f32 = 2e7;

/// The heightfield texture the kernels sample (`g_groundTexRef`, linear, unnormalised).
pub struct Ground {
    pub w: usize,
    pub h: usize,
    pub data: Vec<f32>,
}

impl Ground {
    fn tex(&self, u: f32, v: f32) -> f32 {
        // CUDA linear filtering with unnormalised coordinates samples texel centres at +0.5.
        let x = (u - 0.5).clamp(0.0, (self.w - 1) as f32);
        let y = (v - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (ix, iy) = (x as usize, y as usize);
        let (fx, fy) = (x - ix as f32, y - iy as f32);
        let at = |x: usize, y: usize| self.data[y.min(self.h - 1) * self.w + x.min(self.w - 1)];
        at(ix, iy) * (1.0 - fx) * (1.0 - fy)
            + at(ix + 1, iy) * fx * (1.0 - fy)
            + at(ix, iy + 1) * (1.0 - fx) * fy
            + at(ix + 1, iy + 1) * fx * fy
    }
    fn uv(&self, x: f32, z: f32) -> (f32, f32) {
        (
            self.w as f32 * (1.0 - (0.000151515 * x + 0.465)),
            self.h as f32 * (3.78788e-5 * z + 0.310864),
        )
    }
}

fn height(t: f32) -> f32 {
    1485.0 * t.max(0.0).powf(0.454545) - 1298.1
}

fn on_track(z: f32) -> bool {
    z < 6255.0 || (z > 6885.0 && z < 11550.0)
}

/// Raise a height to the track berm (`updateVariability`: half width x, height y).
fn berm(h: f32, x: f32, z: f32, track: Vec4) -> f32 {
    if on_track(z) {
        h.max(track.y.min(track.x - x.abs()))
    } else {
        h
    }
}

fn frac(x: f32) -> f32 {
    x - x.trunc()
}

#[derive(Clone, Copy)]
pub struct Emitter {
    pub pos: Vec3,
    pub dim: Vec3,
    pub v0: Vec3,
    pub v1: Vec3,
}

pub struct Params {
    pub gravity: Vec4,
    pub vel_var: Vec4,
    pub scale_var: Vec4,
    pub reset_var: Vec4,
    pub track: Vec4,
    pub collision: Vec4,
    pub cull: bool,
    pub cull_dist: f32,
    pub timed: bool,
    pub duration: f32,
}

impl Params {
    /// `<name>Params/*` sliders (`0x438540`); defaults from the constructor.
    pub fn load(s: &Sliders, name: &str) -> Params {
        let g = |p: &str, d: [f32; 4]| {
            let k = format!("{name}Params/{p}");
            if s.values.contains_key(&k) {
                Vec4::from(s.get(&k))
            } else {
                Vec4::from(d)
            }
        };
        let cdt = g("cullDistTime", [1000.0, 20.0, 0.0, 0.0]);
        Params {
            gravity: g("gravity", [9.8, 0.0, 0.0, 0.0]),
            vel_var: g("velocityVariability", [1.0; 4]),
            scale_var: g("scaleVariability", [0.5, 0.5, 0.5, 0.1]),
            reset_var: g("resetVariability", [0.0; 4]),
            track: g("updateVariability", [0.0; 4]),
            collision: g("collisionParams", [0.0, 0.0, 0.0, 0.0]),
            cull: cdt.x != 0.0,
            cull_dist: cdt.x,
            timed: cdt.y != 0.0,
            duration: cdt.y,
        }
    }
}

/// Random base and post rotations shared by every system (`0x4cb7e0`): rows a, b, c
/// from two random directions, orthonormalised.
pub struct Rotations {
    pre: Vec<Mat3>,
    post: Vec<Mat3>,
}

impl Rotations {
    pub fn new(rng: &mut Rng) -> Rotations {
        let mut one = || {
            let mut r3 = || {
                Vec3::new(
                    rng.range(-1.0, 1.0),
                    rng.range(-1.0, 1.0),
                    rng.range(-1.0, 1.0),
                )
            };
            let a = r3().normalize_or(Vec3::X);
            let b = r3().normalize_or(Vec3::Y);
            let b = (b - a * a.dot(b)).normalize_or(a.any_orthonormal_vector());
            let c = a.cross(b).normalize();
            // Rows a, b, c.
            Mat3::from_cols(a, b, c).transpose()
        };
        Rotations {
            pre: (0..NUM_PRE).map(|_| one()).collect(),
            post: (0..NUM_POST).map(|_| one()).collect(),
        }
    }
}

/// MSVC `rand()` scaled like `0x441bf0`.
pub struct Rng(pub u32);
impl Rng {
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(214013).wrapping_add(2531011);
        ((self.0 >> 16) & 0x7fff) as f32 / 32767.0
    }
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + self.next() * (hi - lo)
    }
}

pub struct System {
    pub shape: String,
    pub geometry: String,
    pub params: Params,
    pub emitters: Vec<Emitter>,
    /// Where the camera's distance is measured from (`+0x30`).
    pub center: Vec3,
    /// `+0x1d`: started; `+0x1e`: enabled (the debris UI toggles it).
    pub active: bool,
    pub enabled: bool,
    pub start_time: f64,
    pos: Vec<Vec4>,
    vel: Vec<Vec4>,
    scl: Vec<Vec4>,
    rnd: Vec<Vec4>,
    /// Instance rows for the shaders.
    pub rows: [Vec<[f32; 4]>; 3],
}

impl System {
    /// `0x4c6270`: the count is rounded down to the 64-thread blocks.
    pub fn new(shape: &str, geometry: &str, count: usize, params: Params, rng: &mut Rng) -> System {
        let n = count - count % 64;
        let rnd = (0..n)
            .map(|_| Vec4::new(rng.next(), rng.next(), rng.next(), rng.next()))
            .collect();
        System {
            shape: shape.into(),
            geometry: geometry.into(),
            params,
            emitters: Vec::new(),
            center: Vec3::ZERO,
            active: false,
            enabled: true,
            start_time: 0.0,
            pos: vec![Vec4::ZERO; n],
            vel: vec![Vec4::ZERO; n],
            scl: vec![Vec4::new(1.0, 1.0, 1.0, SETTLED); n],
            rnd,
            rows: [vec![[0.0; 4]; n], vec![[0.0; 4]; n], vec![[0.0; 4]; n]],
        }
    }

    pub fn count(&self) -> usize {
        self.pos.len()
    }

    /// `0x4cf6c0`: every emitter's second velocity.
    pub fn set_v1(&mut self, v: Vec3) {
        for e in &mut self.emitters {
            e.v1 = v;
        }
    }

    /// `0x4cbe10`: start; a non-positive time turns the time limit off for good.
    pub fn start(&mut self, time: f64) {
        self.active = true;
        self.start_time = time;
        self.params.timed = self.params.timed && time > 0.0;
    }

    /// `0x4cfa20` → `DebrisReset_k`: stop and put every chip at its emitter.
    pub fn reset(&mut self) {
        self.active = false;
        let ne = self.emitters.len();
        if ne == 0 {
            return;
        }
        let p = &self.params;
        for i in 0..self.count() {
            let r = self.rnd[i];
            let e = self.emitters[i % ne];
            let pos = e.pos + e.dim * (2.0 * r.truncate() - 1.0);
            self.pos[i] = pos.extend(0.0);
            let t = (p.reset_var.x * r.w).min(1.0);
            let v = e.v1 * t + e.v0 * (1.0 - t);
            let k = p.reset_var.y * v.length() + 1.0;
            let fx = frac(r.x * 10.0);
            let fy = frac(r.y * 10.0);
            let fz = frac(r.z * 10.0);
            let vy = if p.vel_var.y >= 0.0 {
                (2.0 * fy - 1.0) * (k * p.vel_var.y) + v.y
            } else {
                fy * (k * p.vel_var.y) - v.y
            };
            self.vel[i] = Vec4::new(
                (2.0 * fx - 1.0) * (p.vel_var.x * k) + v.x,
                vy,
                (2.0 * fz - 1.0) * (p.vel_var.z * k) + v.z,
                p.vel_var.w * frac(r.w * 10.0),
            );
            let s = |f: f32, var: f32| (var * (frac(f * 10.0) - 0.5) + 1.0).max(p.scale_var.w);
            let s0 = s(fx, p.scale_var.x);
            let s1 = s0 * s(fy, p.scale_var.y);
            let s2 = s0 * s(fz, p.scale_var.z);
            self.scl[i] = Vec4::new(s0 * s0, s1 * s1, s2 * s2, 0.0);
            self.rows[0][i] = [1.0, 0.0, 0.0, pos.x];
            self.rows[1][i] = [0.0, 1.0, 0.0, pos.y - 1e6];
            self.rows[2][i] = [0.0, 0.0, 1.0, pos.z];
        }
    }

    fn ground(&self, g: &Ground, x: f32, z: f32) -> f32 {
        let (u, v) = g.uv(x, z);
        berm(height(g.tex(u, v)), x, z, self.params.track) + self.params.collision.w
    }

    fn matrix(&mut self, i: usize, rot: &Rotations, angle: f32) {
        let s = self.scl[i];
        let pre = rot.pre[(i as i64 + s.w as i64).rem_euclid(NUM_PRE as i64) as usize];
        // Rows of `pre`, each scaled per column by the (squared) scales.
        let r = |k: usize| pre.row(k) * s.truncate();
        let (sn, cs) = angle.sin_cos();
        let (r0, r1, r2) = (r(0), r(1), r(2));
        let r1n = r1 * cs + r2 * sn;
        let r2n = r2 * cs - r1 * sn;
        let post = rot.post[i % NUM_POST];
        let p = self.pos[i];
        for k in 0..3 {
            let q = post.row(k);
            let row = r0 * q.x + r1n * q.y + r2n * q.z;
            self.rows[k][i] = [row.x, row.y, row.z, p[k]];
        }
    }

    /// `DebrisDrop_k`.
    pub fn drop_all(&mut self, g: &Ground, rot: &Rotations) {
        for i in 0..self.count() {
            if self.scl[i].w > LIVE {
                continue;
            }
            let p = self.pos[i];
            let gy = self.ground(g, p.x, p.z);
            if p.y > gy {
                self.pos[i].y = gy;
            }
            self.scl[i].w = SETTLED;
            self.vel[i] = Vec4::new(0.0, 0.0, 0.0, -1.0);
            let a = self.pos[i].w * -1.0;
            self.matrix(i, rot, a);
        }
    }

    /// `0x4d34e0`: drop when the time is up or the camera is far, else `DebrisUpdate_k`.
    pub fn update(&mut self, dt: f32, now: f64, eye: Vec3, g: &Ground, rot: &Rotations) {
        if !self.enabled || !self.active {
            return;
        }
        let p = &self.params;
        if p.timed && self.start_time + (p.duration as f64) < now {
            self.drop_all(g, rot);
            return;
        }
        if p.cull && p.cull_dist < (eye - self.center).length() {
            self.drop_all(g, rot);
            return;
        }
        let (gr, coll, vv, track) = (p.gravity, p.collision, p.vel_var, p.track);
        let dx = 6600.0 / g.w as f32;
        let dz = 264000.0 / g.h as f32;
        for i in 0..self.count() {
            if self.scl[i].w >= LIVE {
                continue;
            }
            // The actor test never applies here: `+0xc` is never set, so the actor
            // stands at z = 1e11 and the step is dt.
            let mut v = self.vel[i].truncate();
            v.y -= gr.x * dt;
            let sp = v.length();
            let dir = if sp > 0.0 { v / sp } else { Vec3::ZERO };
            let s = gr.y.min(sp).max(1e-5);
            let s = s - s * (gr.z * dt).min(1.0);
            v = dir * s;
            self.vel[i] = v.extend(self.vel[i].w);
            let mut p4 = self.pos[i];
            p4 += (v * dt).extend(dt);
            self.pos[i] = p4;
            let (x, z) = (p4.x, p4.z);
            let (u, tv) = g.uv(x, z);
            let h0 = berm(height(g.tex(u, tv)), x, z, track);
            let ground = coll.w + h0;
            if p4.y < ground {
                self.pos[i].y = ground;
                let vr = v * coll.x;
                let spd = vr.length();
                if coll.y > spd {
                    self.scl[i].w = SETTLED;
                } else {
                    let mut h1 = height(g.tex(u - 1.0, tv));
                    if on_track(z) {
                        h1 = h1.max(track.y.min(track.x - (x + dx).abs()));
                    }
                    let h2 = berm(height(g.tex(u, tv + 1.0)), x, z + dz, track);
                    let a = Vec3::new(dx, h1 - ground, 0.0).normalize_or_zero();
                    let b = Vec3::new(0.0, h2 - ground, dz).normalize_or_zero();
                    let n = a.cross(b).normalize_or_zero();
                    let nv = if gr.w >= 0.0 {
                        let vn = vr / spd;
                        let d = vn.dot(n).abs();
                        (vn - 2.0 * d * n) * spd
                    } else {
                        n * spd
                    };
                    self.vel[i] = nv.extend(self.vel[i].w);
                    if coll.z < spd {
                        self.scl[i].w += 1.0;
                        self.vel[i].w = vv.w * frac(nv.z * 10.0);
                    }
                }
            }
            if self.scl[i].w < LIVE {
                let a = self.pos[i].w * self.vel[i].w;
                self.matrix(i, rot, a);
            }
        }
    }
}

/// Arch emitters in setup order (`0x443760`), each a 4 m box.
const ARCH_EMITTERS: &[&str] = &[
    "arch:arch:ARCH_99",
    "arch:arch:ARCH_118",
    "arch:arch:ARCH_114",
    "arch:arch:ARCH_117",
    "arch:arch:ARCH_115",
    "arch:arch:ARCH_112",
    "arch:arch:ARCH_106",
    "arch:arch:ARCH_113",
    "arch:arch:ARCH_116",
    "arch:arch:ARCH_83",
    "arch:arch:ARCH_101",
    "arch:arch:ARCH_81",
    "arch:arch:ARCH_107",
    "arch:arch:ARCH_74",
    "arch:arch:ARCH_72",
    "arch:arch:ARCH_63",
    "arch:arch:ARCH_54",
    "arch:arch:ARCH_51",
    "arch:arch:ARCH_39",
    "arch:arch:ARCH_65",
    "arch:arch:ARCH_73",
    "arch:arch:ARCH_82",
    "arch:arch:ARCH_100",
    "arch:arch:ARCH_102",
    "arch:arch:ARCH_62",
    "arch:arch:ARCH_52",
    "arch:arch:ARCH_53",
    "arch:arch:ARCH_41",
    "arch:arch:ARCH_64",
    "arch:arch:ARCH_71",
    "arch:arch:ARCH_75",
    "arch:arch:ARCH_77",
    "arch:arch:ARCH_80",
    "arch:arch:ARCH_84",
    "arch:arch:ARCH_86",
    "arch:arch:ARCH_95",
    "arch:arch:ARCH_103",
    "arch:arch:ARCH_55",
    "arch:arch:ARCH_56",
    "arch:arch:ARCH_49",
    "arch:arch:ARCH_38",
    "arch:arch:ARCH_45",
    "arch:arch:ARCH_46",
    "arch:arch:ARCH_48",
    "arch:arch:ARCH_67",
    "arch:arch:ARCH_02",
    "arch:arch:ARCH_60",
    "arch:arch:ARCH_61",
    "arch:arch:ARCH_69",
    "arch:arch:ARCH_70",
    "arch:arch:ARCH_76",
    "arch:arch:ARCH_78",
    "arch:arch:ARCH_85",
    "arch:arch:ARCH_91",
    "arch:arch:ARCH_59",
    "arch:arch:ARCH_44",
    "arch:arch:ARCH_50",
    "arch:arch:ARCH_57",
    "arch:arch:ARCH_66",
    "arch:arch:ARCH_96",
    "arch:arch:ARCH_98",
    "arch:arch:ARCH_109",
    "arch:arch:ARCH_110",
    "arch:arch:ARCH_89",
    "arch:arch:ARCH_01",
    "arch:arch:ARCH_105",
    "arch:arch:ARCH_87",
    "arch:arch:ARCH_97",
    "arch:arch:ARCH_111",
    "arch:arch:ARCH_108",
    "arch:arch:ARCH_90",
    "arch:arch:ARCH_88",
    "arch:arch:ARCH_92",
    "arch:arch:ARCH_104",
    "arch:arch:ARCH_47",
    "arch:arch:ARCH_79",
    "arch:arch:ARCH_93",
    "arch:arch:ARCH_94",
    "arch:arch:ARCH_119",
];

/// Shack emitters in setup order (`0x443760`), each a 1 m box.
const SHACK_EMITTERS: &[&str] = &[
    "p_sk:shack:SHACK_",
    "p_sk:shack:SHACK_1",
    "p_sk:shack:SHACK_2",
    "p_sk:shack:SHACK_3",
    "p_sk:shack:SHACK_4",
    "p_sk:shack:SHACK_7",
    "p_sk:shack:SHACK_8",
    "p_sk:shack:SHACK_9",
    "p_sk:shack:SHACK_11",
    "p_sk:shack:SHACK_12",
    "p_sk:shack:SHACK_13",
    "p_sk:shack:SHACK_14",
    "p_sk:shack:SHACK_15",
    "p_sk:shack:SHACK_19",
    "p_sk:shack:SHACK_35",
    "p_sk:shack:SHACK_38",
    "p_sk:shack:SHACK_42",
    "p_sk:shack:SHACK_52",
    "p_sk:shack:SHACK_54",
    "p_sk:shack:SHACK_55",
    "p_sk:shack:SHACK_56",
    "p_sk:shack:SHACK_57",
    "p_sk:shack:SHACK_58",
    "p_sk:shack:SHACK_61",
    "p_sk:shack:SHACK_62",
    "p_sk:shack:SHACK_68",
    "p_sk:shack:SHACK_73",
    "p_sk:shack:SHACK_77",
    "p_sk:shack:SHACK_80",
    "p_sk:shack:SHACK_81",
    "p_sk:shack:SHACK_85",
    "p_sk:shack:SHACK_86",
    "p_sk:shack:SHACK_88",
    "p_sk:shack:SHACK_93",
    "p_sk:shack:SHACK_94",
    "p_sk:shack:SHACK_95",
    "p_sk:shack:SHACK_96",
    "p_sk:shack:SHACK_97",
    "p_sk:shack:SHACK_100",
    "p_sk:shack:SHACK_102",
    "p_sk:shack:SHACK_103",
    "p_sk:shack:SHACK_104",
    "p_sk:shack:SHACK_105",
    "p_sk:shack:SHACK_106",
    "p_sk:shack:SHACK_107",
    "p_sk:shack:SHACK_108",
    "p_sk:shack:SHACK_109",
    "p_sk:shack:SHACK_110",
    "p_sk:shack:SHACK_111",
    "p_sk:shack:SHACK_112",
    "p_sk:shack:SHACK_115",
    "p_sk:shack:SHACK_116",
    "p_sk:shack:SHACK_119",
    "p_sk:shack:SHACK_122",
    "p_sk:shack:SHACK_123",
    "p_sk:shack:SHACK_124",
    "p_sk:shack:SHACK_130",
    "p_sk:shack:SHACK_131",
    "p_sk:shack:SHACK_132",
    "p_sk:shack:SHACK_133",
    "p_sk:shack:SHACK_134",
    "p_sk:shack:SHACK_135",
    "p_sk:shack:SHACK_136",
    "p_sk:shack:SHACK_137",
    "p_sk:shack:SHACK_138",
    "p_sk:shack:SHACK_139",
    "p_sk:shack:SHACK_140",
    "p_sk:shack:SHACK_141",
    "p_sk:shack:SHACK_142",
    "p_sk:shack:SHACK_143",
    "p_sk:shack:SHACK_150",
    "p_sk:shack:SHACK_153",
    "p_sk:shack:SHACK_155",
    "p_sk:shack:SHACK_157",
    "p_sk:shack:SHACK_158",
    "p_sk:shack:SHACK_159",
    "p_sk:shack:SHACK_160",
    "p_sk:shack:SHACK_167",
    "p_sk:shack:SHACK_168",
    "p_sk:shack:SHACK_172",
    "p_sk:shack:SHACK_181",
    "p_sk:shack:SHACK_182",
    "p_sk:shack:SHACK_184",
    "p_sk:shack:SHACK_185",
    "p_sk:shack:SHACK_186",
    "p_sk:shack:SHACK_194",
    "p_sk:shack:SHACK_200",
    "p_sk:shack:SHACK_201",
    "p_sk:shack:SHACK_202",
    "p_sk:shack:SHACK_203",
    "p_sk:shack:SHACK_204",
    "p_sk:shack:SHACK_205",
    "p_sk:shack:SHACK_206",
    "p_sk:shack:SHACK_207",
    "p_sk:shack:SHACK_208",
    "p_sk:shack:SHACK_209",
    "p_sk:shack:SHACK_210",
    "p_sk:shack:SHACK_211",
    "p_sk:shack:SHACK_212",
    "p_sk:shack:SHACK_213",
    "p_sk:shack:SHACK_214",
    "p_sk:shack:SHACK_215",
    "p_sk:shack:SHACK_216",
    "p_sk:shack:SHACK_217",
    "p_sk:shack:SHACK_218",
    "p_sk:shack:SHACK_219",
    "p_sk:shack:SHACK_220",
    "p_sk:shack:SHACK_221",
    "p_sk:shack:SHACK_222",
    "p_sk:shack:SHACK_223",
    "p_sk:shack:SHACK_224",
    "p_sk:shack:SHACK_225",
    "p_sk:shack:SHACK_226",
    "p_sk:shack:SHACK_227",
    "p_sk:shack:SHACK_228",
    "p_sk:shack:SHACK_229",
    "p_sk:shack:SHACK_230",
    "p_sk:shack:SHACK_234",
    "p_sk:shack:SHACK_235",
    "p_sk:shack:SHACK_236",
    "p_sk:shack:SHACK_237",
    "p_sk:shack:SHACK_238",
    "p_sk:shack:SHACK_239",
    "p_sk:shack:SHACK_240",
    "p_sk:shack:SHACK_241",
    "p_sk:shack:SHACK_242",
    "p_sk:shack:SHACK_243",
    "p_sk:shack:SHACK_244",
    "p_sk:shack:SHACK_245",
    "p_sk:shack:SHACK_246",
    "p_sk:shack:SHACK_247",
    "p_sk:shack:SHACK_248",
    "p_sk:shack:SHACK_249",
    "p_sk:shack:SHACK_250",
    "p_sk:shack:SHACK_251",
    "p_sk:shack:SHACK_252",
    "p_sk:shack:SHACK_253",
    "p_sk:shack:SHACK_254",
    "p_sk:shack:SHACK_255",
    "p_sk:shack:SHACK_256",
    "p_sk:shack:SHACK_257",
    "p_sk:shack:SHACK_258",
    "p_sk:shack:SHACK_259",
    "p_sk:shack:SHACK_260",
    "p_sk:shack:SHACK_261",
    "p_sk:shack:SHACK_262",
    "p_sk:shack:SHACK_263",
    "p_sk:shack:SHACK_264",
    "p_sk:shack:SHACK_265",
    "p_sk:shack:SHACK_266",
    "p_sk:shack:SHACK_267",
    "p_sk:shack:SHACK_268",
    "p_sk:shack:SHACK_269",
    "p_sk:shack:SHACK_270",
    "p_sk:shack:SHACK_271",
    "p_sk:shack:SHACK_272",
    "p_sk:shack:SHACK_273",
    "p_sk:shack:SHACK_274",
    "p_sk:shack:SHACK_275",
    "p_sk:shack:SHACK_276",
    "p_sk:shack:SHACK_277",
    "p_sk:shack:SHACK_278",
    "p_sk:shack:SHACK_279",
    "p_sk:shack:SHACK_280",
    "p_sk:shack:SHACK_281",
    "p_sk:shack:SHACK_282",
    "p_sk:shack:SHACK_283",
    "p_sk:shack:SHACK_284",
    "p_sk:shack:SHACK_285",
    "p_sk:shack:SHACK_286",
    "p_sk:shack:SHACK_287",
    "p_sk:shack:SHACK_288",
    "p_sk:shack:SHACK_289",
    "p_sk:shack:SHACK_290",
    "p_sk:shack:SHACK_291",
    "p_sk:shack:SHACK_292",
    "p_sk:shack:SHACK_293",
    "p_sk:shack:SHACK_294",
    "p_sk:shack:SHACK_295",
    "p_sk:shack:SHACK_296",
    "p_sk:shack:SHACK_297",
    "p_sk:shack:SHACK_298",
    "p_sk:shack:SHACK_299",
    "p_sk:shack:SHACK_300",
    "p_sk:shack:SHACK_301",
    "p_sk:shack:SHACK_302",
    "p_sk:shack:SHACK_303",
    "p_sk:shack:SHACK_304",
    "p_sk:shack:SHACK_305",
    "p_sk:shack:SHACK_306",
    "p_sk:shack:SHACK_307",
    "p_sk:shack:SHACK_308",
    "p_sk:shack:SHACK_309",
    "p_sk:shack:SHACK_310",
    "p_sk:shack:SHACK_311",
    "p_sk:shack:SHACK_312",
    "p_sk:shack:SHACK_313",
    "p_sk:shack:SHACK_314",
    "p_sk:shack:SHACK_315",
    "p_sk:shack:SHACK_316",
    "p_sk:shack:SHACK_317",
    "p_sk:shack:SHACK_318",
    "p_sk:shack:SHACK_319",
    "p_sk:shack:SHACK_320",
    "p_sk:shack:SHACK_321",
    "p_sk:shack:SHACK_322",
    "p_sk:shack:SHACK_323",
    "p_sk:shack:SHACK_324",
    "p_sk:shack:SHACK_325",
    "p_sk:shack:SHACK_326",
    "p_sk:shack:SHACK_327",
    "p_sk:shack:SHACK_328",
    "p_sk:shack:SHACK_329",
    "p_sk:shack:SHACK_330",
    "p_sk:shack:SHACK_331",
    "p_sk:shack:SHACK_332",
    "p_sk:shack:SHACK_333",
    "p_sk:shack:SHACK_334",
    "p_sk:shack:SHACK_335",
    "p_sk:shack:SHACK_336",
    "p_sk:shack:SHACK_337",
    "p_sk:shack:SHACK_338",
    "p_sk:shack:SHACK_339",
    "p_sk:shack:SHACK_340",
    "p_sk:shack:SHACK_341",
    "p_sk:shack:SHACK_342",
    "p_sk:shack:SHACK_343",
    "p_sk:shack:SHACK_344",
    "p_sk:shack:SHACK_345",
    "p_sk:shack:SHACK_346",
    "p_sk:shack:SHACK_347",
    "p_sk:shack:SHACK_348",
    "p_sk:shack:SHACK_349",
    "p_sk:shack:SHACK_350",
    "p_sk:shack:SHACK_351",
    "p_sk:shack:SHACK_352",
    "p_sk:shack:SHACK_353",
    "p_sk:shack:SHACK_354",
    "p_sk:shack:SHACK_355",
    "p_sk:shack:SHACK_356",
    "p_sk:shack:SHACK_357",
    "p_sk:shack:SHACK_358",
    "p_sk:shack:SHACK_359",
    "p_sk:shack:SHACK_361",
];

/// Which debris system a breakable object feeds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Which {
    Bridge,
    Arch,
    Shack,
}

/// The three object systems (crates and feathers come with the crates, not ported).
pub struct Debris {
    pub systems: Vec<(Which, System)>,
    rot: Rotations,
    ground: Option<Ground>,
    /// Debris shapes the setup hides for good (all but each system's first variant).
    pub hidden: Vec<String>,
}

/// The geometry a shape's `instanceMatricesRow0` BufferParam names.
fn buffer_geometry(scene: &crate::scene::Scene, shape: &str) -> Option<String> {
    let mut out = None;
    for top in scene.list("shapes") {
        top.walk(&mut |n| {
            if out.is_none() && n.kind == "Shape" && n.name == shape {
                for p in n.nodes("vShaderParams") {
                    if p.kind == "BufferParam"
                        && p.str("channelName") == Some("instanceMatricesRow0")
                    {
                        out = p.str("geometry").map(str::to_string);
                    }
                }
            }
        });
    }
    out
}

impl Debris {
    /// `0x443760` with "Do CUDA debris particles" set: the bridge, arch and shack
    /// systems, their emitters at the rest pose, every chip reset (`0x4d32e0`).
    pub fn new(
        scene: &crate::scene::Scene,
        h: &crate::xform::Hierarchy,
        sliders: &Sliders,
        ground: Option<Ground>,
    ) -> Debris {
        let mut rng = Rng(7);
        let rot = Rotations::new(&mut rng);
        let mut d = Debris {
            systems: Vec::new(),
            rot,
            ground,
            hidden: Vec::new(),
        };
        if !scene.args.flag(22) {
            return d;
        }
        let count = |i: usize| scene.args.nums(i).first().copied().unwrap_or(0.0).max(0.0) as usize;
        let at = |name: &str| h.get(name).map(|i| h.xf[i].world.w_axis.truncate());
        let emit = |pos: Vec3, dim: Vec3| Emitter {
            pos,
            dim,
            v0: Vec3::ZERO,
            v1: Vec3::ZERO,
        };
        let mut add = |which: Which,
                       shape: &str,
                       n: usize,
                       params: &str,
                       center: Vec3,
                       ems: Vec<Emitter>,
                       d: &mut Debris| {
            let Some(geom) = buffer_geometry(scene, shape) else {
                return;
            };
            let mut s = System::new(shape, &geom, n, Params::load(sliders, params), &mut rng);
            s.center = center;
            s.emitters = ems;
            s.reset();
            d.systems.push((which, s));
        };
        // Bridge: 50 rounds of the eight track sections (6 × 1 × 24), then every rubble
        // piece (1 m).
        let mut ems = Vec::new();
        for _ in 0..50 {
            for k in 1..=8 {
                if let Some(p) = at(&format!("br_p:br:bridge_track_section_{k}")) {
                    ems.push(emit(p, Vec3::new(6.0, 1.0, 24.0)));
                }
            }
        }
        for ss in scene
            .list("simScenes")
            .iter()
            .filter(|s| s.name == "rubble_SimScene")
        {
            for a in ss.nodes("actors") {
                let dynamic = a.num("isStatic").unwrap_or(0.0) == 0.0;
                if dynamic && a.name.to_ascii_lowercase().contains("br_p:br:rubble") {
                    if let Some(p) = a.str("animTransform").and_then(|t| at(t)) {
                        ems.push(emit(p, Vec3::ONE));
                    }
                }
            }
        }
        add(
            Which::Bridge,
            "br_p:br:bridge_debris_1Shape_br_p:br:bridge_I_beams_cuda_debris_0",
            count(26),
            "bridge_debris",
            Vec3::new(0.0, 0.0, 6578.0),
            ems,
            &mut d,
        );
        let ems = ARCH_EMITTERS
            .iter()
            .filter_map(|n| at(n))
            .map(|p| emit(p, Vec3::splat(4.0)))
            .collect();
        add(
            Which::Arch,
            "arch:polySurfaceShape1_arch:arch_debris_mtl_0",
            count(24),
            "arch_debris",
            Vec3::new(0.0, 0.0, 3700.0),
            ems,
            &mut d,
        );
        for k in 2..=14 {
            d.hidden
                .push(format!("arch:polySurfaceShape{k}_arch:arch_debris_mtl_0"));
        }
        let ems = SHACK_EMITTERS
            .iter()
            .filter_map(|n| at(n))
            .map(|p| emit(p, Vec3::ONE))
            .collect();
        add(
            Which::Shack,
            "p_sk:shack_cube_debrisShape_shack_cuda_debris_0",
            count(25),
            "shack_debris",
            Vec3::new(35.0, 0.0, 2590.0),
            ems,
            &mut d,
        );
        d.hidden
            .push("p_sk:shack_tetra_debrisShape_shack_cuda_debris_0".into());
        d
    }

    pub fn get(&mut self, w: Which) -> Option<&mut System> {
        self.systems.iter_mut().find(|s| s.0 == w).map(|s| &mut s.1)
    }

    /// `0x4d32e0`.
    pub fn reset(&mut self) {
        for (_, s) in &mut self.systems {
            s.reset();
        }
    }

    pub fn update(&mut self, dt: f32, now: f64, eye: Vec3) {
        let Some(g) = &self.ground else { return };
        for (_, s) in &mut self.systems {
            s.update(dt, now, eye, g, &self.rot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chips_fall_and_settle_on_flat_ground() {
        let g = Ground {
            w: 4,
            h: 4,
            data: vec![0.0; 16],
        };
        let mut rng = Rng(1);
        let rot = Rotations::new(&mut rng);
        let p = Params {
            gravity: Vec4::new(9.8, 300.0, 0.0, 0.0),
            vel_var: Vec4::new(1.0, 1.0, 1.0, 1.0),
            scale_var: Vec4::new(0.5, 0.5, 0.5, 0.1),
            reset_var: Vec4::ZERO,
            track: Vec4::ZERO,
            collision: Vec4::new(0.3, 1.0, 3.0, 0.0),
            cull: false,
            cull_dist: 0.0,
            timed: false,
            duration: 0.0,
        };
        let mut s = System::new("s", "g", 130, p, &mut rng);
        assert_eq!(s.count(), 128);
        s.emitters.push(Emitter {
            pos: Vec3::new(0.0, -1200.0, 12000.0),
            dim: Vec3::ONE,
            v0: Vec3::ZERO,
            v1: Vec3::ZERO,
        });
        s.reset();
        s.start(1.0);
        for _ in 0..600 {
            s.update(1.0 / 60.0, 2.0, Vec3::ZERO, &g, &rot);
        }
        // Flat ground at height(0) = -1298.1: everything has come to rest there.
        assert!(s.scl.iter().all(|c| c.w >= LIVE));
        assert!(s.pos.iter().all(|p| (p.y + 1298.1).abs() < 1e-2));
    }
}
