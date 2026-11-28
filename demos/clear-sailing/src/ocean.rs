//! `NVOcean`: a sum of Gerstner waves evaluated on a grid projected from the camera.
//! Addresses are in `PirateShip.exe`; see docs/ENGINE.md.
use glam::{Vec3, Vec4};

use std::f32::consts::PI;

/// The C runtime's `rand()` (MSVC), which the demo seeds with `GetTickCount()`.
#[derive(Clone)]
pub struct Rand(u32);

#[allow(clippy::should_implement_trait)]
impl Rand {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }
    pub fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(214013).wrapping_add(2531011);
        ((self.0 >> 16) & 0x7fff) as i32
    }
    /// `rand() * 3.051851e-05`, as the demo writes it: 0 to 1.
    pub fn unit(&mut self) -> f32 {
        self.next() as f32 * 3.051851e-05
    }
    /// `rand() * 6.103702e-05 - 1`: -1 to 1.
    pub fn signed(&mut self) -> f32 {
        self.next() as f32 * 6.103702e-05 - 1.0
    }
}

/// One wave (`FUN_004017e0`): wave vector, its direction, height, angular speed, phase.
#[derive(Clone, Copy, Debug)]
pub struct Wave {
    pub k: [f32; 2],
    pub dir: [f32; 2],
    pub amp: f32,
    pub freq: f32,
    pub phase: f32,
}

/// One grid vertex as the program uploads it (`a2v.objCoord`, `objNormal`, `baseCoord`,
/// `chopiness`).
#[derive(Clone, Copy, Debug, Default)]
pub struct Point {
    pub pos: Vec3,
    pub normal: Vec3,
    pub base: [f32; 2],
    pub chop: f32,
}

pub struct Ocean {
    /// `amplitude` (+0x28), `displacement` (+0x2c), foaminess (+0x68), time (+0x70).
    pub amplitude: f32,
    pub displacement: f32,
    pub foaminess: f32,
    pub time: f64,
    pub width: usize,
    pub height: usize,
    pub waves: Vec<Wave>,
    pub points: Vec<Point>,
}

impl Ocean {
    /// The waves of `FUN_0040dbf0`: wavelengths spread over equal steps of their logarithm,
    /// each step one wave at a random place in it; directions within 45 degrees of +x,
    /// more of them near it; deep-water speed.
    pub fn new(
        rand: &mut Rand,
        amplitude: f32,
        displacement: f32,
        (min, max): (f32, f32),
        count: usize,
        (width, height): (usize, usize),
    ) -> Self {
        let step = (max.ln() - min.ln()) / count as f32;
        let mut low = min.ln();
        let mut waves = Vec::with_capacity(count);
        for _ in 0..count {
            let r = rand.next() as f32 * 6.103_702e-5 - 1.0;
            let sign = if r >= 0.0 { 1.0 } else { -1.0 };
            let angle = r.abs().powf(2.0) * sign * std::f32::consts::FRAC_PI_4;
            let length = (rand.next() as f32 * step * 3.051_851e-5 + low).exp();
            let v = [angle.cos() * length, angle.sin() * length];
            let len2 = v[0] * v[0] + v[1] * v[1];
            let k = [v[0] * 2.0 * PI / len2, v[1] * 2.0 * PI / len2];
            let amp = len2.sqrt() * 0.01;
            let kl = (k[0] * k[0] + k[1] * k[1]).sqrt();
            let freq = (kl * 9.81).sqrt();
            let phase = rand.next() as f32 * 0.000_191_753_45;
            let inv = 1.0 / kl;
            waves.push(Wave {
                k,
                dir: [k[0] * inv, k[1] * inv],
                amp,
                freq,
                phase,
            });
            low += step;
        }
        Self {
            amplitude,
            displacement,
            foaminess: 0.5,
            time: 0.0,
            width,
            height,
            waves,
            points: vec![Point::default(); width * height],
        }
    }

    /// `FUN_00402de0`: the surface point above the rest position (x, z).
    pub fn displaced(&self, x: f32, z: f32) -> Vec3 {
        self.displaced_from(x, z, 0)
    }

