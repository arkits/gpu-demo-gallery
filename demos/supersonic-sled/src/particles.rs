//! Particles (`ParticleManagerSSS`, `0x524b90`): styles from the `ParticleParams`
//! sliders, the spline thrust fire (`NVSplineParticleSystem`, `0x51c860`/`0x51cba0`) and
//! emitter particles stepped like the CUDA kernel `ParticleMgrUpdate_k` (PTX in
//! `_rea/sled/ptx/3.ptx`), here on the CPU. The result fills the four per-particle
//! buffers `Particles.vsh` reads by instance id and the `g_Particle_CB` style arrays.
//!
//! Style indices (the name table at `0x8f5ce8`): 0 default, 1 thrustSmoke, 2 sledDust,
//! 3 impactDust, 4 debrisDust, 5 objectSteam, 6 boosterSmoke, 7 ejectSmoke,
//! 8 bridgeDust, 9 shackDust, 10 archDust, 11 brakeSparks, 12 thrustFire,
//! 13 exp_engine_fire, 14 exp_engine_sparks, 15 exp_chassis_fire.

use crate::sliders::Sliders;
use glam::{Mat4, Vec3, Vec4};
use std::collections::HashMap;

pub const STYLES: [&str; 16] = [
    "default",
    "thrustSmoke",
    "sledDust",
    "impactDust",
    "debrisDust",
    "objectSteam",
    "boosterSmoke",
    "ejectSmoke",
    "bridgeDust",
    "shackDust",
    "archDust",
    "brakeSparks",
    "thrustFire",
    "exp_engine_fire",
    "exp_engine_sparks",
    "exp_chassis_fire",
];
pub const BRAKE_SPARKS: usize = 11;
pub const THRUST_FIRE: usize = 12;
/// Flag names in bit order (`0x8f5ccc`, `0x8f5d2c`; `Particles.cb`).
const VS_FLAGS: [&str; 6] = [
    "VS_FireUV",
    "VS_Spline",
    "VS_XFlip",
    "VS_TexRot",
    "VS_VelStretch",
    "VS_Shrink",
];
const PS_FLAGS: [&str; 6] = [
    "PS_ParticleSmoke",
    "PS_NoiseSmoke",
    "PS_NoiseFire",
    "PS_Explosion",
    "PS_Thruster_Lit",
    "PS_Sun_Lit",
];
pub const CAPACITY: usize = 16384;

#[derive(Clone, Copy, Default)]
pub struct Style {
    pub select: [i32; 4],
    pub color: Vec4,
    pub grow_fade: Vec4,
    pub misc: [Vec4; 4],
    pub render: Vec4,
    pub size: Vec4,
    pub life: Vec4,
    pub grav_damp_max: Vec4,
    pub output: Vec4,
    pub velocity: Vec4,
    pub vel_var: Vec4,
    pub dimension: Vec4,
    pub duration: f32,
}

impl Style {
    fn load(s: &Sliders, name: &str) -> Style {
        let get = |p: &str| {
            let k = format!("ParticleParams/{name}{p}");
            if s.values.contains_key(&k) {
                Vec4::from(s.get(&k))
            } else {
                Vec4::from(s.get(&format!("ParticleParams/default{p}")))
            }
        };
        let flag = |n: &str| s.get(&format!("ParticleParams/{name}{n}"))[0] > 0.5;
        let mut vs = 0;
        for (i, f) in VS_FLAGS.iter().enumerate() {
            if get(f).x > 0.5 {
                vs |= 1 << i;
            }
        }
        let mut ps = 0;
        for (i, f) in PS_FLAGS.iter().enumerate() {
            if flag(f) {
                ps |= 1 << i;
            }
        }
        Style {
            select: [vs, ps, get("SelectTex").x as i32, 0],
            color: get("Color"),
            grow_fade: get("GrowFade"),
            misc: [get("Misc1"), get("Misc2"), get("Misc3"), get("Misc4")],
            render: get("Render"),
            size: get("Size"),
            life: get("Life"),
            grav_damp_max: get("GravDampMax"),
            output: get("Output"),
            velocity: get("EmitterVelocity"),
            vel_var: get("EmitterVelVariability"),
            dimension: get("EmitterDimension"),
            duration: get("EmitterDuration").x,
        }
    }
}

#[derive(Clone, Copy)]
struct P {
    pos: Vec3,
    vel: Vec3,
    rnd: Vec4,
    style: usize,
    age: f32,
    life: f32,
    size: f32,
    /// Spline particles: which curve.
    spline: usize,
}

