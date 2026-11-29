//! The CUDA smoke and dust (`cuda_fluid_kernels.cu`, PTX in `_rea/sled/ptx/1.ptx`), on the
//! CPU. A 128 × 128 two-dimensional stable-fluids grid in the ground plane follows the
//! sled (`0x4da730`: advect, FFT, diffuse and project, inverse FFT; the CUDA SDK's
//! `fluidsGL`), and two particle systems (`Fluid2DSystem`, `0x4dd150`) are stepped by
//! `fluid_updateParticles_k` while the sled is in the first 200 m and below 450 m/s, by
//! `fluid_updateParticlesNoFluid_k` after that. The application drives both every frame
//! (`0x4637f0`) from the `Fluid_dataParams` sliders: thrust smoke (style 1,
//! `numThrustSmokeParticles` in `args.txt`, 512) and sled dust (style 2,
//! `numSledDustParticles`, 0 in the shipped `args.txt`, so the demo makes none).
use crate::sliders::Sliders;
use glam::{Mat4, Vec2, Vec3, Vec4};

const DIM: usize = 128;
/// The fluid's fixed time step (`0x4da730`).
const FLUID_DT: f32 = 0.09;
/// Particles farther than this (squared) from the eye are not drawn (`0x8f5be0`).
const MAX_DIST2: f32 = 4.0e6;

/// `Fluid_dataParams` (registered at `0x429790`).
#[derive(Clone, Debug)]
pub struct Params {
    pub viscosity: f32,
    pub offset: Vec4,
    pub scale: Vec4,
    pub lift: Vec4,
    pub zero_sim_velocity: f32,
    pub smoke_life: Vec2,
    pub smoke_vel_scale: Vec3,
    pub smoke_vel_scale_nf: Vec3,
    pub smoke_birth_offset: Vec3,
    pub smoke_birth_scale: Vec3,
    pub smoke_gravity: Vec3,
    pub off_smoke_life: Vec2,
    pub off_smoke_vel_scale: Vec3,
    pub off_smoke_birth_offset: Vec3,
    pub off_smoke_birth_scale: Vec3,
    pub smoke_probability: Vec2,
    pub smoke_thrust_point: f32,
    pub dust_life: Vec2,
    pub dust_vel_scale: Vec3,
    pub dust_vel_scale_nf: Vec3,
    pub dust_birth_offset: Vec4,
    pub dust_birth_scale: Vec3,
    pub dust_vel_prob_scale: f32,
    pub cone_vel_scale: Vec3,
    pub cone_offset: Vec2,
    pub time_tweak: Vec2,
}

impl Params {
    pub fn load(s: &Sliders) -> Params {
        let g = |n: &str| Vec4::from(s.get(&format!("Fluid_dataParams/{n}")));
        Params {
            viscosity: g("viscocity").x,
            offset: g("offset"),
            scale: g("scale"),
            lift: g("lift"),
            zero_sim_velocity: g("zeroSimVelocity").x,
            smoke_life: g("smokeLife").truncate().truncate(),
            smoke_vel_scale: g("smokeVelScale").truncate(),
            smoke_vel_scale_nf: g("smokeVelScaleNF").truncate(),
            smoke_birth_offset: g("smokeBirthOffset").truncate(),
            smoke_birth_scale: g("smokeBirthScale").truncate(),
            smoke_gravity: g("smokeGravity").truncate(),
            off_smoke_life: g("offSmokeLife").truncate().truncate(),
            off_smoke_vel_scale: g("offSmokeVelScale").truncate(),
            off_smoke_birth_offset: g("offSmokeBirthOffset").truncate(),
            off_smoke_birth_scale: g("offSmokeBirthScale").truncate(),
            smoke_probability: g("smokeProbability").truncate().truncate(),
            smoke_thrust_point: g("smokeThrustPoint").x,
            dust_life: g("dustLife").truncate().truncate(),
            dust_vel_scale: g("dustVelScale").truncate(),
            dust_vel_scale_nf: g("dustVelScaleNF").truncate(),
            dust_birth_offset: g("dustBirthOffset"),
            dust_birth_scale: g("dustBirthScale").truncate(),
            dust_vel_prob_scale: g("dustVelProbScale").x,
            cone_vel_scale: g("coneVelScale").truncate(),
            cone_offset: g("coneOffset").truncate().truncate(),
            time_tweak: g("timeTweak").truncate().truncate(),
        }
    }
}