    fn displaced_from(&self, x: f32, z: f32, first: usize) -> Vec3 {
        let t = self.time as f32;
        let (mut px, mut py, mut pz) = (x, 0.0, z);
        for w in &self.waves[first..] {
            let th = x * w.k[0] + z * w.k[1] - t * w.freq + w.phase;
            let (s, c) = th.sin_cos();
            let a = w.amp * self.amplitude;
            px -= s * a * w.dir[0] * self.displacement;
            py += c * a;
            pz -= s * a * w.dir[1] * self.displacement;
        }
        Vec3::new(px, py, pz)
    }

    /// `FUN_00402e90` and `FUN_00401750`: a row of `out.len()` points `step` apart from
    /// (x, z), each wave's phase turned by a fixed rotation from point to point.
    fn row(&self, x: f32, z: f32, step: [f32; 2], out: &mut [Vec3]) {
        let first = self.first_wave(step);
        let t = self.time as f32;
        for (i, p) in out.iter_mut().enumerate() {
            *p = Vec3::new(x + step[0] * i as f32, 0.0, z + step[1] * i as f32);
        }
        for w in &self.waves[first..] {
            let (mut s, mut c) = (x * w.k[0] + z * w.k[1] - t * w.freq + w.phase).sin_cos();
            let (ds, dc) = (step[0] * w.k[0] + step[1] * w.k[1]).sin_cos();
            let a = w.amp * self.amplitude;
            let hx = -(a * w.dir[0] * self.displacement);
            let hz = -(a * w.dir[1] * self.displacement);
            for p in out.iter_mut() {
                p.x += hx * s;
                p.y += a * c;
                p.z += hz * s;
                let s2 = s * dc + c * ds;
                c = c * dc - s * ds;
                s = s2;
            }
        }
    }

    /// `FUN_00402e90`: waves that would alias between two samples `step` apart are left
    /// out. Waves run from short to long, so the first one under half a cycle starts the
    /// rest.
    fn first_wave(&self, step: [f32; 2]) -> usize {
        self.waves
            .iter()
            .position(|w| (step[0] * w.k[0] + step[1] * w.k[1]).abs() < PI)
            .unwrap_or(self.waves.len())
    }

    /// `FUN_00402f30`: how far waves can move a point, in x, y and z.
    fn reach(&self) -> Vec3 {
        let mut r = Vec3::ZERO;
        for w in &self.waves {
            let a = w.amp * self.amplitude;
            r.x += (a * w.dir[0] * self.displacement).abs();
            r.y += a;
            r.z += (a * w.dir[1] * self.displacement).abs();
        }
        r
    }

