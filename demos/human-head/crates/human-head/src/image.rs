//! The demo's images: TGA (types 2 and 10, 24 and 32 bits), DDS (the logo) and OpenEXR (half
//! RGBA), as HumanHead.exe loads them (`0x4a6ea0`): every image ends up stored bottom row
//! first, as OpenGL takes it, and the port keeps that order on the GPU (see `gp4`). Channels
//! become RGBA (TGA's BGR(A) is what GL_BGR(A) reads).
//!
//! Cube crosses (`CubicCrossTexture`, `0x43b300`): the image is turned back top row first
//! (`0x4a54f0`), mirrored left to right (`0x4a55a0`) and cut into six faces (`0x4a5e70`,
//! `0x4a6340`, checked by running them on a coded image); faces upload as +X +Y +Z -X -Y -Z.
pub type Error = Box<dyn std::error::Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Texels {
    /// 8-bit RGBA.
    Rgba8,
    /// Half-float RGBA.
    Rgba16F,
}

/// Rows bottom first.
#[derive(Debug, Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub texels: Texels,
    /// RGBA8 bytes, or RGBA16F as little-endian halves.
    pub data: Vec<u8>,
    /// The file had an alpha channel (TGA 32-bit, DDS DXT5).
    pub alpha: bool,
}

impl Image {
    fn bpp(&self) -> usize {
        match self.texels {
            Texels::Rgba8 => 4,
            Texels::Rgba16F => 8,
        }
    }

    /// The next mip level: each texel the mean of the four above it, as GL_GENERATE_MIPMAP
    /// makes it.
    pub fn halved(&self) -> Image {
        let (w, h) = (self.width as usize, self.height as usize);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let bpp = self.bpp();
        let at = |x: usize, y: usize| (y.min(h - 1) * w + x.min(w - 1)) * bpp;
        let mut data = vec![0u8; nw * nh * bpp];
        for y in 0..nh {
            for x in 0..nw {
                let from = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| at(2 * x + i, 2 * y + j));
                let to = (y * nw + x) * bpp;
                match self.texels {
                    Texels::Rgba8 => {
                        for c in 0..4 {
                            let sum: u32 = from.iter().map(|&o| u32::from(self.data[o + c])).sum();
                            data[to + c] = ((sum + 2) / 4) as u8;
                        }
                    }
                    Texels::Rgba16F => {
                        use exr::prelude::f16;
                        for c in 0..4 {
                            let sum: f32 = from
                                .iter()
                                .map(|&o| {
                                    let o = o + 2 * c;
                                    f16::from_bits(u16::from_le_bytes([
                                        self.data[o],
                                        self.data[o + 1],
                                    ]))
                                    .to_f32()
                                })
                                .sum();
                            let v = f16::from_f32(sum / 4.0).to_bits().to_le_bytes();
                            data[to + 2 * c..to + 2 * c + 2].copy_from_slice(&v);
                        }
                    }
                }
            }
        }
        Image {
            width: nw as u32,
            height: nh as u32,
            texels: self.texels,
            data,
            alpha: self.alpha,
        }
    }

    fn flip_rows(&mut self) {
        let row = self.width as usize * self.bpp();
        let h = self.height as usize;
        for y in 0..h / 2 {
            let (a, b) = self.data.split_at_mut((h - 1 - y) * row);
            a[y * row..(y + 1) * row].swap_with_slice(&mut b[..row]);
        }
    }

    fn mirror(&mut self) {
        let bpp = self.bpp();
        let w = self.width as usize;
        for r in self.data.chunks_exact_mut(w * bpp) {
            for x in 0..w / 2 {
                for k in 0..bpp {
                    r.swap(x * bpp + k, (w - 1 - x) * bpp + k);
                }
            }
        }
    }

    fn crop(
        &self,
        x0: usize,
        y0: usize,
        w: usize,
        h: usize,
        map: impl Fn(usize, usize) -> (usize, usize),
    ) -> Image {
        let bpp = self.bpp();
        let mut data = vec![0; w * h * bpp];
        for r in 0..h {
            for c in 0..w {
                let (sx, sy) = map(c, r);
                let s = ((y0 + sy) * self.width as usize + x0 + sx) * bpp;
                data[(r * w + c) * bpp..][..bpp].copy_from_slice(&self.data[s..s + bpp]);
            }
        }
        Image {
            width: w as u32,
            height: h as u32,
            texels: self.texels,
            data,
            alpha: self.alpha,
        }
    }
}