// ---------------------------------------------------------------- FFT (cuFFT stand-in)

#[derive(Clone, Copy, Default)]
struct C {
    re: f32,
    im: f32,
}

impl C {
    fn mul(self, o: C) -> C {
        C {
            re: self.re * o.re - self.im * o.im,
            im: self.re * o.im + self.im * o.re,
        }
    }
    fn scale(self, s: f32) -> C {
        C {
            re: self.re * s,
            im: self.im * s,
        }
    }
    fn sub(self, o: C) -> C {
        C {
            re: self.re - o.re,
            im: self.im - o.im,
        }
    }
}

struct Fft {
    tw: Vec<C>,
    rev: Vec<usize>,
}

impl Fft {
    fn new(n: usize) -> Fft {
        let bits = n.trailing_zeros();
        let rev = (0..n)
            .map(|i| (i.reverse_bits() >> (usize::BITS - bits)) & (n - 1))
            .collect();
        let tw = (0..n / 2)
            .map(|k| {
                let a = -2.0 * std::f64::consts::PI * k as f64 / n as f64;
                C {
                    re: a.cos() as f32,
                    im: a.sin() as f32,
                }
            })
            .collect();
        Fft { tw, rev }
    }

    /// In-place, unnormalised; `inverse` conjugates the twiddles.
    fn run(&self, a: &mut [C], inverse: bool) {
        let n = a.len();
        for i in 0..n {
            let j = self.rev[i];
            if i < j {
                a.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let step = n / len;
            for s in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let mut w = self.tw[k * step];
                    if inverse {
                        w.im = -w.im;
                    }
                    let u = a[s + k];
                    let v = a[s + k + len / 2].mul(w);
                    a[s + k] = C {
                        re: u.re + v.re,
                        im: u.im + v.im,
                    };
                    a[s + k + len / 2] = u.sub(v);
                }
            }
            len <<= 1;
        }
    }

    /// 2-D transform of a DIM × DIM grid (rows then columns).
    fn run2(&self, g: &mut [C], inverse: bool) {
        for r in g.chunks_mut(DIM) {
            self.run(r, inverse);
        }
        let mut col = vec![C::default(); DIM];
        for x in 0..DIM {
            for y in 0..DIM {
                col[y] = g[y * DIM + x];
            }
            self.run(&mut col, inverse);
            for y in 0..DIM {
                g[y * DIM + x] = col[y];
            }
        }
    }
}

// ---------------------------------------------------------------- the grid

/// The fluid (`app + 0x730`): velocities in grid units, centred on `center` (world x, z)
/// and `scale` metres across.
pub struct Fluid {
    v: Vec<Vec2>,
    pub center: Vec2,
    pub scale: Vec2,
    pub visc: f32,
    fft: Fft,
}

impl Fluid {
    fn new() -> Fluid {
        Fluid {
            v: vec![Vec2::ZERO; DIM * DIM],
            center: Vec2::ZERO,
            scale: Vec2::ONE,
            visc: 0.0,
            fft: Fft::new(DIM),
        }
    }

    /// The bound texture: bilinear, unnormalised coordinates, clamped.
    fn tex(v: &[Vec2], x: f32, y: f32) -> Vec2 {
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let at = |i: f32, j: f32| {
            let i = (i as i32).clamp(0, DIM as i32 - 1) as usize;
            let j = (j as i32).clamp(0, DIM as i32 - 1) as usize;
            v[j * DIM + i]
        };
        let a = at(x0, y0).lerp(at(x0 + 1.0, y0), fx);
        let b = at(x0, y0 + 1.0).lerp(at(x0 + 1.0, y0 + 1.0), fx);
        a.lerp(b, fy)
    }

