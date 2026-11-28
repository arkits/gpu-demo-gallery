//! The C library's `rand` as the demo used it (MSVC: x = x*214013 + 2531011,
//! bits 16..30), and the demo's table of 8192 numbers made from 64 seeds
//! (0x41df10), which presets store.

#[derive(Clone, Debug)]
pub struct Rand(pub u32);

impl Rand {
    pub fn srand(&mut self, seed: u32) {
        self.0 = seed;
    }
    pub fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(214013).wrapping_add(2531011);
        ((self.0 >> 16) & 0x7fff) as i32
    }
    /// `(rand() % 19733) / 19733.0`, the form most of the demo uses.
    pub fn unit(&mut self) -> f64 {
        f64::from(self.next() % 0x4d16) / 19733.0
    }
    /// `(rand() % 13428) / 13428.0`, the form of the rock's own generator.
    pub fn unit_rock(&mut self) -> f64 {
        f64::from(self.next() % 0x3475) / 13428.0
    }
}

/// 0x41df10: reseeds from the 64 seeds every 157 draws; leaves the generator
/// where it ended.
pub fn table(seeds: &[u32; 64], rand: &mut Rand) -> Vec<f64> {
    let mut mix = [0u32; 17];
    let mut k = 0;
    let mut out = Vec::with_capacity(0x2000);
    for i in 0..0x2000 {
        if i % 0x9d == 0 {
            rand.srand(seeds[k] & 0x7fff);
            k = (k + 1) % 64;
        }
        let a = rand.next() as u32;
        let j = (rand.next() % 17) as usize;
        let b = mix[j];
        let v = rand.next() as u32;
        let j2 = (rand.next() % 17) as usize;
        mix[j2] = v;
        out.push(f64::from(a ^ b) / 32766.0);
    }
    out
}

/// 0x41e000: scrambles the bits of a timer reading into a seed.
pub fn scramble(p: u32) -> u32 {
    let b = |n: u32| (p >> n) & 1;
    (b(6) << 14)
        ^ (b(3) << 1)
        ^ (b(10) << 5)
        ^ (b(0) << 15)
        ^ (b(2) << 8)
        ^ (b(11) << 13)
        ^ (b(9) << 7)
        ^ (b(4) << 1)
        ^ (b(15) << 8)
        ^ (b(14) << 15)
        ^ (b(13) << 10)
        ^ (b(12) << 13)
        ^ b(11)
        ^ (b(10) << 2)
        ^ (b(9) << 5)
        ^ (b(8) << 1)
        ^ (b(7) << 6)
        ^ (b(6) << 12)
        ^ (b(5) << 14)
        ^ (b(4) << 9)
        ^ (b(3) << 3)
        ^ (b(2) << 4)
        ^ (b(1) << 11)
        ^ (b(0) << 7)
        ^ 0xcf83
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn msvc_rand() {
        let mut r = Rand(1);
        assert_eq!([r.next(), r.next(), r.next()], [41, 18467, 6334]);
    }
}
