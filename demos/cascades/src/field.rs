//! The rock's density-field parameters: the block at slice-manager+0x54
//! (0x4780a0 makes it at random, presets store it raw as ROCK_METADATA), the
//! constant buffer `g_FieldDataCB` made from it (0x404530), and the pillar
//! positions of each thin slice (0x478dd0).
use crate::rng::Rand;

/// Byte offsets below are relative to the struct 0x4780a0 fills (slice
/// manager + 0x30); the stored block starts at 0x24.
pub const META_START: usize = 0x24;
pub const META_LEN: usize = 0x640;

#[derive(Clone, Debug)]
pub struct Field {
    /// Floats (and one int) from 0x24 to 0x524, indexed by (offset - 0x24) / 4.
    pub w: Vec<f32>,
    /// 0x14: 2 / gridsize (0x403950), not stored in presets.
    pub slice_step: f32,
}

impl Field {
    pub fn at(&self, off: usize) -> f32 {
        self.w[(off - META_START) / 4]
    }
    fn set(&mut self, off: usize, v: f32) {
        self.w[(off - META_START) / 4] = v;
    }
    fn set_f64(&mut self, off: usize, v: f64) {
        self.set(off, v as f32);
    }
    pub fn pillars(&self) -> i32 {
        self.at(0x38).to_bits() as i32
    }
    pub fn rand_table(&self, i: usize) -> f32 {
        self.at(0x124 + 4 * i)
    }

    pub fn new(grid: u32) -> Self {
        Self {
            w: vec![0.0; (0x524 - META_START) / 4],
            slice_step: 2.0 / grid as f32,
        }
    }

    /// From a preset's ROCK_METADATA (0x640 bytes, or 0x500 before version 3).
    pub fn from_meta(grid: u32, meta: &[u8]) -> Self {
        let mut f = Self::new(grid);
        for (i, c) in meta.chunks_exact(4).take(f.w.len()).enumerate() {
            f.w[i] = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        }
        f
    }