    /// `fluid_addVelocity_k` / `fluid_setVelocity_k` over a (2r+1)² block, weighted
    /// 1 / (dx² + dy² + 1).
    fn splat(&mut self, vel: Vec2, c: (u32, u32), r: i32, add: bool) {
        if c.0 >= DIM as u32 || c.1 >= DIM as u32 {
            return;
        }
        for ty in 0..2 * r + 1 {
            for tx in 0..2 * r + 1 {
                let (dy, dx) = (ty - r, tx - r);
                let y = c.1 as i32 + dy;
                let x = c.0 as i32 + dx;
                if y < 0 || y > 127 || x < 0 || x > 127 {
                    continue;
                }
                let s = 1.0 / ((dy * dy) as f32 + ((dx * dx) as f32 + 1.0));
                let cell = &mut self.v[y as usize * DIM + x as usize];
                if add {
                    *cell += vel * s;
                } else {
                    *cell = vel * s;
                }
            }
        }
    }

    /// `0x4da5e0`: random velocity splats when the engine first gets thrust.
    fn seed(&mut self, n: usize, rand: &mut impl FnMut(f32, f32) -> f32) {
        let span = DIM as f32 * 0.05;
        for _ in 0..n {
            let r = rand(1.0, 5.0);
            let vx = rand(-span, span);
            let vy = rand(-span, span);
            let y = rand(r, DIM as f32 - r) as i32;
            let x = rand(r, DIM as f32 - r) as i32;
            self.splat(Vec2::new(vx, vy), (x as u32, y as u32), r as i32, false);
        }
    }

    /// `0x4d9a60`: a line of radius-1 splats from `from` to `to` in `steps` steps, each
    /// cell once. A step off the grid does not advance (as in the original).
    fn splat_line(&mut self, vel: Vec2, from: (u32, u32), to: (u32, u32), steps: i32) {
        let d = Vec2::new(to.0 as f32 - from.0 as f32, to.1 as f32 - from.1 as f32) / steps as f32;
        let mut p = Vec2::new(from.0 as f32, from.1 as f32) + d;
        let mut last = (-1i64, -1i64);
        for _ in 0..steps {
            if !(p.x >= 0.0 && p.x < DIM as f32 && p.y >= 0.0 && p.y < DIM as f32) {
                continue;
            }
            let c = (p.x as i64, p.y as i64);
            if c != last {
                self.splat(vel, (c.0 as u32, c.1 as u32), 1, true);
                last = c;
            }
            p += d;
        }
    }

    /// `fluid_offsetVelocities_k`: shift the field by `off` cells as the grid moves.
    fn offset(&mut self, off: Vec2) {
        if off == Vec2::ZERO {
            return;
        }
        let old = self.v.clone();
        for i in 0..DIM * DIM {
            let (x, y) = ((i % DIM) as f32, (i / DIM) as f32);
            let fx = off.x + x + 0.5;
            let fy = off.y + y + 0.5;
            let edge = (DIM - 1) as f32;
            self.v[i] = if fx < 0.0 || edge <= fx || fy < 0.0 || edge <= fy {
                Vec2::ZERO
            } else {
                Fluid::tex(&old, fx, fy)
            };
        }
    }

    /// World (x, z) to a grid cell (`0x465650`), and whether it is on the grid.
    fn to_grid(&self, p: Vec2) -> ((u32, u32), bool) {
        let u = (p - self.center) / self.scale + 0.5;
        let ok = u.x >= 0.0 && u.x < 1.0 && u.y >= 0.0 && u.y < 1.0;
        let gx = (DIM as f32 * u.x) as i32;
        let gy = (DIM as f32 * u.y) as i32;
        ((gx as u32, gy as u32), ok)
    }