pub fn tga(d: &[u8]) -> Result<Image, Error> {
    if d.len() < 18 {
        return Err("short TGA".into());
    }
    let id = d[0] as usize;
    let kind = d[2];
    let w = u16::from_le_bytes([d[12], d[13]]) as usize;
    let h = u16::from_le_bytes([d[14], d[15]]) as usize;
    let bits = d[16];
    let top = d[17] & 0x20 != 0;
    if d[1] != 0 || !(kind == 2 || kind == 10) || !(bits == 24 || bits == 32) {
        return Err(format!("unsupported TGA (type {kind}, {bits} bits)").into());
    }
    let n = (bits / 8) as usize;
    let mut src = &d[18 + id..];
    let mut px = Vec::with_capacity(w * h * n);
    if kind == 2 {
        px.extend_from_slice(src.get(..w * h * n).ok_or("short TGA")?);
    } else {
        while px.len() < w * h * n {
            let (&c, rest) = src.split_first().ok_or("short TGA")?;
            src = rest;
            let count = (c & 0x7f) as usize + 1;
            if c & 0x80 != 0 {
                let p = src.get(..n).ok_or("short TGA")?;
                for _ in 0..count {
                    px.extend_from_slice(p);
                }
                src = &src[n..];
            } else {
                px.extend_from_slice(src.get(..count * n).ok_or("short TGA")?);
                src = &src[count * n..];
            }
        }
        px.truncate(w * h * n);
    }
    let mut data = Vec::with_capacity(w * h * 4);
    for p in px.chunks_exact(n) {
        data.extend_from_slice(&[p[2], p[1], p[0], if n == 4 { p[3] } else { 255 }]);
    }
    let mut img = Image {
        width: w as u32,
        height: h as u32,
        texels: Texels::Rgba8,
        data,
        alpha: n == 4,
    };
    // Rows are kept bottom first (0x4a73f0 flips top-first files).
    if top {
        img.flip_rows();
    }
    Ok(img)
}