/// An emitter on a scene node, stepped like `ParticleMgrUpdate_k`: each particle slot
/// ages, respawns at the emitter after its life while the emitter is on (or until the
/// emitter's duration has passed), falls with gravity, is damped and speed-capped.
pub struct Emitter {
    pub node: String,
    pub style: usize,
    pub on: bool,
    /// Time the emitter was last on (`+0x78`); slots stop respawning `duration` later.
    pub last_on: f64,
    pos: Vec3,
    vel: Vec3,
    slots: Vec<P>,
    /// Triggered emitters (`NVParticleEmitter`, `0x514240`) have a fixed number of
    /// particles and are dropped once their particles have died; they stand at a fixed
    /// point (`at`) or follow `node`.
    count: Option<usize>,
    at: Option<Vec3>,
}

pub struct Particles {
    pub styles: Vec<Style>,
    splines: Vec<Vec<Vec3>>,
    fire: Vec<P>,
    fire_carry: f32,
    pub emitters: Vec<Emitter>,
    rng: u32,
    /// Output for the renderer.
    pub pos: Vec<[f32; 4]>,
    pub vel: Vec<[f32; 4]>,
    pub rnd: Vec<[f32; 4]>,
    pub var: Vec<[f32; 4]>,
}

/// `curves_thruster_fire.txt`: blocks of `count //name` followed by `count` points.
pub fn parse_splines(text: &str) -> Vec<Vec<Vec3>> {
    let mut out = Vec::new();
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    while let Some(head) = lines.next() {
        let Some(n) = head
            .split_whitespace()
            .next()
            .and_then(|x| x.parse::<usize>().ok())
        else {
            continue;
        };
        let mut pts = Vec::with_capacity(n);
        for _ in 0..n {
            let Some(l) = lines.next() else { break };
            let v: Vec<f32> = l
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            if v.len() >= 3 {
                pts.push(Vec3::new(v[0], v[1], v[2]));
            }
        }
        if pts.len() >= 2 {
            out.push(pts);
        }
    }
    out
}

