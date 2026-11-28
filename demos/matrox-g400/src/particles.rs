//! si_Particle (0x44a440) on the engine's particle system (0x439320..0x43b450): nine
//! emitters of additive sprites. Each is advanced just before it is drawn, in every pass,
//! and draws camera-facing squares whose size and colour follow the system's kind (the
//! switches of 0x43a8e0). Randomness is the C library's rand().
use crate::d3d::{self, Device, Source, TextureId, Vertex};

/// MSVC's rand(): the demo never seeds it.
pub struct Rand(u32);

impl Rand {
    pub fn new() -> Self {
        Self(1)
    }
    pub fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        ((self.0 >> 16) & 0x7fff) as i32
    }
    /// rand() / 32768 (0x4a0508).
    pub fn unit(&mut self) -> f32 {
        (f64::from(self.next()) * (1.0 / 32768.0)) as f32
    }
}

impl Default for Rand {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Default)]
struct Particle {
    alive: bool,
    life: f32,
    inv_life: f32,
    age: f32,
    pos: [f32; 3],
    vel: [f32; 3],
}

pub struct System {
    /// 1..9, the drawing kind (DAT_004b9d34).
    pub kind: u32,
    pub on: bool,
    pub pos: [f32; 3],
    /// Orientation rows (+0xc, +0x18, +0x24).
    m: [[f32; 3]; 3],
    radius: f32,
    speed: f32,
    speed_var: f32,
    pub rate: f32,
    spread: f32,
    life: f32,
    life_var: f32,
    force1: Option<([f32; 3], f32)>,
    force2: Option<([f32; 3], f32)>,
    parts: Vec<Particle>,
    cursor: usize,
    small_dt: f32,
    acc: f32,
    pub texture: Option<TextureId>,
    /// Destination blend: 2 ONE, 4 INVSRCCOLOR.
    pub dest: u32,
}

fn norm(v: [f32; 3]) -> Option<[f32; 3]> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1e-4 {
        return None;
    }
    Some(if (l - 1.0).abs() > 1e-4 {
        v.map(|c| c / l)
    } else {
        v
    })
}

/// The values si_Particle gives each system.
struct Setup {
    kind: u32,
    max: usize,
    gravity: f32,
    force2: Option<([f32; 3], f32)>,
    pos: [f32; 3],
    spread: f32,
    rate: f32,
    speed: f32,
    speed_var: f32,
    radius: f32,
    life: f32,
    life_var: f32,
    turn: f32,
    on: bool,
    dest: u32,
    file: &'static str,
}