    /// `0x4da730`: advect, diffuse and project in Fourier space, back.
    fn step(&mut self) {
        let n = DIM * DIM;
        let dtd = FLUID_DT * DIM as f32;
        let mut vx = vec![C::default(); n];
        let mut vy = vec![C::default(); n];
        for y in 0..DIM {
            for x in 0..DIM {
                let t = Fluid::tex(&self.v, x as f32, y as f32);
                let px = (x as f32 + 0.5) - dtd * t.x;
                let py = (y as f32 + 0.5) - dtd * t.y;
                let a = Fluid::tex(&self.v, px, py);
                vx[y * DIM + x].re = a.x;
                vy[y * DIM + x].re = a.y;
            }
        }
        self.fft.run2(&mut vx, false);
        self.fft.run2(&mut vy, false);
        // `fluid_diffuseProject_k` (written for the half spectrum; applied to the full one,
        // which keeps the Hermitian symmetry).
        for y in 0..DIM {
            let iy = if y > DIM / 2 {
                y as i32 - DIM as i32
            } else {
                y as i32
            };
            for x in 0..DIM {
                let ix = if x > DIM / 2 {
                    x as i32 - DIM as i32
                } else {
                    x as i32
                };
                let kk = (ix * ix + iy * iy) as f32;
                let diff = 1.0 / (kk * (FLUID_DT * self.visc) + 1.0);
                let i = y * DIM + x;
                let mut xt = vx[i].scale(diff);
                let mut yt = vy[i].scale(diff);
                if kk > 0.0 {
                    let rkk = 1.0 / kk;
                    let (fx, fy) = (ix as f32, iy as f32);
                    let rkp = C {
                        re: fx * xt.re + fy * yt.re,
                        im: fx * xt.im + fy * yt.im,
                    };
                    let k = rkp.scale(rkk);
                    xt = xt.sub(k.scale(fx));
                    yt = yt.sub(k.scale(fy));
                }
                vx[i] = xt;
                vy[i] = yt;
            }
        }
        self.fft.run2(&mut vx, true);
        self.fft.run2(&mut vy, true);
        let s = 1.0 / n as f32;
        for i in 0..n {
            self.v[i] = Vec2::new(vx[i].re * s, vy[i].re * s);
        }
    }
}

// ---------------------------------------------------------------- particle systems

/// One `Fluid2DSystem` and its render records (`NVCudaParticleSystem`, `0x515430`).
pub struct System {
    pub style: usize,
    pub enabled: bool,
    pos: Vec<Vec4>,
    vel: Vec<Vec4>,
    size_ev: Vec<Vec4>,
    randoms: Vec<Vec4>,
    /// Render random values and life (`0x5191d0`, `0x519360`).
    rec_rnd: Vec<Vec4>,
    rec_life: Vec<f32>,
    life: Vec2,
    birth: Vec3,
    birth_scale: Vec3,
    to_last: Vec3,
    eye: Vec3,
    emitter_vel: Vec3,
    emitter_particle_vel: Vec4,
    vel_scale: Vec3,
    vel_scale_nf: Vec3,
    lift: Vec4,
    size: f32,
    prob: f32,
    time_tweak: f32,
    gravity: Vec3,
    fixed_vel: bool,
}

impl System {
    fn new(n: usize, style: usize, life: Vec2, rand: &mut impl FnMut(f32, f32) -> f32) -> System {
        // `0x4dd150`: parked, ages staggered from -10 to 0, size 1, random in -1..1.
        let pos = vec![Vec4::new(0.0, 1e6, 0.0, 1e6); n];
        let step = 10.0 / n as f32;
        let vel = (0..n)
            .map(|i| Vec4::new(0.0, 0.0, 0.0, -10.0 + step * i as f32))
            .collect();
        let size_ev = vec![Vec4::new(1.0, 0.0, 0.0, 0.0); n];
        let randoms = (0..n)
            .map(|_| {
                Vec4::new(
                    rand(-1.0, 1.0),
                    rand(-1.0, 1.0),
                    rand(-1.0, 1.0),
                    rand(-1.0, 1.0),
                )
            })
            .collect();
        let rec_rnd = (0..n)
            .map(|_| {
                Vec4::new(
                    rand(0.0, 1.0),
                    rand(0.0, 1.0),
                    rand(0.0, 1.0),
                    rand(0.0, 1.0),
                )
            })
            .collect();
        let rec_life = (0..n).map(|_| life.x - rand(0.0, 1.0) * life.y).collect();
        System {
            style,
            enabled: true,
            pos,
            vel,
            size_ev,
            randoms,
            rec_rnd,
            rec_life,
            life: Vec2::new(1.0, 1.0),
            birth: Vec3::ZERO,
            birth_scale: Vec3::ZERO,
            to_last: Vec3::ZERO,
            eye: Vec3::ZERO,
            emitter_vel: Vec3::ZERO,
            emitter_particle_vel: Vec4::ZERO,
            vel_scale: Vec3::ONE,
            vel_scale_nf: Vec3::ZERO,
            lift: Vec4::ZERO,
            size: 1.0,
            prob: 0.0,
            time_tweak: 1.0,
            gravity: Vec3::ZERO,
            fixed_vel: false,
        }
    }