/// OpenEXR through `RgbaInputFile` (missing alpha is 1), stored bottom row first (`0x4a66f0`).
pub fn exr(d: &[u8]) -> Result<Image, Error> {
    use exr::prelude::{ReadChannels, ReadLayers, f16};
    let img = exr::prelude::read()
        .no_deep_data()
        .largest_resolution_level()
        .rgba_channels(
            |res, _| {
                (
                    res.width(),
                    res.height(),
                    vec![f16::ZERO; res.width() * res.height() * 4],
                )
            },
            |(w, _, px): &mut (usize, usize, Vec<f16>), pos, (r, g, b, a): (f16, f16, f16, f16)| {
                let i = (pos.y() * *w + pos.x()) * 4;
                px[i] = r;
                px[i + 1] = g;
                px[i + 2] = b;
                px[i + 3] = a;
            },
        )
        .first_valid_layer()
        .all_attributes()
        .from_buffered(std::io::Cursor::new(d))?;
    let (w, h, px) = img.layer_data.channel_data.pixels;
    let mut data = Vec::with_capacity(px.len() * 2);
    for v in px {
        data.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    let mut out = Image {
        width: w as u32,
        height: h as u32,
        texels: Texels::Rgba16F,
        data,
        alpha: true,
    };
    out.flip_rows();
    Ok(out)
}

/// The NVIDIA logo: a DXT5 DDS, decoded to RGBA (rows bottom first, as GL holds DDS data).
pub fn dds(d: &[u8]) -> Result<Image, Error> {
    if d.len() < 128 || &d[..4] != b"DDS " {
        return Err("not a DDS".into());
    }
    let h = u32::from_le_bytes(d[12..16].try_into()?) as usize;
    let w = u32::from_le_bytes(d[16..20].try_into()?) as usize;
    let four = &d[84..88];
    let dxt = match four {
        b"DXT1" => 1,
        b"DXT3" => 3,
        b"DXT5" => 5,
        _ => return Err(format!("DDS {four:?} not supported").into()),
    };
    let bs = if dxt == 1 { 8 } else { 16 };
    let blocks = d
        .get(128..128 + w.div_ceil(4) * h.div_ceil(4) * bs)
        .ok_or("short DDS")?;
    let mut data = vec![0u8; w * h * 4];
    for (bi, b) in blocks.chunks_exact(bs).enumerate() {
        let bx = bi % w.div_ceil(4) * 4;
        let by = bi / w.div_ceil(4) * 4;
        let (alpha, color) = if dxt == 1 {
            (None, b)
        } else {
            (Some(&b[..8]), &b[8..])
        };
        let c0 = u16::from_le_bytes([color[0], color[1]]);
        let c1 = u16::from_le_bytes([color[2], color[3]]);
        let e = |c: u16| {
            [
                ((c >> 11) & 31) as u32 * 255 / 31,
                ((c >> 5) & 63) as u32 * 255 / 63,
                (c & 31) as u32 * 255 / 31,
            ]
        };
        let (p0, p1) = (e(c0), e(c1));
        let mut pal = [[0u32; 4]; 4];
        pal[0] = [p0[0], p0[1], p0[2], 255];
        pal[1] = [p1[0], p1[1], p1[2], 255];
        if c0 > c1 || dxt != 1 {
            for k in 0..3 {
                pal[2][k] = (2 * p0[k] + p1[k]) / 3;
                pal[3][k] = (p0[k] + 2 * p1[k]) / 3;
            }
            pal[2][3] = 255;
            pal[3][3] = 255;
        } else {
            for k in 0..3 {
                pal[2][k] = (p0[k] + p1[k]) / 2;
            }
            pal[2][3] = 255;
            pal[3] = [0, 0, 0, 0];
        }
        let bits = u32::from_le_bytes(color[4..8].try_into()?);
        let mut alphas = [255u32; 16];
        if let Some(a) = alpha {
            if dxt == 3 {
                for i in 0..16 {
                    alphas[i] = ((a[i / 2] >> (4 * (i % 2))) & 15) as u32 * 17;
                }
            } else {
                let (a0, a1) = (a[0] as u32, a[1] as u32);
                let mut ap = [a0, a1, 0, 0, 0, 0, 0, 0];
                if a0 > a1 {
                    for i in 1..7 {
                        ap[i + 1] = ((7 - i) as u32 * a0 + i as u32 * a1) / 7;
                    }
                } else {
                    for i in 1..5 {
                        ap[i + 1] = ((5 - i) as u32 * a0 + i as u32 * a1) / 5;
                    }
                    ap[6] = 0;
                    ap[7] = 255;
                }
                let mut ab = 0u64;
                for (i, &x) in a[2..8].iter().enumerate() {
                    ab |= (x as u64) << (8 * i);
                }
                for (i, al) in alphas.iter_mut().enumerate() {
                    *al = ap[((ab >> (3 * i)) & 7) as usize];
                }
            }
        }
        for i in 0..16 {
            let (x, y) = (bx + i % 4, by + i / 4);
            if x < w && y < h {
                let p = pal[((bits >> (2 * i)) & 3) as usize];
                let o = (y * w + x) * 4;
                data[o..o + 4].copy_from_slice(&[
                    p[0] as u8,
                    p[1] as u8,
                    p[2] as u8,
                    (p[3].min(alphas[i])) as u8,
                ]);
            }
        }
    }
    // DDS rows are top first and the loader (0x4a6d30) keeps them so.
    Ok(Image {
        width: w as u32,
        height: h as u32,
        texels: Texels::Rgba8,
        data,
        alpha: dxt != 1,
    })
}

/// Loads by extension (`0x4a6ea0`).
pub fn load(name: &str, d: &[u8]) -> Result<Image, Error> {
    let l = name.to_ascii_lowercase();
    if l.ends_with(".exr") {
        exr(d)
    } else if l.ends_with(".dds") {
        dds(d)
    } else if l.ends_with(".tga") {
        tga(d)
    } else {
        Err(format!("{name}: unknown image type").into())
    }
}

/// The six faces of a vertical cross, in GL order +X +Y +Z -X -Y -Z.
pub fn cross(mut img: Image) -> Result<[Image; 6], Error> {
    img.flip_rows();
    img.mirror();
    let f = (img.width / 3) as usize;
    if img.width as usize != 3 * f || img.height as usize != 4 * f {
        return Err("a cube cross must be 3 by 4 faces".into());
    }
    // (c, r) of a face from the mirrored image M (0x4a5e70).
    Ok([
        img.crop(0, f, f, f, |c, r| (c, r)),
        img.crop(f, 0, f, f, |c, r| (f - 1 - c, f - 1 - r)),
        img.crop(f, 3 * f, f, f, |c, r| (f - 1 - c, f - 1 - r)),
        img.crop(2 * f, f, f, f, |c, r| (c, r)),
        img.crop(f, 2 * f, f, f, |c, r| (f - 1 - c, f - 1 - r)),
        img.crop(f, f, f, f, |c, r| (c, r)),
    ])
}