const SETUPS: [Setup; 9] = [
    Setup {
        kind: 1,
        max: 120,
        gravity: 0.05,
        force2: None,
        pos: [-2.88, 1.5, -7.0],
        spread: 180.0,
        rate: 3.0,
        speed: 0.0,
        speed_var: 0.0,
        radius: 0.1,
        life: 6.0,
        life_var: 0.5,
        turn: -0.785_398_2,
        on: true,
        dest: 2,
        file: "fairyhalo1.tga",
    },
    Setup {
        kind: 2,
        max: 50,
        gravity: 0.05,
        force2: None,
        pos: [-2.88, 1.5, -7.0],
        spread: 180.0,
        rate: 1.0,
        speed: 0.0,
        speed_var: 0.0,
        radius: 0.1,
        life: 6.0,
        life_var: 0.5,
        turn: -0.785_398_2,
        on: true,
        dest: 2,
        file: "fairyhalo2.tga",
    },
    Setup {
        kind: 3,
        max: 60,
        gravity: 0.0,
        force2: Some(([0.707_106_77, 0.0, -0.707_106_77], 0.1)),
        pos: [9.94, 4.68, -7.72],
        spread: 30.0,
        rate: 3.0,
        speed: 0.3,
        speed_var: 0.2,
        radius: 0.2,
        life: 16.0,
        life_var: 1.0,
        turn: -0.785_398_2,
        on: true,
        dest: 4,
        file: "smoke.tga",
    },
    Setup {
        kind: 4,
        max: 15,
        gravity: 1.0,
        force2: None,
        pos: [-2.88, -0.14, -13.7],
        spread: 60.0,
        rate: 8.0,
        speed: 0.6,
        speed_var: 0.2,
        radius: 0.2,
        life: 1.0,
        life_var: 0.25,
        turn: -0.785_398_2,
        on: true,
        dest: 4,
        file: "water.tga",
    },
    Setup {
        kind: 5,
        max: 150,
        gravity: 6.0,
        force2: None,
        pos: [-2.88, -0.14, -13.7],
        spread: 100.0,
        rate: 60.0,
        speed: 2.0,
        speed_var: 0.2,
        radius: 0.2,
        life: 0.8,
        life_var: 0.1,
        turn: -0.471_238_94,
        on: true,
        dest: 4,
        file: "splash.tga",
    },
    Setup {
        kind: 6,
        max: 300,
        gravity: 0.0,
        force2: None,
        pos: [10.32, 0.33, -7.7],
        spread: 25.0,
        rate: 120.0,
        speed: 0.5,
        speed_var: 0.1,
        radius: 0.8,
        life: 1.8,
        life_var: 0.3,
        turn: -0.785_398_2,
        on: true,
        dest: 2,
        file: "fire.tga",
    },
    Setup {
        kind: 7,
        max: 100,
        gravity: 1.1,
        force2: None,
        pos: [8.2, -0.3, 7.1],
        spread: 25.0,
        rate: 100.0,
        speed: 2.5,
        speed_var: 0.4,
        radius: 0.5,
        life: 4.0,
        life_var: 0.1,
        turn: -0.785_398_2,
        on: false,
        dest: 2,
        file: "mushroom.tga",
    },
    Setup {
        kind: 8,
        max: 30,
        gravity: 3.0,
        force2: None,
        pos: [-10.0, 1.5, 0.0],
        spread: 180.0,
        rate: 50.0,
        speed: 0.2,
        speed_var: 0.0,
        radius: 0.05,
        life: 0.2,
        life_var: 0.0,
        turn: -0.785_398_2,
        on: true,
        dest: 2,
        file: "magic.tga",
    },
    Setup {
        kind: 9,
        max: 200,
        gravity: 0.05,
        force2: None,
        pos: [-10.0, 1.5, 0.0],
        spread: 180.0,
        rate: 100.0,
        speed: 0.0,
        speed_var: 0.0,
        radius: 0.1,
        life: 1.5,
        life_var: 0.2,
        turn: -0.785_398_2,
        on: true,
        dest: 2,
        file: "magic2.tga",
    },
];

impl System {
    fn new(s: &Setup) -> Self {
        let max = s.max.clamp(10, 500);
        let (c, sn) = (
            f64::from(s.turn).cos() as f32,
            f64::from(s.turn).sin() as f32,
        );
        // Identity turned by 0x439e60 (rows 1 and 2 mix).
        let r1 = [0.0, c, sn];
        let r2 = [0.0, -sn, c];
        Self {
            kind: s.kind,
            on: s.on,
            pos: s.pos,
            m: [[1.0, 0.0, 0.0], r1, r2],
            radius: s.radius,
            speed: s.speed,
            speed_var: s.speed_var,
            rate: if s.rate < 0.01 { 0.0 } else { s.rate },
            spread: s.spread,
            life: s.life,
            life_var: s.life_var,
            force1: norm([0.0, -1.0, 0.0]).map(|d| (d, s.gravity)),
            force2: s.force2,
            parts: vec![Particle::default(); max],
            cursor: 0,
            small_dt: 0.0,
            acc: 0.0,
            texture: None,
            dest: s.dest,
        }
    }