    /// Move the birth point, remembering the last one (spawns spread between them).
    fn set_birth(&mut self, b: Vec3) {
        self.to_last = self.birth - b;
        self.birth = b;
    }

    /// Shared start of both kernels: age, and respawn past the life.
    fn age_and_respawn(&mut self, i: usize, age_step: f32) {
        let age = self.vel[i].w + age_step;
        self.vel[i].w = age;
        if age > self.life.x {
            let r = self.randoms[i];
            let emitted = self.prob > r.y * 0.5 + 0.5;
            let b = self.birth;
            let s = self.birth_scale;
            let mut p = Vec3::new(
                s.x * (r.x * 0.5) + b.x,
                if emitted {
                    s.y * (r.y * 0.5) + b.y
                } else {
                    9.0e6
                },
                s.z * (r.z * 0.5) + b.z,
            );
            let t = (r.w + 1.0) * 0.5;
            p += self.to_last * t;
            self.pos[i] = p.extend(self.pos[i].w);
            self.vel[i] = Vec4::new(0.0, 0.0, 0.0, age - self.life.x);
            self.size_ev[i] = Vec4::new(
                self.size,
                self.emitter_vel.x,
                self.emitter_vel.y,
                self.emitter_vel.z,
            );
        }
    }

    /// `fluid_updateParticles_k`.
    fn update_fluid(&mut self, f: &Fluid, dt: f32) {
        let age_step = dt * self.time_tweak;
        for i in 0..self.pos.len() {
            self.age_and_respawn(i, age_step);
            let p = self.pos[i];
            let u = (p.x - f.center.x) / f.scale.x + 0.5;
            let w = (p.z - f.center.y) / f.scale.y + 0.5;
            let t = Fluid::tex(&f.v, DIM as f32 * u + 0.5, DIM as f32 * w + 0.5);
            let mut v = self.vel[i];
            if !(u > 1.0 || u < 0.0 || w > 1.0 || w < 0.0) {
                let vs = self.vel_scale;
                v.x = t.x * (vs.x * f.scale.x);
                v.y = vs.y + (v.y - vs.y - dt * self.lift.w).max(0.0);
                v.z = t.y * (vs.z * f.scale.y);
            }
            // Lift over the launch pad: three jets at x = -6, 0, 6, z = -45.
            let low = ((15.0 - p.y) / 15.0).max(0.0);
            let horiz = (v.x * v.x + v.z * v.z).sqrt();
            for cx in [-6.0f32, 0.0, 6.0] {
                let dx = p.x - cx;
                let dz = p.z + 45.0;
                let r2 = dx * (dx * 4.0) + dz * dz;
                let k = ((self.lift.y - r2).max(0.0) / self.lift.y).powf(self.lift.z);
                v.y += horiz * (self.lift.x * (low * k));
            }
            self.vel[i] = v;
            let np = Vec3::new(p.x + v.x * dt, p.y + v.y * dt, p.z + v.z * dt);
            self.pos[i] = np.extend((self.eye - np).length_squared());
        }
    }

