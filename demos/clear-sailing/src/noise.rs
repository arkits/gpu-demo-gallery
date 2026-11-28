//! `NVNoise` (constructor `FUN_00439ed0`): gradient noise whose tables come from
//! Numerical Recipes' `ran1` (`FUN_0043a0a0`) seeded with 1, and whose fade curve is a
//! table of `tanh` (`DAT_005c3660`). The smoke uses one octave of the 3D noise
//! (`DAT_005c0120`), the spray's rates three octaves of the 2D noise (`DAT_005bce48`).
use std::sync::OnceLock;

/// `ran1` with its 32-entry shuffle table (`FUN_0043a310`'s constants).
struct Ran1 {
    idum: i32,
    iy: i32,
    iv: [i32; 32],
}

impl Ran1 {
    const IA: i32 = 16807;
    const IM: i32 = 0x7fff_ffff;
    const IQ: i32 = 127_773;
    const IR: i32 = 2836;
    const NDIV: i32 = 0x0400_0000;
    const RNMX: f64 = f64::from_bits(0x3fef_ffff_bf93_5380);

    /// `FUN_0043a070`: the seed is stored negated, so the next draw starts afresh.
    fn seeded(seed: i32) -> Self {
        Self {
            idum: -seed,
            iy: 0,
            iv: [0; 32],
        }
    }

    fn reseed(&mut self, seed: i32) {
        self.idum = -seed;
    }

    fn turn(&mut self) {
        let k = self.idum / Self::IQ;
        self.idum = Self::IA.wrapping_mul(self.idum - k * Self::IQ) - Self::IR * k;
        if self.idum < 0 {
            self.idum += Self::IM;
        }
    }

    /// A number in [0, 1).
    fn next(&mut self) -> f64 {
        if self.idum < 1 || self.iy == 0 {
            self.idum = if self.idum < 0 { -self.idum } else { 1 };
            for j in (0..40).rev() {
                self.turn();
                if j < 32 {
                    self.iv[j] = self.idum;
                }
            }
            self.iy = self.iv[0];
        }
        self.turn();
        let j = (self.iy / Self::NDIV) as usize;
        self.iy = self.iv[j];
        self.iv[j] = self.idum;
        (self.iy as f64 * f64::from_bits(0x3e00_0000_0000_0000)).min(Self::RNMX)
    }
}

pub struct Tables {
    perm: [u8; 256],
    grad2: Vec<[f32; 2]>,
    grad3: Vec<[f32; 3]>,
    fade: Vec<f32>,
}

impl Tables {
    fn new() -> Self {
        // DAT_005c3660: 10001 steps from -0.5 to 0.5, the step added in single precision.
        let mut fade = Vec::with_capacity(10001);
        let mut x = -0.5f32;
        for _ in 0..=10000 {
            let t = (x * (x * x * 7.0 + 3.0)) as f64;
            let v = (((x + 29.146_07) / 29.146_07) as f64 + t.tanh()) * 0.5;
            fade.push(v.clamp(0.0, 1.0) as f32);
            x += 1.0e-4;
        }
        let mut r = Ran1::seeded(1);
        // FUN_004394a0: unit vectors around the circle.
        r.reseed(1);
        let mut grad2: Vec<[f32; 2]> = (0..256)
            .map(|_| {
                let a = r.next() as f32 * std::f32::consts::TAU;
                [a.cos(), a.sin()]
            })
            .collect();
        // FUN_00439860: unit vectors over the sphere.
        r.reseed(1);
        let mut grad3: Vec<[f32; 3]> = (0..256)
            .map(|_| {
                let a = r.next() as f32;
                let b = r.next() as f32;
                let s = ((1.0 - b) * b).sqrt() * 2.0;
                let t = a * std::f32::consts::TAU;
                [t.cos() * s, t.sin() * s, 1.0 - (b + b)]
            })
            .collect();
        // FUN_00439130: the permutation, shuffled with the same stream.
        let mut perm = [0u8; 256];
        for (i, p) in perm.iter_mut().enumerate() {
            *p = i as u8;
        }
        for i in (1..256).rev() {
            let t = perm[i];
            let j = ((r.next() * 256.0) as i64 & 0xff) as usize;
            perm[i] = perm[j];
            perm[j] = t;
        }
        // The tables repeat once more so that a gradient index may reach 511.
        for i in 0..258 {
            grad2.push(grad2[i]);
            grad3.push(grad3[i]);
        }
        Self {
            perm,
            grad2,
            grad3,
            fade,
        }
    }

    fn s(&self, f: f32) -> f32 {
        let k = (f * 10000.0) as i64;
        self.fade[k.clamp(0, 10000) as usize]
    }

