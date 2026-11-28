//! `NVParticleSystem` (update `FUN_004105b0`, emission `FUN_0040f4f0`): smoke from the
//! cannons, spray off the hull, splashes and debris where balls land.
use glam::Vec3;

use crate::ocean::Rand;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Smoke = 0,
    Spray = 1,
    Splash = 2,
    Debris = 3,
}

#[derive(Clone, Copy, Debug)]
pub struct Particle {
    pub pos: Vec3,
    pub vel: Vec3,
    pub age: f32,
    pub life: f32,
}

/// An emitter of `FUN_00411fb0`. The program clears the lists every frame or two, so an
/// emitter gives one burst. [I: smoke's emitter lives two frames, `DAT_005bcd2c`]
struct Emitter {
    pos: Vec3,
    vel: Vec3,
    spread: f32,
    rate: f32,
    frames: u32,
}

pub struct Particles {
    kind: Kind,
    max: usize,
    force: Vec3,
    pub items: Vec<Particle>,
    emitters: Vec<Emitter>,
    // Smoke sliders (`DAT_005bcd18` ... `DAT_005bcd48`).
    damping: f32,
    forward_damping: f32,
    noise: f32,
    wind: f32,
    age: f32,
}

impl Particles {
    pub fn new(kind: Kind, max: usize, force: Vec3) -> Self {
        Self {
            kind,
            max,
            force,
            items: Vec::new(),
            emitters: Vec::new(),
            damping: 1.0,
            forward_damping: 1.0,
            noise: 0.0,
            wind: 0.0,
            age: 1.0,
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tune_smoke(
        &mut self,
        _speed: f32,
        damping: f32,
        forward: f32,
        _spread: f32,
        noise: f32,
        wind: f32,
        age: f32,
    ) {
        self.damping = damping;
        self.forward_damping = forward;
        self.noise = noise;
        self.wind = wind;
        self.age = age;
    }

    pub fn emit(&mut self, pos: Vec3, vel: Vec3, spread: f32, rate: f32) {
        let frames = if self.kind == Kind::Smoke { 2 } else { 1 };
        self.emitters.push(Emitter {
            pos,
            vel,
            spread,
            rate,
            frames,
        });
    }

    /// Recentring (`FUN_0040f460`).
    pub fn shift(&mut self, by: Vec3) {
        for p in &mut self.items {
            p.pos += by;
        }
    }

    pub fn update(&mut self, dt: f32, rand: &mut Rand) {
        let mut i = 0;
        while i < self.items.len() {
            self.items[i].age += dt;
            if self.items[i].life < self.items[i].age {
                self.items.swap_remove(i);
                if i >= self.items.len() {
                    break;
                }
            }
            let f = self.force;
            let p = &mut self.items[i];
            match self.kind {
                Kind::Smoke => {
                    let v0 = p.vel;
                    let e = (-self.damping * dt).exp();
                    let ef = (-self.forward_damping * dt).exp();
                    p.vel = Vec3::new(ef * v0.x, v0.y * e, v0.z * e);
                    let n1 = fbm(p.pos * 0.025 + Vec3::new(5.2376, -27.24576, 536.244));
                    let n2 = fbm(p.pos * 0.025 + Vec3::new(-78.2134, 78.3453, 8.5213));
                    let turb = p.vel.x.abs() * self.noise * dt;
                    let wind = self.wind * dt;
                    let g = (1.0 - e) / self.damping;
                    let gf = (1.0 - ef) / self.forward_damping;
                    p.pos.x += gf * v0.x;
                    p.pos.y += v0.y * g + n1 * turb;
                    p.pos.z += v0.z * g + dt * 30.0 - wind * p.age + turb * n2;
                }
                Kind::Spray | Kind::Splash | Kind::Debris => {
                    let a = match self.kind {
                        Kind::Spray => f - p.vel * 0.05,
                        Kind::Splash => Vec3::new(f.x, f.y, f.z),
                        _ => Vec3::new(f.x - p.vel.x * 0.05, f.y, f.z - p.vel.z * 0.05),
                    };
                    p.vel += a * dt;
                    p.pos += p.vel * dt + a * 0.5 * dt * dt;
                }
            }
            i += 1;
        }
        // Emitters (FUN_0040f4f0): about rate times dt each, the fraction by chance.
        for e in &mut self.emitters {
            let want = e.rate * dt;
            let mut n = want.floor() as usize;
            if rand.unit() < want - n as f32 {
                n += 1;
            }
            let n = n.min(self.max.saturating_sub(self.items.len()));
            for _ in 0..n {
                let r = rand.unit();
                let p = match self.kind {
                    Kind::Smoke => {
                        let mut v = e.vel * r;
                        let s = r * e.spread;
                        let y = rand.unit() * 2.0 - 1.0;
                        v += Vec3::new(0.0, y * s, rand.signed() * s);
                        let mut pos = e.pos + v * dt;
                        let n1 = fbm(Vec3::new(
                            pos.x * 0.025 + 5.2376,
                            pos.y * 0.025 - 27.24576,
                            pos.z * 0.025 + 536.244,
                        ));
                        let n2 = fbm(Vec3::new(
                            pos.x * 0.025 - 78.2134,
                            pos.y * 0.025 + 78.3453,
                            pos.z * 0.025 + 8.5213,
                        ));
                        let turb = v.x.abs() * self.noise * dt;
                        pos.y += n1 * turb;
                        pos.z += dt * 30.0 + turb * n2;
                        Particle {
                            pos,
                            vel: v,
                            age: self.age * r,
                            life: self.age,
                        }
                    }
                    Kind::Spray => {
                        // [I: FUN_0040f4f0 case 1 spreads along the waterline segment]
                        let jitter =
                            Vec3::new(rand.unit() - 0.5, rand.unit() - 0.5, rand.unit() - 0.5);
                        let scale = rand.signed() * 0.5 + 1.0;
                        let len = e.vel.length();
                        let v = (e.vel + jitter * len * 0.1) * scale
                            + Vec3::new(0.0, -22.75 * r * dt, 0.0);
                        let pos = e.pos + jitter * e.spread + v * r * dt;
                        let life = (v.y * 0.092_307_69).clamp(0.1, 10.0);
                        Particle {
                            pos,
                            vel: v,
                            age: r * dt,
                            life,
                        }
                    }
                    Kind::Splash => {
                        let mut v = e.vel * r;
                        let s = r * e.spread;
                        let a = rand.unit();
                        let b = rand.unit();
                        v += Vec3::new((b * 2.0 - 1.0) * s, (a * 2.0 - 1.0) * s, rand.signed() * s);
                        let mut pos = e.pos + v * dt;
                        pos.z += dt * 30.0;
                        Particle {
                            pos,
                            vel: v,
                            age: r * 4.0,
                            life: 4.0,
                        }
                    }
                    Kind::Debris => {
                        let mut v = e.vel * r;
                        let s = r * e.spread;
                        let a = rand.unit();
                        let b = rand.unit();
                        v += Vec3::new((b * 2.0 - 1.0) * s, a * s, rand.signed() * s);
                        let mut pos = e.pos + v * r * dt;
                        pos.z += dt * 30.0;
                        Particle {
                            pos,
                            vel: v,
                            age: r * 20.0,
                            life: 20.0,
                        }
                    }
                };
                self.items.push(p);
            }
            e.frames -= 1;
        }
        self.emitters.retain(|e| e.frames > 0);
    }
}

/// Fractal noise of the smoke (`FUN_00439db0`: octaves of Perlin's noise, each twice as
/// fine and half as strong). [I: the octave count and the permutation, made from
/// `rand()` at startup in the original]
pub fn fbm(p: Vec3) -> f32 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut q = p;
    for _ in 0..4 {
        sum += perlin(q) * amp;
        q *= 2.0;
        amp *= 0.5;
    }
    sum
}

const PERM: [u8; 256] = {
    let mut p = [0u8; 256];
    let mut i = 0;
    let mut s: u32 = 1;
    while i < 256 {
        p[i] = i as u8;
        i += 1;
    }
    i = 255;
    while i > 0 {
        s = s.wrapping_mul(214013).wrapping_add(2531011);
        let j = ((s >> 16) & 0x7fff) as usize % (i + 1);
        let t = p[i];
        p[i] = p[j];
        p[j] = t;
        i -= 1;
    }
    p
};

fn perlin(p: Vec3) -> f32 {
    let fl = p.floor();
    let f = p - fl;
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v, w) = (fade(f.x), fade(f.y), fade(f.z));
    let h = |x: i32, y: i32, z: i32| {
        let a = PERM[(x & 255) as usize] as i32;
        let b = PERM[((a + y) & 255) as usize] as i32;
        PERM[((b + z) & 255) as usize]
    };
    let grad = |hash: u8, x: f32, y: f32, z: f32| {
        let h = hash & 15;
        let u = if h < 8 { x } else { y };
        let v = if h < 4 {
            y
        } else if h == 12 || h == 14 {
            x
        } else {
            z
        };
        (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
    };
    let (x, y, z) = (fl.x as i32, fl.y as i32, fl.z as i32);
    let lerp = |t: f32, a: f32, b: f32| a + t * (b - a);
    lerp(
        w,
        lerp(
            v,
            lerp(
                u,
                grad(h(x, y, z), f.x, f.y, f.z),
                grad(h(x + 1, y, z), f.x - 1.0, f.y, f.z),
            ),
            lerp(
                u,
                grad(h(x, y + 1, z), f.x, f.y - 1.0, f.z),
                grad(h(x + 1, y + 1, z), f.x - 1.0, f.y - 1.0, f.z),
            ),
        ),
        lerp(
            v,
            lerp(
                u,
                grad(h(x, y, z + 1), f.x, f.y, f.z - 1.0),
                grad(h(x + 1, y, z + 1), f.x - 1.0, f.y, f.z - 1.0),
            ),
            lerp(
                u,
                grad(h(x, y + 1, z + 1), f.x, f.y - 1.0, f.z - 1.0),
                grad(h(x + 1, y + 1, z + 1), f.x - 1.0, f.y - 1.0, f.z - 1.0),
            ),
        ),
    )
}