    /// `fluid_updateParticlesNoFluid_k` (damping is the zero vector at `0x90df18`).
    fn update_no_fluid(&mut self, dt: f32) {
        let age_step = dt * self.time_tweak;
        for i in 0..self.pos.len() {
            let old_age = self.vel[i].w;
            let before = self.vel[i].w + age_step > self.life.x;
            self.age_and_respawn(i, age_step);
            let r = self.randoms[i];
            let nf = self.vel_scale_nf;
            if before && !self.fixed_vel {
                let e = self.emitter_particle_vel;
                let y = e.y * e.w;
                self.vel[i].x = r.x * nf.x;
                self.vel[i].y = nf.y + y;
                self.vel[i].z = nf.z * (r.z - 1.0);
            }
            let h = dt.min(old_age);
            let mut v = self.vel[i];
            if self.fixed_vel {
                v.x = r.x * nf.x;
                v.y = nf.y;
                v.z = nf.z * (r.z - 1.0);
            } else {
                v.x += self.gravity.x * h;
                v.y += self.gravity.y * h;
                v.z += self.gravity.z * h;
            }
            self.vel[i] = v;
            let p = self.pos[i];
            let mut np = Vec3::new(p.x + v.x * h, p.y + v.y * h, p.z + v.z * h);
            if !self.fixed_vel {
                let floor = self.size_ev[i].x * 2.0;
                if np.y < floor {
                    self.vel[i].y = 0.0;
                    np.y = floor;
                }
            }
            self.pos[i] = np.extend((self.eye - np).length_squared());
        }
    }

    /// Render records (`0x51ae90`): position and size, emitter minus particle velocity,
    /// the random values, and style / distance² / age / life.
    pub fn records(&self, out: &mut Vec<(f32, [Vec4; 4])>) {
        for i in 0..self.pos.len() {
            let p = self.pos[i];
            if p.w > MAX_DIST2 {
                continue;
            }
            let ev = self.size_ev[i];
            let v = self.vel[i];
            out.push((
                p.w,
                [
                    Vec4::new(p.x, p.y, p.z, ev.x),
                    Vec4::new(ev.y - v.x, ev.z - v.y, ev.w - v.z, 0.0),
                    self.rec_rnd[i],
                    Vec4::new(self.style as f32, p.w, v.w, self.rec_life[i]),
                ],
            ));
        }
    }
}

/// What the smoke driver reads from the sled (`0x4637f0`).
pub struct SledState {
    pub thrust: f32,
    /// The thrust control is held (`sled + 0x4c`).
    pub thrusting: bool,
    pub since_reset: f32,
    /// `Mid_Engine` actor.
    pub engine_pos: Vec3,
    pub engine_vel: Vec3,
    /// `Chasis` actor.
    pub chassis_pos: Vec3,
    pub chassis_vel: Vec3,
    /// `engine_cone` actor.
    pub cone: Mat4,
}

pub struct Smoke {
    pub p: Params,
    pub fluid: Fluid,
    pub smoke: System,
    pub dust: Option<System>,
    frame: u32,
    last_thrust: f32,
    dust_latched: bool,
    rng: u32,
}

impl Smoke {
    /// `0x440840`: a system for each count above zero. `smoke_life`/`dust_life` are the
    /// `Life` sliders of styles 1 and 2.
    pub fn new(s: &Sliders, counts: (usize, usize), smoke_life: Vec2, dust_life: Vec2) -> Smoke {
        let mut rng = 0x5eed_u32;
        let mut rand = |lo: f32, hi: f32| {
            rng = rng.wrapping_mul(214013).wrapping_add(2531011);
            lo + ((rng >> 16) & 0x7fff) as f32 / 32767.0 * (hi - lo)
        };
        let smoke = System::new(counts.0, 1, smoke_life, &mut rand);
        let dust = (counts.1 > 0).then(|| {
            let mut d = System::new(counts.1, 2, dust_life, &mut rand);
            d.fixed_vel = true;
            d
        });
        Smoke {
            p: Params::load(s),
            fluid: Fluid::new(),
            smoke,
            dust,
            frame: 0,
            last_thrust: 0.0,
            dust_latched: false,
            rng,
        }
    }