    /// `FUN_00439960`.
    pub fn noise3(&self, x: f32, y: f32, z: f32, off: u16) -> f32 {
        let p = |i: usize| self.perm[i & 0xff] as usize;
        let (ix, iy, iz) = (x.floor(), y.floor(), z.floor());
        let (fx, fy, fz) = (x - ix, y - iy, z - iz);
        let o = off as i32;
        let bx = ((ix as i32 + o) & 0xff) as usize;
        let by = ((iy as i32 + o) & 0xff) as usize;
        let bz = ((iz as i32 + o) & 0xff) as usize;
        let bx1 = (bx + 1) & 0xff;
        let by1 = (by + 1) & 0xff;
        let bz1 = (bz + 1) & 0xff;
        let g = |i: usize, a: f32, b: f32, c: f32| {
            let v = self.grad3[i];
            a * v[0] + b * v[1] + c * v[2]
        };
        let c0 = p(by + p(bz));
        let c1 = p(by1 + p(bz));
        let c2 = p(by + p(bz1));
        let c3 = p(by1 + p(bz1));
        let (gx, gy, gz) = (fx - 1.0, fy - 1.0, fz - 1.0);
        let n000 = g(c0 + bx, fx, fy, fz);
        let n010 = g(c1 + bx, fx, gy, fz);
        let n100 = g(c0 + bx1, gx, fy, fz);
        let n110 = g(c1 + bx1, gx, gy, fz);
        let n001 = g(c2 + bx, fx, fy, gz);
        let n011 = g(c3 + bx, fx, gy, gz);
        let n101 = g(c2 + bx1, gx, fy, gz);
        let n111 = g(c3 + bx1, gx, gy, gz);
        let (sx, sy, sz) = (self.s(fx), self.s(fy), self.s(fz));
        let l = |t: f32, a: f32, b: f32| (b - a) * t + a;
        let a = l(sx, n000, n100);
        let c = l(sx, n001, n101);
        let ab = l(sy, a, l(sx, n010, n110));
        let cd = l(sy, c, l(sx, n011, n111));
        l(sz, ab, cd)
    }

    /// `FUN_00439530`.
    pub fn noise2(&self, x: f32, y: f32, off: u16) -> f32 {
        let p = |i: usize| self.perm[i & 0xff] as usize;
        let (ix, iy) = (x.floor(), y.floor());
        let (fx, fy) = (x - ix, y - iy);
        let o = off as i32;
        let cx = ((ix as i32 + o) & 0xff) as usize;
        let uy = (iy as i32 + o) as usize;
        let g = |i: usize, a: f32, b: f32| {
            let v = self.grad2[i & 0xff];
            a * v[0] + b * v[1]
        };
        let n00 = g(p(uy) + cx, fx, fy);
        let n01 = g(p(uy + 1) + cx, fx, fy - 1.0);
        let n10 = g(p(uy) + cx + 1, fx - 1.0, fy);
        let n11 = g(p(uy + 1) + cx + 1, fx - 1.0, fy - 1.0);
        let (sx, sy) = (self.s(fx), self.s(fy));
        let a = (n10 - n00) * sx + n00;
        let b = (n11 - n01) * sx + n01;
        (b - a) * sy + a
    }
}

pub fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(Tables::new)
}

/// Octaves (`FUN_00439db0`, `FUN_00439760`): lacunarity and gain 2, the first
/// amplitude from `FUN_00439320`, each octave's lattice offset by 5.
fn octaves(n: f32, mut f: impl FnMut(f32, u16) -> f32) -> f32 {
    let gain = 2.0f64;
    let first = ((gain - 1.0) * gain.powf(n as f64 - 1.0) / (gain.powf(n as f64) - 1.0)) as f32;
    let whole = n.floor();
    let rest = n - whole;
    let (mut amp, mut scale, mut off, mut sum) = (first, 1.0f32, 0u16, 0.0f32);
    for _ in 0..whole as i32 {
        sum += f(scale, off) * amp;
        off = off.wrapping_add(5);
        scale *= 2.0;
        amp /= 2.0;
    }
    if rest != 0.0 {
        sum += f(scale, off) * amp * rest;
    }
    sum
}

/// The smoke's noise (`DAT_005c0120`: one octave).
pub fn smoke3(p: glam::Vec3) -> f32 {
    let t = tables();
    octaves(1.0, |s, o| t.noise3(p.x * s, p.y * s, p.z * s, o))
}

/// The spray rates' noise (`DAT_005bce48`: three octaves, `FUN_0041d1c0`).
pub fn spray(x: f32, y: f32) -> f32 {
    let t = tables();
    octaves(3.0, |s, o| t.noise2(x * s, y * s, o))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ran1_matches_numerical_recipes() {
        // ran1 with idum = -1: the published first values.
        let mut r = Ran1::seeded(1);
        let v: Vec<f64> = (0..3).map(|_| r.next()).collect();
        assert!((v[0] - 0.415_999_7).abs() < 1e-6, "{v:?}");
    }

    #[test]
    fn fade_runs_from_zero_to_one() {
        let t = tables();
        assert!(t.s(0.0) < 0.01 && t.s(0.999) > 0.99);
        assert!((t.s(0.5) - 0.5).abs() < 0.01);
    }

    #[test]
    fn noise_is_bounded_and_zero_on_the_lattice() {
        let t = tables();
        assert!(t.noise3(3.0, 4.0, 5.0, 0).abs() < 1e-6);
        for i in 0..1000 {
            let f = i as f32 * 0.137;
            assert!(t.noise3(f, f * 0.7, f * 1.3, 0).abs() < 1.5);
            assert!(t.noise2(f, f * 0.3, 0).abs() < 1.5);
        }
    }
}
