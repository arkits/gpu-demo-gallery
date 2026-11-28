//! The two random generators of Matrox.exe.

/// MSVC `rand` (FUN_0044c8a0) and `srand` (FUN_0044c890).
#[derive(Clone, Debug)]
pub struct Rand(u32);

impl Default for Rand {
    fn default() -> Self {
        Rand(1)
    }
}

impl Rand {
    pub fn srand(&mut self, s: u32) {
        self.0 = s;
    }
    pub fn rand(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(0x343fd).wrapping_add(0x269ec3);
        ((self.0 >> 16) & 0x7fff) as i32
    }
    /// FUN_0040baf0: (rand() % 32000) / 32000.
    pub fn frand(&mut self) -> f32 {
        ((self.rand() % 32000) as f64 * 3.125_000_148_429_535e-5f32 as f64) as f32
    }
}

/// FUN_0040bf90 / FUN_0040bfc0: a multiply-xor generator folded twice by
/// fmod; callers fold the result once more.
#[derive(Clone, Debug)]
pub struct Rnd2 {
    x: i32,
}

impl Default for Rnd2 {
    fn default() -> Self {
        Rnd2 { x: 9_124_814 }
    }
}

impl Rnd2 {
    pub fn next(&mut self) -> f64 {
        let a: i32 = 13_145_141;
        let c: i32 = 15_815_871;
        let u = a.wrapping_mul(self.x) ^ c;
        self.x = u.wrapping_add(u % c);
        let v = self.x as f64;
        (v % 644_562.0) % 46_622.343_75
    }
    /// The caller's fold: `fmod(next(), m)`.
    pub fn fold(&mut self, m: f64) -> f64 {
        self.next() % m
    }
}

/// FUN_004010a0: a chaotic fold of a float.
#[derive(Clone, Debug)]
pub struct Rnd3(f32);

impl Default for Rnd3 {
    fn default() -> Self {
        Rnd3(59.528_442)
    }
}

impl Rnd3 {
    pub fn next(&mut self) -> f64 {
        let a = (self.0 as f64) % 100.0;
        let s = a * 1.731_376_767_158_508_3f32 as f64;
        self.0 = s as f32;
        s % 11.731_699_943_542_48
    }
}