    /// One frame of `0x4637f0`. `sizes` are the styles' `Size.x` (emitter `+0x90`).
    pub fn update(&mut self, dt: f32, s: &SledState, eye: Vec3, sizes: (f32, f32)) {
        if !(dt > 0.0 && dt <= 1.0) {
            return;
        }
        let p = self.p.clone();
        let thrust = s.thrust;
        if self.last_thrust == 0.0 && thrust > 0.0 {
            let mut rng = self.rng;
            let mut rand = |lo: f32, hi: f32| {
                rng = rng.wrapping_mul(214013).wrapping_add(2531011);
                lo + ((rng >> 16) & 0x7fff) as f32 / 32767.0 * (hi - lo)
            };
            self.fluid.seed(100, &mut rand);
            self.rng = rng;
        }
        self.last_thrust = thrust;
        let speed = s.engine_vel.length();
        let t54 = (speed / 900.0).min(1.0);
        let t98 = (thrust / p.smoke_thrust_point).min(1.0);
        let chassis = s.chassis_pos;
        let mut b0 = if 200.0 <= chassis.z {
            1.0
        } else {
            speed / p.zero_sim_velocity
        };
        let fluid_off = b0 >= 1.0;
        if fluid_off {
            b0 = 1.0;
        }
        let fade = 1.0 - b0;
        let offset = Vec2::new(
            (p.offset.z - p.offset.x) * t54 + p.offset.x,
            (p.offset.w - p.offset.y) * t54 + p.offset.y,
        );
        let center = Vec2::new(chassis.x, chassis.z) + offset;
        let scale = Vec2::new(
            (p.scale.z - p.scale.x) * t54 + p.scale.x,
            (p.scale.w - p.scale.y) * t54 + p.scale.y,
        );
        // Smoke probability: idle wisps after 1.893 s, more with thrust.
        let mut prob = if s.since_reset as f64 > 1.893 {
            p.smoke_probability.x
        } else {
            0.0
        };
        if speed > 5.0 {
            prob = 0.0;
        }
        prob = (thrust / p.smoke_probability.y + prob).min(1.0);
        // Dust above `dustVelProbScale`, not over the canyon at the bridge, not past the end.
        let mut dust = if speed > p.dust_vel_prob_scale {
            1.0
        } else {
            0.0
        };
        if let Some(d) = &mut self.dust {
            if dust > 0.0 || self.dust_latched {
                d.enabled = true;
                self.dust_latched = true;
            } else {
                d.enabled = false;
            }
        }
        if (chassis - Vec3::new(0.0, 0.0, 6578.0)).length() < 336.0 {
            dust = 0.0;
        }
        if 11505.0 < chassis.z {
            dust = 0.0;
        }
        // The grid follows the sled; the engine cone pushes the air back.
        if self.frame > 0 && !fluid_off {
            let d = (center - self.fluid.center) / scale;
            let shift = Vec2::new(DIM as f32 * d.x, DIM as f32 * d.y);
            self.fluid.offset(shift);
            // Truncated, as the x87 conversion with the chop rounding mode.
            let shift_i = (shift.y.trunc(), shift.x.trunc());
            let cone_vel = Vec2::new(
                0.0,
                (1.0 - t98) * p.cone_vel_scale.x + p.cone_vel_scale.y * t98,
            ) * p.cone_vel_scale.z.max(if s.thrusting { 1.0 } else { 0.0 });
            let (cur, ok) = self
                .fluid
                .to_grid(Vec2::new(s.engine_pos.x, s.engine_pos.z) + p.cone_offset);
            let from = (
                (cur.0 as i64 - shift_i.1 as i64) as u32,
                (cur.1 as i64 - shift_i.0 as i64) as u32,
            );
            if ok {
                self.fluid.splat_line(cone_vel, from, cur, 8);
            }
        }
        self.fluid.center = center;
        self.fluid.visc = p.viscosity;
        self.fluid.scale = scale;
        let fade2 = fade * fade;
        let time_tweak = (1.0 - t54) * p.time_tweak.x + p.time_tweak.y * t54;
        // Smoke.
        {
            let past_end = 11505.0 < chassis.z;
            let sm = &mut self.smoke;
            sm.life = p.smoke_life * t98 + p.off_smoke_life * (1.0 - t98);
            let mut vs = p.smoke_vel_scale * t98 + p.off_smoke_vel_scale * (1.0 - t98);
            vs.x *= fade2;
            vs.z *= fade2;
            sm.vel_scale = vs;
            let mut nf = p.smoke_vel_scale_nf * t54;
            nf.z = nf.z.max(1.0);
            sm.vel_scale_nf = nf;
            sm.birth_scale = p.smoke_birth_scale * t98 + p.off_smoke_birth_scale * (1.0 - t98);
            sm.eye = eye;
            sm.prob = prob;
            sm.time_tweak = time_tweak;
            sm.lift = p.lift;
            sm.size = sizes.0;
            sm.gravity = p.smoke_gravity * t54;
            sm.emitter_vel = s.chassis_vel;
            let dir = -s.cone.z_axis.truncate().normalize_or_zero();
            sm.emitter_particle_vel = dir.extend((thrust / 100.0).min(500.0));
            let birth = if past_end {
                s.engine_pos + dir * 10.0
            } else {
                chassis + p.smoke_birth_offset * t98 + p.off_smoke_birth_offset * (1.0 - t98)
            };
            sm.set_birth(birth);
            sm.fixed_vel = past_end;
        }
        // Dust.
        if let Some(du) = &mut self.dust {
            let t194 = (speed / 300.0).min(1.0);
            let o = p.dust_birth_offset;
            let dz = (1.0 - t194) * o.z + o.w * t194;
            let mut vs = p.dust_vel_scale;
            vs.x *= fade2;
            vs.z *= fade2;
            du.life = p.dust_life;
            du.set_birth(Vec3::new(chassis.x + o.x, chassis.y + o.y, chassis.z + dz));
            du.birth_scale = p.dust_birth_scale;
            du.eye = eye;
            du.vel_scale = vs;
            du.vel_scale_nf = p.dust_vel_scale_nf * t54;
            du.prob = dust;
            du.time_tweak = time_tweak;
            du.lift = p.lift;
            du.size = sizes.1;
            du.emitter_vel = s.chassis_vel;
        }
        // Step (`0x4db920`): the fluid while it is on, then the particles.
        if self.frame > 0 {
            if !fluid_off {
                self.fluid.step();
            }
            for sys in std::iter::once(&mut self.smoke).chain(self.dust.as_mut()) {
                if !sys.enabled {
                    continue;
                }
                if fluid_off {
                    sys.update_no_fluid(dt);
                } else {
                    sys.update_fluid(&self.fluid, dt);
                }
            }
        }
        self.frame += 1;
    }

