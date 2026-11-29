//! Pictures in the demo's formats, rows in the order of the file (the engine's
//! own loader keeps TGA's bottom-up order: the logo shader, which skips the
//! D3D y flip, shows it upright), with every mip level, as D3DX10 would make them: those stored in the
//! file, or a box-filtered chain down to 1x1.
use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Four bytes a pixel, red first.
    Rgba8,
    /// Two bytes a pixel (R8G8 bump maps).
    Rg8,
    /// One byte a pixel.
    R8,
}

impl Kind {
    pub fn bytes(self) -> usize {
        match self {
            Kind::Rgba8 => 4,
            Kind::Rg8 => 2,
            Kind::R8 => 1,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub kind: Kind,
    /// Level 0 first.
    pub levels: Vec<Vec<u8>>,
}

impl Image {
    pub fn rgba(width: u32, height: u32, rgba: Vec<u8>) -> Self {
        Self {
            width,
            height,
            kind: Kind::Rgba8,
            levels: vec![rgba],
        }
    }

    pub fn level_size(&self, l: usize) -> (u32, u32) {
        ((self.width >> l).max(1), (self.height >> l).max(1))
    }

    /// Adds levels by averaging 2x2 blocks until 1x1.
    pub fn with_mips(mut self) -> Self {
        let n = self.kind.bytes();
        while self.level_size(self.levels.len() - 1) != (1, 1) {
            let l = self.levels.len() - 1;
            let (w, h) = self.level_size(l);
            let (w2, h2) = self.level_size(l + 1);
            let src = &self.levels[l];
            let at = |x: u32, y: u32, c: usize| {
                u32::from(src[(y.min(h - 1) * w + x.min(w - 1)) as usize * n + c])
            };
            let mut out = Vec::with_capacity((w2 * h2) as usize * n);
            for y in 0..h2 {
                for x in 0..w2 {
                    let (x0, y0) = (x * 2, y * 2);
                    let (x1, y1) = (
                        if w > 1 { x0 + 1 } else { x0 },
                        if h > 1 { y0 + 1 } else { y0 },
                    );
                    for c in 0..n {
                        let s = at(x0, y0, c) + at(x1, y0, c) + at(x0, y1, c) + at(x1, y1, c);
                        out.push(((s + 2) / 4) as u8);
                    }
                }
            }
            self.levels.push(out);
        }
        self
    }

    /// Only the first level.
    pub fn base(mut self) -> Self {
        self.levels.truncate(1);
        self
    }
}

pub fn read(name: &str, d: &[u8]) -> Result<Image, Error> {
    let r = if d.starts_with(b"DDS ") {
        dds(d)
    } else if name.to_ascii_lowercase().ends_with(".tga") {
        tga(d).map(Image::with_mips)
    } else {
        Err("unknown kind of picture".into())
    };
    r.map_err(|e| format!("{name}: {e}").into())
}

fn u32le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

/// DXT1, DXT5, and uncompressed files described by bit masks.
fn dds(d: &[u8]) -> Result<Image, Error> {
    let h = d.get(..128).ok_or("cut short")?;
    let (height, width) = (u32le(h, 12), u32le(h, 16));
    let mip_count = u32le(h, 28).max(1) as usize;
    let flags = u32le(h, 80);
    let four = &h[84..88];
    let mut at = 128;
    let mut levels = Vec::new();
    let mut kind = Kind::Rgba8;
    for l in 0..mip_count {
        let (w, hh) = ((width >> l).max(1), (height >> l).max(1));
        if flags & 4 != 0 {
            let step = match four {
                b"DXT1" => 8,
                b"DXT5" => 16,
                k => return Err(format!("kind {k:?}").into()),
            };
            let (bw, bh) = (w.div_ceil(4) as usize, hh.div_ceil(4) as usize);
            let blocks = d.get(at..at + bw * bh * step).ok_or("cut short")?;
            at += bw * bh * step;
            let mut rgba = vec![0; (w * hh) as usize * 4];
            for (i, b) in blocks.chunks_exact(step).enumerate() {
                let (bx, by) = (i % bw * 4, i / bw * 4);
                let tile = pixels(b);
                for (k, p) in tile.iter().enumerate() {
                    let (x, y) = (bx + k % 4, by + k / 4);
                    if x < w as usize && y < hh as usize {
                        let o = (y * w as usize + x) * 4;
                        rgba[o..o + 4].copy_from_slice(p);
                    }
                }
            }
            levels.push(rgba);
        } else {
            let bits = u32le(h, 88);
            let masks = [u32le(h, 92), u32le(h, 96), u32le(h, 100), u32le(h, 104)];
            let step = bits as usize / 8;
            let raw = d
                .get(at..at + (w * hh) as usize * step)
                .ok_or("cut short")?;
            at += (w * hh) as usize * step;
            let get = |p: &[u8], m: u32| {
                if m == 0 {
                    return None;
                }
                let mut v = 0u32;
                for (k, b) in p.iter().enumerate() {
                    v |= u32::from(*b) << (8 * k);
                }
                Some(((v & m) >> m.trailing_zeros()) as u8)
            };
            match (bits, masks) {
                // A8L8 loads as R8G8 (L red, A green), DXGI's equivalent.
                (16, [0xff, 0xff00, 0, 0] | [0xff, 0, 0, 0xff00]) => {
                    kind = Kind::Rg8;
                    levels.push(raw.to_vec());
                }
                (32, _) | (24, _) => {
                    let px = raw.chunks_exact(step).flat_map(|p| {
                        let c = masks.map(|m| get(p, m));
                        [
                            c[0].unwrap_or(0),
                            c[1].unwrap_or(0),
                            c[2].unwrap_or(0),
                            c[3].unwrap_or(255),
                        ]
                    });
                    levels.push(px.collect());
                }
                (8, _) => {
                    kind = Kind::R8;
                    levels.push(raw.to_vec());
                }
                k => return Err(format!("layout {k:?}").into()),
            }
        }
    }
    let img = Image {
        width,
        height,
        kind,
        levels,
    };
    Ok(if mip_count == 1 { img.with_mips() } else { img })
}

/// Sixteen pixels of a DXT1 block, or of a DXT5 block (alpha first).
fn pixels(b: &[u8]) -> [[u8; 4]; 16] {
    let (alphas, b) = b.split_at(b.len() - 8);
    let ends = [0, 2].map(|o| u32::from(u16::from_le_bytes([b[o], b[o + 1]])));
    let colors = ends.map(|c| {
        [
            (c >> 11) * 255 / 31,
            (c >> 5 & 63) * 255 / 63,
            (c & 31) * 255 / 31,
        ]
    });
    let le = |b: &[u8]| {
        let mut n = 0u64;
        for (k, &v) in b.iter().enumerate() {
            n |= u64::from(v) << (8 * k);
        }
        n
    };
    let codes = le(&b[4..]);
    let three = alphas.is_empty() && ends[0] <= ends[1];
    std::array::from_fn(|i| {
        let code = (codes >> (2 * i) & 3) as usize;
        let (part, all) = match three {
            true => ([0, 2, 1, 0][code], 2),
            false => ([0, 3, 1, 2][code], 3),
        };
        let mix =
            |c: usize| ((colors[0][c] * (all - part) + colors[1][c] * part + all / 2) / all) as u8;
        let mut alpha = 255;
        if let [a0, a1, bits @ ..] = alphas {
            let (a0, a1) = (u32::from(*a0), u32::from(*a1));
            alpha = match ((le(bits) >> (3 * i) & 7) as u32, a0 > a1) {
                (0, _) => a0,
                (1, _) => a1,
                (k, true) => ((8 - k) * a0 + (k - 1) * a1 + 3) / 7,
                (6, false) => 0,
                (7, false) => 255,
                (k, false) => ((6 - k) * a0 + (k - 1) * a1 + 2) / 5,
            };
        }
        match three && code == 3 {
            true => [0; 4],
            false => [mix(0), mix(1), mix(2), alpha as u8],
        }
    })
}

/// Types 2, 3 and 10 (run-length), 8, 24 or 32 bits; rows as stored.
fn tga(d: &[u8]) -> Result<Image, Error> {
    let h = d.get(..18).ok_or("cut short")?;
    let int = |o: usize| u32::from(u16::from_le_bytes([h[o], h[o + 1]]));
    let (width, height, bits, desc) = (int(12), int(14), h[16], h[17]);
    let step = usize::from(bits / 8);
    if h[1] != 0 || !matches!(h[2], 2 | 3 | 10 | 11) || !matches!(step, 1 | 3 | 4) {
        return Err(format!("kind {} {} {bits}", h[1], h[2]).into());
    }
    let count = width as usize * height as usize;
    let mut raw = Vec::with_capacity(count * step);
    let mut at = 18 + usize::from(h[0]);
    if h[2] >= 9 {
        while raw.len() < count * step {
            let c = *d.get(at).ok_or("cut short")?;
            at += 1;
            let n = usize::from(c & 127) + 1;
            if c & 128 != 0 {
                let p = d.get(at..at + step).ok_or("cut short")?;
                at += step;
                for _ in 0..n {
                    raw.extend_from_slice(p);
                }
            } else {
                raw.extend_from_slice(d.get(at..at + n * step).ok_or("cut short")?);
                at += n * step;
            }
        }
        raw.truncate(count * step);
    } else {
        raw.extend_from_slice(d.get(at..at + count * step).ok_or("cut short")?);
    }
    let mut rgba: Vec<u8> = raw
        .chunks_exact(step)
        .flat_map(|p| match step {
            1 => [p[0], p[0], p[0], 255],
            3 => [p[2], p[1], p[0], 255],
            _ => [p[2], p[1], p[0], p[3]],
        })
        .collect();
    let _ = desc;
    Ok(Image::rgba(width, height, std::mem::take(&mut rgba)))
}

/// A 3D `.vol`: width, height, depth, bytes a texel, data size; then every level.
#[derive(Debug, Clone)]
pub struct Volume {
    pub size: [u32; 3],
    /// 8: four halves (RGBA16F), 4: RGBA8.
    pub texel: u32,
    pub levels: Vec<Vec<u8>>,
}

pub fn volume(name: &str, d: &[u8]) -> Result<Volume, Error> {
    let f = || -> Result<Volume, Error> {
        let h = d.get(..20).ok_or("cut short")?;
        let size = [u32le(h, 0), u32le(h, 4), u32le(h, 8)];
        let texel = u32le(h, 12);
        let total = u32le(h, 16) as usize;
        let data = d.get(20..20 + total).ok_or("cut short")?;
        let mut levels = Vec::new();
        let mut at = 0;
        let mut l = 0;
        while at < total {
            let [w, hh, dd] = size.map(|s| (s >> l).max(1) as usize);
            let n = w * hh * dd * texel as usize;
            levels.push(data.get(at..at + n).ok_or("cut short")?.to_vec());
            at += n;
            l += 1;
        }
        Ok(Volume {
            size,
            texel,
            levels,
        })
    };
    f().map_err(|e| format!("{name}: {e}").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tga_and_mips() {
        let mut t = vec![0u8; 18];
        (t[2], t[12], t[14], t[16]) = (2, 2, 1, 24);
        t.extend(b"abcdef");
        let i = read("a.tga", &t).unwrap();
        assert_eq!(i.levels[0], b"cba\xfffed\xff");
        assert_eq!(i.levels.len(), 2);
        assert_eq!(i.levels[1], [101, 100, 99, 255]);
    }
}
