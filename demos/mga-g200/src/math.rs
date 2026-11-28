//! ALIBI's math, as Matrox.exe does it: row vectors, 3x3 rotation followed by
//! a translation (`v' = v * R + t`), quaternions stored (x, y, z, w).

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3(pub f32, pub f32, pub f32);

impl V3 {
    pub const ZERO: V3 = V3(0.0, 0.0, 0.0);
    pub fn dot(self, o: V3) -> f32 {
        self.0 * o.0 + self.1 * o.1 + self.2 * o.2
    }
    pub fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn scale(self, k: f32) -> V3 {
        V3(self.0 * k, self.1 * k, self.2 * k)
    }
    /// FUN_00411400 / FUN_10043a80: `self x o`.
    pub fn cross(self, o: V3) -> V3 {
        V3(
            o.2 * self.1 - self.2 * o.1,
            o.0 * self.2 - self.0 * o.2,
            self.0 * o.1 - o.0 * self.1,
        )
    }
    pub fn norm(self) -> V3 {
        self.scale(1.0 / self.len())
    }
    pub fn get(self, i: usize) -> f32 {
        [self.0, self.1, self.2][i]
    }
}

impl std::ops::Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        V3(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
}
impl std::ops::Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        V3(self.0 - o.0, self.1 - o.1, self.2 - o.2)
    }
}
impl std::ops::Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        V3(-self.0, -self.1, -self.2)
    }
}

/// Twelve floats as at node+0x20: rows r[0..9], translation t.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct M34 {
    pub r: [f32; 9],
    pub t: V3,
}