    pub fn records(&self, out: &mut Vec<(f32, [Vec4; 4])>) {
        self.smoke.records(out);
        if let Some(d) = &self.dust {
            d.records(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_round_trip() {
        let f = Fft::new(DIM);
        let mut g: Vec<C> = (0..DIM * DIM)
            .map(|i| C {
                re: (i as f32 * 0.37).sin(),
                im: 0.0,
            })
            .collect();
        let orig: Vec<f32> = g.iter().map(|c| c.re).collect();
        f.run2(&mut g, false);
        f.run2(&mut g, true);
        for (a, b) in g.iter().zip(orig) {
            assert!((a.re / (DIM * DIM) as f32 - b).abs() < 1e-3);
        }
    }

    #[test]
    fn projection_removes_divergence() {
        let div = |v: &[Vec2]| {
            let mut d = 0.0f32;
            for y in 1..DIM - 1 {
                for x in 1..DIM - 1 {
                    let dx = v[y * DIM + x + 1].x - v[y * DIM + x - 1].x;
                    let dy = v[(y + 1) * DIM + x].y - v[(y - 1) * DIM + x].y;
                    d += (dx + dy).abs();
                }
            }
            d
        };
        let mut fl = Fluid::new();
        fl.splat(Vec2::new(1.0, 0.0), (64, 64), 3, true);
        let before = div(&fl.v);
        fl.step();
        let after = div(&fl.v);
        assert!(after < before * 0.25, "divergence {before} -> {after}");
    }
}
