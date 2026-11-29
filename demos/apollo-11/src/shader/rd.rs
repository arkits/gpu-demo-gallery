//! Little-endian reader over a byte slice. Reads past the end yield zero and set
//! `bad`, so loaders can check once at the end.

pub struct Rd<'a> {
    pub d: &'a [u8],
    pub p: usize,
    pub bad: bool,
}

#[allow(dead_code)]
impl<'a> Rd<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Rd {
            d,
            p: 0,
            bad: false,
        }
    }
    pub fn at(d: &'a [u8], p: usize) -> Self {
        Rd { d, p, bad: false }
    }
    pub fn bytes(&mut self, n: usize) -> &'a [u8] {
        if self.p + n > self.d.len() {
            self.bad = true;
            self.p = self.d.len();
            return &[];
        }
        let s = &self.d[self.p..self.p + n];
        self.p += n;
        s
    }
    pub fn u8(&mut self) -> u8 {
        self.bytes(1).first().copied().unwrap_or(0)
    }
    pub fn u16(&mut self) -> u16 {
        let b = self.bytes(2);
        if b.len() < 2 {
            0
        } else {
            u16::from_le_bytes([b[0], b[1]])
        }
    }
    pub fn u32(&mut self) -> u32 {
        let b = self.bytes(4);
        if b.len() < 4 {
            0
        } else {
            u32::from_le_bytes(b.try_into().unwrap())
        }
    }
    pub fn i32(&mut self) -> i32 {
        self.u32() as i32
    }
    pub fn u64(&mut self) -> u64 {
        let lo = self.u32() as u64;
        lo | (self.u32() as u64) << 32
    }
    pub fn f32(&mut self) -> f32 {
        f32::from_bits(self.u32())
    }
    pub fn fs<const N: usize>(&mut self) -> [f32; N] {
        std::array::from_fn(|_| self.f32())
    }
    pub fn count(&mut self) -> usize {
        let n = self.u32() as usize;
        // Every element takes at least a byte; a larger count is corrupt.
        if n > self.d.len() - self.p.min(self.d.len()) {
            self.bad = true;
            return 0;
        }
        n
    }
    pub fn list<T>(&mut self, mut f: impl FnMut(&mut Self) -> T) -> Vec<T> {
        let n = self.count();
        (0..n).map(|_| f(self)).collect()
    }
    /// u32 length and that many bytes.
    pub fn blob(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.bytes(n)
    }
    pub fn string(&mut self) -> String {
        String::from_utf8_lossy(self.blob()).into_owned()
    }
    pub fn mat4(&mut self) -> glam::Mat4 {
        glam::Mat4::from_cols_array(&self.fs::<16>())
    }
    pub fn done(&self) -> bool {
        !self.bad && self.p == self.d.len()
    }
}