    /// 0x4780a0, from the disassembly: x87 arithmetic in double precision,
    /// rounded to float where it is stored.
    pub fn random(grid: u32, r: &mut Rand) -> Self {
        let mut f = Self::new(grid);
        for i in 0..256 {
            f.set_f64(0x124 + 4 * i, r.unit_rock());
        }
        f.set_f64(0x24, r.unit_rock() * 15.0);
        f.set(0x28, -0.17);
        f.set(0x2c, 3.5714285);
        f.set(0x30, 0.1);
        f.set(0x34, f32::from_bits(0x3e07c84c)); // 0.1326 as the exe stores it
        let n = if r.unit_rock() < 0.2 { 2 } else { 3 };
        f.set(0x38, f32::from_bits(n as u32));
        let a = r.unit_rock();
        let b = r.unit_rock();
        f.set_f64(0x3c, (b + a) * 0.5 * 0.699999988079071);
        let x = r.unit_rock() as f32;
        f.set_f64(
            0x40,
            f64::from(x).powf(f64::from(0.17f32)) as f32 as f64 * 0.22500000894069672,
        );
        f.set_f64(
            0x44,
            (r.unit_rock() * 0.20000000298023224 + 0.8999999761581421) * 6.299999713897705,
        );
        let x = r.unit_rock() as f32;
        f.set_f64(
            0x48,
            f64::from(x).powf(f64::from(0.1f32)) as f32 as f64 * 0.00860000029206276,
        );
        f.set(0x4c, 0.05);
        f.set(0x50, 0.013);
        f.set(0x54, 2.0);
        f.set(0x58, 0.6);
        f.set(0x5c, 0.7);
        let x = r.unit_rock() as f32;
        f.set_f64(
            0x60,
            f64::from(f64::from(x).powf(f64::from(1.3f32)) as f32) * 9.0 + 3.0,
        );
        let x = r.unit_rock() as f32;
        let p = f64::from(x).powf(3.5) as f32;
        let y = r.unit_rock() as f32;
        let q = f64::from(y).powf(8.0) as f32;
        f.set_f64(0x64, f64::from(q) * 1.0 + f64::from(p) * 2.5);
        let t = (7.0 - f64::from(f.at(0x60)) * 0.3499999940395355) as f32;
        let lim = f64::from(t) / f64::from(f.at(0x60));
        if lim <= f64::from(f.at(0x64)) {
            f.set_f64(0x64, lim);
        }
        f.set(0x68, 1.413);
        f.set(0x6c, 1.21);
        f.set(0x70, f32::from_bits(0x3f15c290)); // 0.585 as the exe stores it
        let x = r.unit_rock() as f32;
        let holes: [f32; 4] = if f64::from(x) < 0.4000000059604645 {
            [1.0, 1.0, 1.0, 0.0]
        } else if f64::from(x) < 0.6000000238418579 {
            [1.5, 0.24, 1.5, 1.0]
        } else if f64::from(x) < 0.800000011920929 {
            [0.31, 1.9, 0.31, 1.0]
        } else {
            let mut v = [0f32; 4];
            for item in v.iter_mut().take(3) {
                *item = if r.unit_rock() < 0.5 {
                    (r.unit_rock() * 0.20000000298023224 + 0.20000000298023224) as f32
                } else {
                    (r.unit_rock() * 0.5 + 1.5) as f32
                };
            }
            let y = r.unit_rock() as f32;
            let k = f64::from(y) * 3.0 - 1.0;
            v[3] = k.clamp(0.0, 1.0) as f32;
            v
        };
        for (i, h) in holes.iter().enumerate() {
            f.set(0x104 + 4 * i, *h);
        }
        let a = r.unit_rock();
        let b = r.unit_rock();
        f.set_f64(0x114, b * a);
        f.set_f64(0x118, r.unit_rock() * 2.0 - 1.0);
        f.set(0x11c, 1.0);
        f.set_f64(0x120, r.unit_rock() * 1.7000000476837158 + 3.5);
        let flat = r.unit_rock() < 0.20000000298023224;
        let a0 = (r.unit_rock() * 0.10000000149011612 + 0.8999999761581421) as f32;
        let mut amp = a0;
        f.set(0x100, 0.0);
        let c1 = r.unit_rock() * 0.14000000059604645 + 1.0800000429153442;
        let c = (r.unit_rock() * 0.15000000596046448 + c1) as f32;
        for i in 0..4usize {
            let pw = f64::from(c).powi(i as i32) as f32;
            f.set_f64(0x74 + 4 * i, f64::from(pw) * f64::from(amp));
            let mut rot = [0f32; 3];
            for v in &mut rot {
                *v = (r.unit_rock() * 6.28000020980835) as f32;
            }
            let mut sc = [0f32; 3];
            for v in &mut sc {
                let t = r.unit_rock() * 2.0;
                let t = r.unit_rock() * t;
                *v = (r.unit_rock() * t + 0.8999999761581421) as f32;
            }
            if flat && i == 2 {
                rot = [0.0; 3];
                sc = [1.0, 3.0, 1.0];
            }
            for k in 0..3 {
                f.set(0xc4 + 12 * i + 4 * k, rot[k]);
                f.set_f64(
                    0x88 + 12 * i + 4 * k,
                    (1.0 / f64::from(amp)) * f64::from(sc[k]),
                );
            }
            f.set_f64(0x100, f64::from(f.at(0x100)) + f64::from(amp));
            let half = 0.5f64.powi(i as i32) as f32;
            let k = f64::from(a0) * f64::from(half);
            amp = ((r.unit_rock() * 0.1599999964237213 + 0.9200000166893005) * k) as f32;
        }
        f.set_f64(0x100, 1.0 / f64::from(f.at(0x100)));
        f
    }