    pub fn file(i: usize) -> &'static str {
        SETUPS[i].file
    }

    /// 0x43a3d0.
    pub fn update(&mut self, rng: &mut Rand, dt: f32) {
        let r0 = rng.unit();
        if dt < 1e-4 {
            self.small_dt += dt;
            return;
        }
        let step = dt + self.small_dt;
        self.small_dt = 0.0;
        if self.on && self.rate > 0.01 {
            let jitter = r0 - 0.5;
            let interval = 1.0 / (jitter * 0.0 + self.rate);
            self.acc += step;
            while interval < self.acc {
                let n = self.parts.len();
                let i = self.cursor;
                self.cursor = (self.cursor + 1) % n;
                let p = &mut self.parts[i];
                p.alive = true;
                p.age = (self.acc - step).max(0.0);
                p.life = jitter * self.life_var + self.life;
                if p.life > 0.0 {
                    p.inv_life = 1.0 / p.life;
                }
                let spread = self.spread * 0.017_453_292;
                let a1 = (rng.unit() - 0.5) * spread;
                let a2 = (rng.unit() - 0.5) * spread;
                let m = self.m;
                let (c1, s1) = (f64::from(a1).cos() as f32, f64::from(a1).sin() as f32);
                let (c2, s2) = (f64::from(a2).cos() as f32, f64::from(a2).sin() as f32);
                let l10 = c1 * m[2][2] - s1 * m[1][2];
                let f1 = (c1 * m[2][0] - s1 * m[1][0]) * c2 + s2 * m[0][0];
                let f2 = s2 * m[0][1] + (c1 * m[2][1] - s1 * m[1][1]) * c2;
                let f10 = l10 * c2 + s2 * m[0][2];
                let dir = [
                    f2 * m[1][0] + f10 * m[2][0] + f1 * m[0][0],
                    f2 * m[1][1] + f10 * m[2][1] + f1 * m[0][1],
                    f2 * m[1][2] + f1 * m[0][2] + f10 * m[2][2],
                ];
                p.pos = if self.radius <= 0.01 {
                    self.pos
                } else {
                    [0, 1, 2].map(|k| self.radius * dir[k] + self.pos[k])
                };
                let speed = jitter * self.speed_var + self.speed;
                p.vel = dir.map(|d| d * speed);
                self.acc -= interval;
                if self.acc < 0.0 {
                    self.acc = 0.0;
                }
            }
        }
        for p in self.parts.iter_mut().filter(|p| p.alive) {
            p.age += step;
            if p.age <= p.life {
                let mut f = [0.0f32; 3];
                if let Some((d, s)) = self.force1 {
                    let k = step * s;
                    f = [k * d[0], k * d[1], k * d[2]];
                }
                if let Some((d, s)) = self.force2 {
                    let k = step * s;
                    for c in 0..3 {
                        f[c] += k * d[c];
                    }
                }
                for c in 0..3 {
                    p.vel[c] += f[c];
                    p.pos[c] += step * p.vel[c];
                }
            } else {
                p.alive = false;
            }
        }
    }

    /// Sprites for the live particles (0x43a8e0), slot 0 never drawn.
    pub fn sprites(&self, rng: &mut Rand, cam: &Camera) -> Vec<Vertex> {
        let mut out = Vec::new();
        let f = 1.0 / (cam.fov * 0.008_726_646).tan();
        let half_w = cam.w * 0.5;
        let half_h = cam.h * 0.5;
        let fx = half_w * f;
        let b = cam.basis;
        let e = cam.eye;
        let eb = [0, 1, 2].map(|k| e[0] * b[k][0] + e[1] * b[k][1] + e[2] * b[k][2]);
        for p in self.parts.iter().skip(1) {
            if !p.alive {
                continue;
            }
            let mut vx = b[0][1] * p.pos[1] + b[0][0] * p.pos[0] + b[0][2] * p.pos[2] - eb[0];
            let mut vy = b[1][1] * p.pos[1] + b[1][0] * p.pos[0] + b[1][2] * p.pos[2] - eb[1];
            let vz = b[2][1] * p.pos[1] + b[2][0] * p.pos[0] + b[2][2] * p.pos[2] - eb[2];
            if vz <= 1.0 {
                continue;
            }
            if self.kind == 1 {
                let j = rng.unit() * 0.02;
                vx += j;
                vy += j;
            }
            let iz = 1.0 / vz;
            let z = 1.0 - iz * cam.near;
            let sx = iz * vx * fx + half_w;
            let sy = iz * vy * (-half_w * f * cam.aspect) * cam.aspect + half_h;
            let s = p.age * p.inv_life;
            let k = iz * fx;
            let r = match self.kind {
                1 => rng.unit() * k * 0.0625,
                2 => (s * 0.2 + 1.0) * k * 0.234,
                3 | 4 => (s + 0.3) * k * 0.9375,
                5 => (s + 0.3) * k * 0.187,
                6 => (2.5 - s) * k * 0.0625,
                7 => {
                    let g = 1.0 - s;
                    (rng.unit() * 0.3 + 0.7) * g * g * k * 0.25
                }
                8 => k * 0.3437,
                _ => {
                    let g = 1.0 - s;
                    rng.unit() * g * g * k * 0.2187
                }
            };
            let x1 = r + sx;
            if x1 < 0.0 || cam.w < sx - r {
                continue;
            }
            let ry = r * cam.aspect;
            let y1 = ry + sy;
            let y0 = sy - ry;
            if y1 < 0.0 || cam.h < y0 {
                continue;
            }
            let x0 = sx - r;
            let color = self.color(rng, s);
            let v = |x: f32, y: f32, u: f32, w: f32| {
                let mut t = Vertex::screen(x, y, z, iz).color(color);
                t.uv[0] = [u, w];
                t
            };
            out.extend([
                v(x0, y0, 0.0, 0.0),
                v(x1, y0, 1.0, 0.0),
                v(x1, y1, 1.0, 1.0),
                v(x0, y0, 0.0, 0.0),
                v(x1, y1, 1.0, 1.0),
                v(x0, y1, 0.0, 1.0),
            ]);
        }
        out
    }

    /// The colour switch of 0x43a8e0, as A=255 R G B.
    fn color(&self, rng: &mut Rand, c: f32) -> u32 {
        let ftol = |v: f32| v as i32 as u32;
        let (r, g, b);
        match self.kind {
            1 => {
                let base = if c < 0.5 {
                    255
                } else {
                    ftol((1.0 - c) * 510.0)
                } as f32;
                let v20 = rng.unit() * base * 0.4;
                let b2 = base * 0.35;
                r = ftol(rng.unit() * b2 + v20);
                g = ftol(rng.unit() * b2 + v20);
                b = ftol(rng.unit() * b2 + v20);
            }
            2 => {
                let base = if c < 0.5 {
                    ftol((255.0 - (0.5 - f64::from(c)) * 510.0) as f32)
                } else {
                    ftol((1.0 - c) * 510.0)
                } as f32;
                let (v10, v20) = (base * 0.2, base * 0.025);
                r = ftol(rng.unit() * v20 + v10);
                g = ftol(rng.unit() * v20 + v10);
                b = ftol(rng.unit() * v20 + v10);
            }
            3 => {
                let f = if c < 0.25 {
                    c * 1000.0
                } else {
                    (1.0 - c) * 340.0
                };
                let v = ftol((rng.unit() * 0.2 + 0.8) * f * 0.7);
                (r, g, b) = (v, v, v);
            }
            4 | 5 => {
                let base = if c < 0.25 {
                    ftol((255.0 - (0.25 - f64::from(c)) * 1020.0) as f32)
                } else {
                    ftol((1.0 - c) * 339.999_9)
                } as f32;
                let k = if self.kind == 4 { 0.7 } else { 0.2 };
                let v = ftol((rng.unit() * 0.2 + 0.8) * base * k);
                (r, g, b) = (v, v, v);
            }
            6 => {
                if c < 0.5 {
                    r = 0x3f;
                    g = ftol(c * 80.0);
                    b = g;
                } else {
                    let x = (1.0 - c) * 2.0;
                    let k = x * x * 0.25;
                    r = ftol(k * 255.0);
                    g = ftol(k * 160.0);
                    b = g;
                }
            }
            7 => {
                if c < 0.25 {
                    let v = ftol(ftol(c * c * 4080.0) as f32 * 0.08);
                    (r, g, b) = (v, v, v);
                } else {
                    let base = ftol((1.0 - c) * 339.15) as f32;
                    let v14 = rng.unit() * base * 0.2;
                    let v20 = base * 0.15;
                    r = ftol(rng.unit() * v20 + v14);
                    g = ftol(rng.unit() * v20 + v14);
                    b = ftol(rng.unit() * v20 + v14);
                }
            }
            8 => (r, g, b) = (0x46, 0x46, 0x78),
            _ => {
                let base = if c < 0.5 {
                    255
                } else {
                    ftol((1.0 - c) * 510.0)
                } as f32;
                let v = ftol(rng.unit() * base * 0.4);
                r = v;
                g = v;
                b = ftol(v as f32 * 1.5) & 0xff;
            }
        }
        ((((r | 0xffff_ff00) << 8) | g) << 8) | b
    }
}