    /// `FUN_004030f0`: the height of the water at (x, z), found by walking the rest
    /// position until its displaced point lands there; steps halve each time.
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let mut reach = self.reach();
        let (mut u, mut v) = (x, z);
        loop {
            let p = self.displaced(u, v);
            let ex = p.x - x;
            let ez = p.z - z;
            reach *= 0.5;
            u += (-ex).clamp(-reach.x, reach.x);
            v += (-ez).clamp(-reach.z, reach.z);
            if (ex * ex + ez * ez).sqrt() <= 0.1 || reach.length_squared() <= 0.010_000_001 {
                return p.y;
            }
        }
    }

    /// `FUN_0040b320`: moves the waves' origin by `offset` and their clock by `t`.
    pub fn reset(&mut self, t: f32, offset: Vec3) {
        for w in &mut self.waves {
            w.phase -= (w.k[0] * offset.x + w.k[1] * offset.z) - t * w.freq;
        }
    }

    /// `FUN_0040bb80`: lays the grid over the water the camera sees. `planes` are the
    /// camera's frustum planes (inside positive) in the order it stores them at +0x34:
    /// near, far, left, right, top, bottom. Corners are found on the plane
    /// `y = min(eye.y - 100, 0)` and then put at y = 0, as the program does.
    pub fn update(&mut self, eye: Vec3, forward: Vec3, planes: &[Vec4; 6]) {
        let h = (eye.y - 100.0).min(0.0);
        let [near, far, left, right, top, bottom] = *planes;
        // FUN_0040a920: where two planes cross the plane y = h.
        let ground = |p: Vec4, q: Vec4| -> Vec3 {
            let z =
                ((p.w * q.x - q.w * p.x) + (p.y * q.x - q.y * p.x) * h) / (q.z * p.x - p.z * q.x);
            let x = -((h * q.y + z * q.z + q.w) / q.x);
            Vec3::new(x, h, z)
        };
        // FUN_0040ac60: the top plane's crossing, unless the far plane's is nearer or
        // the top's is behind.
        let far_edge = |side: Vec4| {
            let a = ground(top, side);
            let b = ground(far, side);
            let da = (a - eye).dot(forward);
            let p = if (b - eye).dot(forward) < da || da < 0.0 {
                b
            } else {
                a
            };
            Vec3::new(p.x, 0.0, p.z)
        };
        let flat = |p: Vec3| Vec3::new(p.x, 0.0, p.z);
        let mut near_l = flat(ground(bottom, left));
        let mut near_r = flat(ground(bottom, right));
        let mut far_l = far_edge(left);
        let mut far_r = far_edge(right);
        let d = (far_l - near_l) + (far_r - near_r);
        let dir = d * (1.0 / d.length()) * 50.0;
        let tilt = forward.x * forward.x + forward.z * forward.z;
        // FUN_00403440 with FUN_00403330: move an edge while any of 100 points along it,
        // as the waves place them, is inside both planes.
        let mut line = [Vec3::ZERO; 100];
        let mut shows = |o: &Ocean, a: Vec3, b: Vec3, p: Vec4, q: Vec4| {
            let step = [(b.x - a.x) * 0.010_101_01, (b.z - a.z) * 0.010_101_01];
            o.row(a.x, a.z, step, &mut line);
            line.iter()
                .any(|w| w.dot(p.truncate()) + p.w > 0.0 && w.dot(q.truncate()) + q.w > 0.0)
        };
        for _ in 0..1000 {
            if !shows(self, near_l, near_r, bottom, near) {
                break;
            }
            near_l -= dir;
            near_r -= dir;
        }
        for _ in 0..1000 {
            if !shows(self, far_l, far_r, top, far) {
                break;
            }
            far_l += dir;
            far_r += dir;
        }
        // FUN_0040ad20 with FUN_00403260: widen a side while any of 100 points along it
        // is inside that side's plane.
        let side_shows = |o: &Ocean, a: Vec3, b: Vec3, p: Vec4| {
            (0..100).any(|i| {
                let mut s = i as f32 * 0.009_900_99;
                s = (s - s * s) * tilt + s;
                let w = o.displaced((b.x - a.x) * s + a.x, (b.z - a.z) * s + a.z);
                w.dot(p.truncate()) + p.w > 0.0
            })
        };
        let out_r = (far_r - far_l) * 0.01;
        let out_rn = (near_r - near_l) * 0.01;
        if right.truncate().dot(out_r) < 0.0 && right.truncate().dot(out_rn) < 0.0 {
            for _ in 0..1000 {
                if !side_shows(self, far_r, near_r, right) {
                    break;
                }
                far_r += out_r;
                near_r += out_rn;
            }
        }
        let (out_l, out_ln) = (-out_r, -out_rn);
        if left.truncate().dot(out_l) < 0.0 && left.truncate().dot(out_ln) < 0.0 {
            for _ in 0..1000 {
                if !side_shows(self, far_l, near_l, left) {
                    break;
                }
                far_l += out_l;
                near_l += out_ln;
            }
        }
        self.lay(eye, forward, far_l, far_r, near_l, near_r);
        self.shade();
    }

    /// `FUN_004037f0`: rows spaced evenly in the angle seen from the camera.
    fn lay(&mut self, eye: Vec3, fwd: Vec3, near_l: Vec3, near_r: Vec3, far_l: Vec3, far_r: Vec3) {
        struct Edge {
            dir: Vec3,
            foot: Vec3,
            dist: f32,
            a0: f32,
            a1: f32,
        }
        let edge = |n: Vec3, f: Vec3| {
            let dir = (n - f).normalize_or_zero();
            let foot = dir * (eye - f).dot(dir) + f;
            let dist = (eye - foot).length();
            let a0 = dist.atan2((f - foot).dot(dir));
            let a1 = dist.atan2((n - foot).dot(dir));
            Edge {
                dir,
                foot,
                dist,
                a0,
                a1,
            }
        };
        let l = edge(near_l, far_l);
        let r = edge(near_r, far_r);
        let tilt = fwd.x * fwd.x + fwd.z * fwd.z;
        let (w, h) = (self.width, self.height);
        for row in 0..h {
            let mut s = row as f32 / (h - 1) as f32;
            s = (s - s * s) * tilt + s;
            let tl = ((l.a1 - l.a0) * s + l.a0 - 1.570_796_4).tan() * l.dist;
            let tr = ((r.a1 - r.a0) * s + r.a0 - 1.570_796_4).tan() * r.dist;
            let a = l.foot - l.dir * tl;
            let b = r.foot - r.dir * tr;
            let step = [(b.x - a.x) / (w - 1) as f32, (b.z - a.z) / (w - 1) as f32];
            let mut line = vec![Vec3::ZERO; w];
            self.row(a.x, a.z, step, &mut line);
            for (col, p) in line.into_iter().enumerate() {
                let pt = &mut self.points[row * w + col];
                pt.pos = p;
                pt.base = [a.x + step[0] * col as f32, a.z + step[1] * col as f32];
            }
        }
    }

    /// `FUN_00402960`: normals from the neighbours; chop where the surface folds more
    /// than foaminess allows; the wake behind the bow.
    fn shade(&mut self) {
        let (w, h) = (self.width, self.height);
        let foam = 2.0 - (1.0 - self.foaminess).powf(5.0);
        let t30 = self.time as f32 * 30.0;
        let bow_z = 80.0 + t30;
        let stern_z = t30 - 200.0;
        let pos: Vec<Vec3> = self.points.iter().map(|p| p.pos).collect();
        let fold = |a: Vec3, b: Vec3| {
            let d = a.dot(b);
            d.abs() * d / (a.length_squared() * b.length_squared())
        };
        for row in 0..h {
            let up = if row == 0 { row } else { row - 1 };
            let down = if row < h - 1 { row + 1 } else { row };
            for col in 0..w {
                let i = row * w + col;
                let left = pos[row * w + col - usize::from(col != 0)];
                let right = pos[row * w + col + usize::from(col < w - 1)];
                let u = pos[up * w + col];
                let d = pos[down * w + col];
                let n = (right - left).cross(d - u);
                let p = pos[i];
                let chop = (fold(p - right, p - left) + fold(p - d, p - u) + foam) * 100.0;
                let mut chop = chop;
                let x = p.x.abs();
                let v1 = x * 3.0 + p.z - bow_z;
                let v2 = x * 5.0 + p.z - stern_z;
                if p.z < bow_z - 30.0 {
                    if v1.abs() < 100.0 {
                        chop += (100.0 - v1) * (1.0 / x) * 20.0;
                    } else if v2.abs() < 100.0 {
                        chop += (100.0 - v2) * (1.0 / x) * 5.0;
                    }
                }
                let pt = &mut self.points[i];
                pt.normal = n.normalize_or_zero();
                pt.chop = chop;
            }
        }
    }
}