    /// The constants of `g_FieldDataCB` in the shader's packing: one float4
    /// register per scalar and vector, five each for the per-octave arrays,
    /// then m_rand[64]. Matches `FieldData` in shaders/field.wgsl.
    pub fn constants(&self) -> Vec<[f32; 4]> {
        let s = |o: usize| [self.at(o), 0.0, 0.0, 0.0];
        let mut v = vec![
            s(0x24),
            s(0x28),
            s(0x2c),
            s(0x30),
            s(0x34),
            s(0x3c),
            s(0x40),
            s(0x44),
            s(0x48),
            s(0x4c),
            s(0x50),
            [self.at(0x54), self.at(0x58), self.at(0x5c), 0.0],
            s(0x60),
            s(0x64),
            s(0x68),
            s(0x6c),
            s(0x70),
        ];
        for i in 0..5 {
            v.push(s(0x74 + 4 * i));
        }
        for i in 0..5 {
            let o = 0x88 + 12 * i;
            v.push([self.at(o), self.at(o + 4), self.at(o + 8), 0.0]);
        }
        for i in 0..5 {
            let o = 0xc4 + 12 * i;
            v.push([self.at(o), self.at(o + 4), self.at(o + 8), 0.0]);
        }
        v.push(s(0x100));
        v.push([
            self.at(0x104),
            self.at(0x108),
            self.at(0x10c),
            self.at(0x110),
        ]);
        v.push(s(0x114));
        v.push(s(0x118));
        v.push(s(0x11c));
        v.push(s(0x120));
        for i in 0..64 {
            let o = 0x124 + 16 * i;
            v.push([self.at(o), self.at(o + 4), self.at(o + 8), self.at(o + 12)]);
        }
        v
    }

    /// 0x478dd0: up to four pillar centres (x, z) for thin slice `slice`; the
    /// first hollows the column, the others add rock. Unused ones are at 999.
    pub fn pillar_centres(&self, slice: i32) -> [[f32; 2]; 4] {
        let b = |k: usize| f64::from(self.rand_table(k));
        let t = (f64::from(slice) * f64::from(self.slice_step) + f64::from(self.at(0x24))) as f32;
        let t = f64::from(t);
        let mut out = [[0f32; 2]; 4];
        for i in 0..4 {
            let sign = if b(37 + i) > 0.5 { 1.0 } else { -1.0 };
            let s = (((b(48 + 3 * i) + b(49 + 2 * i)) * 0.800000011920929 + 0.800000011920929)
                * 0.11999999731779099
                * sign) as f32;
            let s = f64::from(s);
            let a1 = (t * s * 4.800000190734863 + b(31 + i) * 6.28000020980835) as f32;
            let c1 = f64::from(a1).cos() as f32;
            let a2 = (b(34 + i) * 6.28000020980835
                + (b(32 + i) * 0.44999998807907104
                    + (b(37 + i) * 0.44999998807907104 + 0.10000000149011612))
                    * (s * t * 55.70000076293945)) as f32;
            let mut x = (f64::from(c1) * 0.4000000059604645
                + f64::from(f64::from(a2).cos() as f32) * 0.10000000149011612)
                as f32;
            let s1 = f64::from(a1).sin() as f32;
            let a3 = (b(35 + i) * 6.28000020980835
                + (b(30 + i) * 0.44999998807907104
                    + (b(36 + i) * 0.44999998807907104 + 0.10000000149011612))
                    * (s * t * 55.70000076293945)) as f32;
            let mut z = (f64::from(s1) * 0.4000000059604645
                + f64::from(f64::from(a3).cos() as f32) * 0.10000000149011612)
                as f32;
            if i == 0 {
                x = (f64::from(x) * 0.800000011920929) as f32;
                z = (f64::from(z) * 0.800000011920929) as f32;
            } else {
                let len = (f64::from(z) * f64::from(z) + f64::from(x) * f64::from(x)) as f32;
                let len = f64::from(len).sqrt() as f32;
                x = (0.4000000059604645 / f64::from(len) * f64::from(x)) as f32;
                z = (0.4000000059604645 / f64::from(len) * f64::from(z)) as f32;
                if i as i32 > self.pillars() {
                    x = 999.0;
                }
            }
            out[i] = [x, z];
        }
        out
    }
}