/// Catmull-Rom through the points (ends repeated), `u` in 0..1 over the whole curve.
fn spline_at(p: &[Vec3], u: f32) -> Vec3 {
    let n = p.len();
    let x = u.clamp(0.0, 1.0) * (n - 1) as f32;
    let i = (x.floor() as usize).min(n - 2);
    let t = x - i as f32;
    let g = |k: isize| p[(i as isize + k).clamp(0, n as isize - 1) as usize];
    let (p0, p1, p2, p3) = (g(-1), g(0), g(1), g(2));
    let (t2, t3) = (t * t, t * t * t);
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

impl Particles {
    pub fn new(s: &Sliders, splines: &str) -> Particles {
        let styles = STYLES.iter().map(|n| Style::load(s, n)).collect();
        let mut emitters = Vec::new();
        // Brake sparks on the four skids (`0x524b90`, style 0xb).
        for n in [
            "s_p:sled:FR_Skid",
            "s_p:sled:FL_Skid",
            "s_p:sled:RL_Skid",
            "s_p:sled:RR_Skid",
        ] {
            emitters.push(Emitter {
                node: n.into(),
                style: BRAKE_SPARKS,
                on: false,
                last_on: -1e9,
                pos: Vec3::ZERO,
                vel: Vec3::ZERO,
                slots: Vec::new(),
                count: None,
                at: None,
            });
        }
        Particles {
            styles,
            splines: parse_splines(splines),
            fire: Vec::new(),
            fire_carry: 0.0,
            emitters,
            rng: 12345,
            pos: Vec::new(),
            vel: Vec::new(),
            rnd: Vec::new(),
            var: Vec::new(),
        }
    }

    fn rand(&mut self) -> f32 {
        // The MSVC rand() the app uses (`0x441bf0`: lo + rand()/32767 * (hi - lo)).
        self.rng = self.rng.wrapping_mul(214013).wrapping_add(2531011);
        ((self.rng >> 16) & 0x7fff) as f32 / 32767.0
    }

    fn rnd4(&mut self) -> Vec4 {
        Vec4::new(self.rand(), self.rand(), self.rand(), self.rand())
    }

    /// A triggered emitter of `style` at `pos` with `slots` particles, unless `limit`
    /// emitters of the style are alive (`0x52b2a0`/`0x52b3e0`/`0x52b520`, `0x515160`).
    pub fn trigger(&mut self, style: usize, pos: Vec3, slots: usize, limit: usize, t: f64) {
        self.trigger_at(style, Some(pos), "", slots, limit, t);
    }

    /// A triggered emitter following a node (`0x514120` with a transform).
    pub fn trigger_on(&mut self, style: usize, node: &str, slots: usize, limit: usize, t: f64) {
        self.trigger_at(style, None, node, slots, limit, t);
    }

    fn trigger_at(
        &mut self,
        style: usize,
        at: Option<Vec3>,
        node: &str,
        slots: usize,
        limit: usize,
        t: f64,
    ) {
        let live = self
            .emitters
            .iter()
            .filter(|e| e.count.is_some() && e.style == style)
            .count();
        if live + 1 > limit {
            return;
        }
        self.emitters.push(Emitter {
            node: node.into(),
            style,
            on: true,
            last_on: t,
            pos: at.unwrap_or(Vec3::ZERO),
            vel: Vec3::ZERO,
            slots: Vec::new(),
            count: Some(slots),
            at,
        });
    }

    pub fn reset(&mut self) {
        self.emitters.retain(|e| e.count.is_none());
        self.fire.clear();
        for e in &mut self.emitters {
            e.slots.clear();
            e.on = false;
            e.last_on = -1e9;
        }
    }

    /// `g_Particle_CB` style arrays by param name, 32 entries each.
    pub fn cb_arrays(&self) -> HashMap<String, Vec<f32>> {
        let mut m: HashMap<String, Vec<f32>> = HashMap::new();
        let mut put = |k: &str, i: usize, v: [f32; 4]| {
            let a = m.entry(k.to_string()).or_insert_with(|| vec![0.0; 32 * 4]);
            a[i * 4..i * 4 + 4].copy_from_slice(&v);
        };
        for (i, s) in self.styles.iter().enumerate() {
            put(
                "g_particleSelect",
                i,
                s.select.map(|x| f32::from_bits(x as u32)),
            );
            put("g_particleColor", i, s.color.into());
            put("g_particleGrowFade", i, s.grow_fade.into());
            put("g_particleMisc1", i, s.misc[0].into());
            put("g_particleMisc2", i, s.misc[1].into());
            put("g_particleMisc3", i, s.misc[2].into());
            put("g_particleMisc4", i, s.misc[3].into());
            put("g_particleRender", i, s.render.into());
        }
        m
    }

    /// One step. `engine` is the engine node's world matrix, `thrust` 0..1 the thrust
    /// fraction (the fire's output follows it), `world` gives node world matrices.
    pub fn update(
        &mut self,
        dt: f32,
        t: f64,
        engine: Mat4,
        thrust: f32,
        world: &dyn Fn(&str) -> Option<Mat4>,
    ) {
        self.update_fire(dt, engine, thrust);
        for k in 0..self.emitters.len() {
            self.update_emitter(k, dt, t, world);
            if self.emitters[k].count.is_some() {
                self.emitters[k].on = false;
            }
        }
        let styles = &self.styles;
        self.emitters.retain(|e| {
            let st = &styles[e.style];
            e.count.is_none() || t <= e.last_on + (st.duration.max(0.0) + st.life.x) as f64
        });
    }

    /// `0x51cba0`: spawn `dt * Output` particles (stochastic rounding) on random curves
    /// with staggered ages, move each along its curve by age / life, drop them at the
    /// end of life.
    fn update_fire(&mut self, dt: f32, engine: Mat4, thrust: f32) {
        if self.splines.is_empty() || dt <= 0.0 {
            return;
        }
        let st = self.styles[THRUST_FIRE];
        let rate = st.output.x * thrust.clamp(0.0, 1.0);
        let n = rate * dt + self.fire_carry;
        let mut count = n.floor();
        if self.rand() < n - count {
            count += 1.0;
        }
        self.fire_carry = 0.0;
        let free = CAPACITY / 2 - self.fire.len().min(CAPACITY / 2);
        let count = (count as usize).min(free);
        for k in 0..count {
            let rnd = self.rnd4();
            let life = (st.life.x - self.rand() * st.life.y).max(1e-3);
            let spline = (self.rand() * self.splines.len() as f32) as usize % self.splines.len();
            self.fire.push(P {
                pos: Vec3::ZERO,
                vel: Vec3::ZERO,
                rnd,
                style: THRUST_FIRE,
                age: k as f32 * dt / count.max(1) as f32,
                life,
                size: st.size.x,
                spline,
            });
        }
        let splines = &self.splines;
        self.fire.retain_mut(|p| {
            p.age += dt;
            if p.age > p.life {
                return false;
            }
            let local = spline_at(&splines[p.spline], p.age / p.life);
            let w = engine.transform_point3(local);
            p.vel = (w - p.pos) / dt;
            p.pos = w;
            true
        });
    }

    fn update_emitter(&mut self, k: usize, dt: f32, t: f64, world: &dyn Fn(&str) -> Option<Mat4>) {
        let m = match self.emitters[k].at {
            Some(p) => Mat4::from_translation(p),
            None => match world(&self.emitters[k].node) {
                Some(m) => m,
                None => return,
            },
        };
        let st = self.styles[self.emitters[k].style];
        let e = &mut self.emitters[k];
        let p = m.w_axis.truncate();
        if dt > 0.0 {
            e.vel = (p - e.pos) / dt; // `0x514b60`
        }
        e.pos = p;
        if e.on {
            e.last_on = t;
        }
        let slots = match e.count {
            Some(n) => n.max(1),
            None => ((st.output.x.max(0.0) * 64.0) as usize).clamp(1, 256),
        };
        if e.slots.is_empty() {
            // `ParticleMgrPrepare_k`: parked far away, ages staggered over the life.
            let mut v = Vec::with_capacity(slots);
            for _ in 0..slots {
                v.push(P {
                    pos: Vec3::new(0.0, 9e6, 0.0),
                    vel: Vec3::ZERO,
                    rnd: Vec4::ZERO,
                    style: e.style,
                    age: 0.0,
                    life: 0.0,
                    size: 0.0,
                    spline: 0,
                });
            }
            self.emitters[k].slots = v;
            for i in 0..slots {
                let r = self.rnd4();
                let s = &mut self.emitters[k].slots[i];
                s.rnd = r;
                s.age = r.x * st.life.x;
            }
        }
        let rot = Mat4::from_quat(m.to_scale_rotation_translation().1);
        let e_vel = self.emitters[k].vel;
        let e_pos = self.emitters[k].pos;
        let alive = t <= self.emitters[k].last_on + st.duration.max(0.0) as f64;
        let frac = |x: f32| x - x.trunc();
        for s in self.emitters[k].slots.iter_mut() {
            s.age += dt;
            if s.age > st.life.x {
                s.age -= st.life.x;
                if !alive || st.output.x < s.rnd.y {
                    s.pos = Vec3::new(0.0, 9e6, 0.0);
                    s.vel = Vec3::ZERO;
                    s.size = 0.0;
                    s.life = 0.0;
                } else {
                    // Respawn: back along the emitter's path by the overshoot, spread over
                    // the emitter box, velocity from the emitter's setting with variability.
                    let f = Vec3::new(
                        frac(s.rnd.x * 10.0),
                        frac(s.rnd.y * 10.0),
                        frac(s.rnd.z * 10.0),
                    );
                    s.pos = e_pos - e_vel * s.age + st.dimension.truncate() * (2.0 * f - 1.0);
                    let dir = rot.transform_vector3(st.velocity.truncate());
                    let len = dir.length().max(1e-6);
                    let speed = st.velocity.w * (1.0 + st.vel_var.w * (2.0 * s.rnd.w - 1.0));
                    let f2 = Vec3::new(frac(f.x * 10.0), frac(f.y * 10.0), frac(f.z * 10.0));
                    s.vel = dir / len * speed + st.vel_var.truncate() * (2.0 * f2 - 1.0);
                    s.size = st.size.x;
                    s.life = st.life.x;
                }
            }
            if s.life <= 0.0 {
                continue;
            }
            let h = s.age.min(dt);
            s.vel.y -= st.grav_damp_max.x * h;
            let sp = s.vel.length();
            let dir = s.vel / sp.max(1e-5);
            let mut sp = sp.max(1e-5).min(st.grav_damp_max.z);
            sp -= sp * (h * st.grav_damp_max.y).min(1.0);
            s.vel = dir * sp;
            s.pos += s.vel * h;
        }
    }

    /// Fill the per-particle buffers (`particlePos` pos+size, `particleVel`,
    /// `particleRnd`, `particleVar` style/dist/age/life), farthest first.
    /// `extra`: records from other systems (the CUDA smoke and dust), already in buffer
    /// form, with their squared distance to the eye.
    pub fn gather(&mut self, eye: Vec3, extra: &[(f32, [Vec4; 4])]) {
        let mut all: Vec<(f32, [Vec4; 4])> = extra.to_vec();
        let rec = |d: f32, p: &P| {
            (
                d,
                [
                    p.pos.extend(p.size),
                    p.vel.extend(0.0),
                    p.rnd,
                    Vec4::new(p.style as f32, d.sqrt(), p.age, p.life),
                ],
            )
        };
        for p in &self.fire {
            all.push(rec((p.pos - eye).length_squared(), p));
        }
        for e in &self.emitters {
            for p in &e.slots {
                if p.life > 0.0 {
                    all.push(rec((p.pos - eye).length_squared(), p));
                }
            }
        }
        all.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        if all.len() > CAPACITY {
            all.drain(..all.len() - CAPACITY);
        }
        self.pos.clear();
        self.vel.clear();
        self.rnd.clear();
        self.var.clear();
        for (_, r) in all {
            self.pos.push(r[0].into());
            self.vel.push(r[1].into());
            self.rnd.push(r[2].into());
            self.var.push(r[3].into());
        }
    }

    pub fn count(&self) -> usize {
        self.pos.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splines_parse() {
        let s = parse_splines("3 //a\n0 0 0\n0 0 1\n0 0 2\n\n2 //b\n1 1 1\n2 2 2\n");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].len(), 3);
        let m = spline_at(&s[0], 0.5);
        assert!((m - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-5);
    }
}