/// The six planes of a view-projection matrix (OpenGL clip space), inside positive,
/// normalised, in the camera's order: near, far, left, right, top, bottom.
pub fn frustum(view_proj: glam::Mat4) -> [Vec4; 6] {
    let r = [
        view_proj.row(0),
        view_proj.row(1),
        view_proj.row(2),
        view_proj.row(3),
    ];
    let n = |p: Vec4| p / p.truncate().length();
    [
        n(r[3] + r[2]),
        n(r[3] - r[2]),
        n(r[3] + r[0]),
        n(r[3] - r[0]),
        n(r[3] - r[1]),
        n(r[3] + r[1]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rand_matches_msvc() {
        let mut r = Rand::new(1);
        assert_eq!([r.next(), r.next(), r.next()], [41, 18467, 6334]);
    }

    #[test]
    fn waves_cover_the_range() {
        let mut r = Rand::new(7);
        let o = Ocean::new(&mut r, 0.5, 2.0, (20.0, 5000.0), 45, (150, 150));
        let len = |w: &Wave| 2.0 * PI / (w.k[0].hypot(w.k[1]));
        assert!(o.waves.iter().all(|w| (19.9..5001.0).contains(&len(w))));
        assert!(
            o.waves
                .windows(2)
                .all(|p| len(&p[0]) <= len(&p[1]) * 1.0001)
        );
    }

    #[test]
    fn height_inverts_displacement() {
        let mut r = Rand::new(3);
        let o = Ocean::new(&mut r, 0.5, 2.0, (20.0, 5000.0), 45, (8, 8));
        let p = o.displaced(120.0, -40.0);
        assert!((o.height_at(p.x, p.z) - p.y).abs() < 1.0);
    }
}