impl Default for M34 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl M34 {
    pub const IDENTITY: M34 = M34 {
        r: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        t: V3::ZERO,
    };
    pub fn row(&self, i: usize) -> V3 {
        V3(self.r[i * 3], self.r[i * 3 + 1], self.r[i * 3 + 2])
    }
    pub fn set_row(&mut self, i: usize, v: V3) {
        self.r[i * 3] = v.0;
        self.r[i * 3 + 1] = v.1;
        self.r[i * 3 + 2] = v.2;
    }
    /// `p * R + t` (FUN_10043920).
    pub fn apply(&self, p: V3) -> V3 {
        let r = &self.r;
        V3(
            p.0 * r[0] + p.1 * r[3] + p.2 * r[6] + self.t.0,
            p.0 * r[1] + p.1 * r[4] + p.2 * r[7] + self.t.1,
            p.0 * r[2] + p.1 * r[5] + p.2 * r[8] + self.t.2,
        )
    }
    pub fn rotate(&self, p: V3) -> V3 {
        let r = &self.r;
        V3(
            p.0 * r[0] + p.1 * r[3] + p.2 * r[6],
            p.0 * r[1] + p.1 * r[4] + p.2 * r[7],
            p.0 * r[2] + p.1 * r[5] + p.2 * r[8],
        )
    }
    /// 3x3 product `a * b`.
    pub fn mul3(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
        let mut o = [0.0; 9];
        for i in 0..3 {
            for j in 0..3 {
                o[i * 3 + j] = a[i * 3] * b[j] + a[i * 3 + 1] * b[3 + j] + a[i * 3 + 2] * b[6 + j];
            }
        }
        o
    }
    /// World of a child (FUN_00413390): `local * parent`.
    pub fn compose(local: &M34, parent: &M34) -> M34 {
        M34 {
            r: Self::mul3(&local.r, &parent.r),
            t: parent.apply(local.t),
        }
    }
    pub fn transpose3(r: &[f32; 9]) -> [f32; 9] {
        [r[0], r[3], r[6], r[1], r[4], r[7], r[2], r[5], r[8]]
    }
    /// FUN_0040f280: rotation from three angles; translation zeroed.
    pub fn euler(a: f32, b: f32, c: f32) -> M34 {
        let (sb, cb) = b.sin_cos();
        let (sa, ca) = a.sin_cos();
        let (sc, cc) = c.sin_cos();
        let f6 = sb * ca;
        M34 {
            r: [
                cc * cb,
                sc * cb,
                -sb,
                sb * sa * cc - sc * ca,
                cc * ca + sb * sa * sc,
                cb * sa,
                sc * sa + f6 * cc,
                f6 * sc - cc * sa,
                cb * ca,
            ],
            t: V3::ZERO,
        }
    }
    /// FUN_00406180: `this = m * this` (rotation only).
    pub fn pre_rotate(&mut self, m: &M34) {
        self.r = Self::mul3(&m.r, &self.r);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat(pub f32, pub f32, pub f32, pub f32);

impl Quat {
    pub const IDENTITY: Quat = Quat(0.0, 0.0, 0.0, 1.0);
    fn norm4(self) -> f32 {
        // FUN_00459d20
        let n = (self.0 * self.0 + self.3 * self.3 + self.2 * self.2 + self.1 * self.1).sqrt();
        if n == 0.0 { 1.0 } else { n }
    }
    /// FUN_00459dd0: normalised dot product.
    pub fn cosine(self, o: Quat) -> f32 {
        (self.0 * o.0 + o.3 * self.3 + o.2 * self.2 + o.1 * self.1) / (o.norm4() * self.norm4())
    }
    /// FUN_0045a430: from axis and angle (radians).
    pub fn axis_angle(axis: V3, angle: f32) -> Quat {
        let (s, c) = (angle * 0.5).sin_cos();
        Quat(s * axis.0, axis.1 * s, axis.2 * s, c)
    }
    /// FUN_00449630: `self (*) p`, as the keyframe reader accumulates.
    pub fn mul(self, p: Quat) -> Quat {
        let (a, b, c, d) = (self.0, self.1, self.2, self.3);
        let (x, y, z, w) = (p.0, p.1, p.2, p.3);
        Quat(
            (z * b + a * w + x * d) - c * y,
            (y * d + b * w + x * c) - a * z,
            (z * d + c * w + a * y) - x * b,
            ((w * d - x * a) - b * y) - c * z,
        )
    }
    /// FUN_00459b80: conjugate over squared length.
    pub fn inverse(self) -> Quat {
        let mut n = self.0 * self.0 + self.3 * self.3 + self.2 * self.2 + self.1 * self.1;
        if n == 0.0 {
            n = 1.0;
        }
        let f = -1.0 / n;
        Quat(f * self.0, f * self.1, f * self.2, -(f * self.3))
    }
    /// FUN_00459e50: log(inverse(self) * q).
    pub fn log_between(self, q: Quat) -> Quat {
        let l = self.inverse();
        let (lx, ly, lz, lw) = (l.0 as f64, l.1 as f64, l.2 as f64, l.3 as f64);
        let (qx, qy, qz, qw) = (q.0 as f64, q.1 as f64, q.2 as f64, q.3 as f64);
        let f5 = (lw * qx + lx * qw + ly * qz) - lz * qy;
        let f6 = (lz * qx + ly * qw + lw * qy) - lx * qz;
        let f4 = (lz * qw + lx * qy + lw * qz) - ly * qx;
        let f1 = f4 as f32;
        let f2 = (f4 * f1 as f64 + f6 * f6 + f5 * f5).sqrt() as f32;
        let f3 = self.0 * self.0 + self.3 * self.3 + self.2 * self.2 + self.1 * self.1;
        let mut a = if f3 == 0.0 {
            6.283_185_5f64
        } else {
            (f2 as f64).atan2(f3 as f64)
        };
        if f2 != 0.0 {
            a /= f2 as f64;
        }
        Quat((f5 * a) as f32, (f6 * a) as f32, (f1 as f64 * a) as f32, 0.0)
    }
    /// FUN_00459ca0: log of a unit quaternion.
    pub fn log(self) -> Quat {
        let a = if self.3 == 0.0 {
            6.283_185_5f64
        } else {
            let v = (self.0 as f64).powi(2) + (self.2 as f64).powi(2) + (self.1 as f64).powi(2);
            v.sqrt().atan2(self.3 as f64)
        };
        Quat(
            (a * self.0 as f64) as f32,
            (a * self.1 as f64) as f32,
            (a * self.2 as f64) as f32,
            0.0,
        )
    }
    /// FUN_00459c20.
    pub fn exp(self) -> Quat {
        let t = ((self.0 as f64).powi(2) + (self.2 as f64).powi(2) + (self.1 as f64).powi(2)).sqrt();
        let s = if t <= -1.889_096_6e26 { 1.0 } else { t.sin() / t };
        let s = if t == 0.0 { 1.0 } else { s };
        Quat(
            (s * self.0 as f64) as f32,
            (s * self.1 as f64) as f32,
            (s * self.2 as f64) as f32,
            t.cos() as f32,
        )
    }
    /// FUN_00459fe0 with no extra spins.
    pub fn slerp(a: Quat, b: Quat, t: f32) -> Quat {
        let mut c = a.cosine(b);
        let mut sign = 1.0f32;
        if c < 0.0 {
            c = -c;
            sign = -1.0;
        }
        let (fa, fb);
        if 1.0 - c >= 1.192_092_9e-7 {
            let th = (c as f64).acos();
            let s = th.sin();
            let f1 = th as f32 * t;
            fb = ((f1 as f64).sin() / s as f32 as f64) as f32;
            fa = ((th - f1 as f64).sin() / s) as f32;
        } else {
            fa = (1.0 - t as f64) as f32;
            fb = t;
        }
        let k = sign * fb;
        Quat(
            k * b.0 + fa * a.0,
            b.1 * k + a.1 * fa,
            b.2 * k + a.2 * fa,
            b.3 * k + a.3 * fa,
        )
    }
    /// FUN_0045a3c0.
    pub fn squad(p: Quat, a: Quat, b: Quat, q: Quat, t: f32) -> Quat {
        let l = Self::slerp(p, q, t);
        let m = Self::slerp(a, b, t);
        let h = (1.0 - t) * t;
        Self::slerp(l, m, h + h)
    }
    /// FUN_0045a470: rotation rows; translation left zero.
    pub fn matrix(self) -> M34 {
        let n = self.0 * self.0 + self.3 * self.3 + self.2 * self.2 + self.1 * self.1;
        let s = if n == 0.0 { 1.0 } else { 2.0 / n };
        let (x, y, z, w) = (self.0, self.1, self.2, self.3);
        let f8 = s * y;
        let f9 = s * z;
        let f10 = f8 * y;
        let f4 = s * x * w;
        let f5 = f8 * w;
        let f6 = f9 * w;
        let f11 = 1.0 - s * x * x;
        let f3 = f9 * y;
        let f7 = f9 * z;
        M34 {
            r: [
                (1.0 - f10) - f7,
                f8 * x + f6,
                f9 * x - f5,
                f8 * x - f6,
                f11 - f7,
                f3 + f4,
                f9 * x + f5,
                f3 - f4,
                f11 - f10,
            ],
            t: V3::ZERO,
        }
    }
}