/// What the particle systems see of the camera for a pass.
pub struct Camera {
    pub basis: [[f32; 3]; 3],
    pub eye: [f32; 3],
    pub fov: f32,
    pub near: f32,
    pub w: f32,
    pub h: f32,
    /// H / (W x 0.75), applied twice to y as 0x43a8e0 does.
    pub aspect: f32,
}

pub struct Particles {
    pub systems: Vec<System>,
    pub rng: Rand,
    /// The halo emitters' last position (0x44c360).
    last: [f32; 3],
}

impl Particles {
    pub fn new() -> Self {
        let mut p = Self {
            systems: SETUPS.iter().map(System::new).collect(),
            rng: Rand::new(),
            last: [-2.88, 1.5, -7.0],
        };
        // The smoke is run for six seconds first.
        for _ in 0..200 {
            let mut s = std::mem::replace(&mut p.systems[2], System::new(&SETUPS[2]));
            s.update(&mut p.rng, 0.03);
            p.systems[2] = s;
        }
        p
    }

    /// The fairy halos follow expanimnull; their rate follows its speed (0x44c360).
    pub fn follow_fairy(&mut self, at: [f32; 3]) {
        let old = self.systems[1].pos;
        self.systems[0].pos = at;
        self.systems[1].pos = at;
        let d =
            ((at[0] - old[0]).powi(2) + (at[1] - old[1]).powi(2) + (at[2] - old[2]).powi(2)).sqrt();
        let set = |s: &mut System, r: f32| s.rate = if r < 0.01 { 0.0 } else { r };
        if d < 0.05 {
            set(&mut self.systems[0], d * 600.0);
            set(&mut self.systems[1], d * 50.0);
        } else {
            set(&mut self.systems[0], 30.0);
            set(&mut self.systems[1], 10.0);
        }
        self.last = at;
    }

    /// Advances one system and draws it (0x44c650 and the others).
    pub fn draw(&mut self, dev: &mut Device, i: usize, cam: &Camera, dt: f32) {
        let s = &mut self.systems[i];
        s.update(&mut self.rng, dt);
        let v = s.sprites(&mut self.rng, cam);
        if v.is_empty() {
            return;
        }
        dev.set_render_state(d3d::ZENABLE, 1);
        dev.set_render_state(d3d::ZWRITEENABLE, 0);
        dev.set_render_state(d3d::FOGENABLE, 0);
        dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
        dev.set_render_state(d3d::SRCBLEND, 2);
        dev.set_render_state(d3d::DESTBLEND, s.dest);
        dev.set_texture(0, s.texture);
        dev.set_render_state(d3d::CULLMODE, 1);
        dev.draw(d3d::TRIANGLELIST, 0x1c4, Source::Data(&v), None);
    }
}

impl Default for Particles {
    fn default() -> Self {
        Self::new()
    }
}
