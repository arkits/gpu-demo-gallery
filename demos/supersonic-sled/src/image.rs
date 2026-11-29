//! DDS and TGA files as the viewer's loaders read them, ready for upload.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fmt {
    Rgba8,
    R8,
    Bc1,
    Bc2,
    Bc3,
    Rgba16f,
    R32f,
}

impl Fmt {
    pub fn block(self) -> (u32, u32) {
        match self {
            Fmt::Bc1 => (4, 8),
            Fmt::Bc2 | Fmt::Bc3 => (4, 16),
            Fmt::Rgba8 | Fmt::R32f => (1, 4),
            Fmt::R8 => (1, 1),
            Fmt::Rgba16f => (1, 8),
        }
    }
    pub fn compressed(self) -> bool {
        matches!(self, Fmt::Bc1 | Fmt::Bc2 | Fmt::Bc3)
    }
    /// Colour data that the default format turns into sRGB (`0x5a39d0`: l/la stay linear).
    pub fn gamma_correctable(self) -> bool {
        matches!(self, Fmt::Rgba8 | Fmt::Bc1 | Fmt::Bc2 | Fmt::Bc3)
    }
}

/// One texture: `layers` (6 for cubes) × `mips` levels, each tightly packed.
#[derive(Clone, Debug)]
pub struct Image {
    pub fmt: Fmt,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub layers: u32,
    pub mips: u32,
    /// Level data in layer-major order.
    pub data: Vec<Vec<u8>>,
}

impl Image {
    pub fn level_size(&self, mip: u32) -> (u32, u32, usize) {
        let w = (self.width >> mip).max(1);
        let h = (self.height >> mip).max(1);
        let (b, bytes) = self.fmt.block();
        let bw = w.div_ceil(b);
        let bh = h.div_ceil(b);
        (
            w,
            h,
            (bw * bh * bytes) as usize * (self.depth >> mip).max(1) as usize,
        )
    }
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

pub fn dds(b: &[u8]) -> Result<Image, String> {
    if b.len() < 128 || &b[0..4] != b"DDS " {
        return Err("not a DDS file".into());
    }
    let height = u32le(b, 12);
    let width = u32le(b, 16);
    let depth = if u32le(b, 8) & 0x80_0000 != 0 {
        u32le(b, 24).max(1)
    } else {
        1
    };
    let mips = u32le(b, 28).max(1);
    let pf_flags = u32le(b, 80);
    let fourcc = &b[84..88];
    let bits = u32le(b, 88);
    let caps2 = u32le(b, 112);
    let layers = if caps2 & 0x200 != 0 { 6 } else { 1 };
    let mut off = 128;
    let (fmt, src_bpp, swizzle): (Fmt, u32, Option<[u32; 4]>) = if pf_flags & 4 != 0 {
        match fourcc {
            b"DXT1" => (Fmt::Bc1, 0, None),
            b"DXT2" | b"DXT3" => (Fmt::Bc2, 0, None),
            b"DXT4" | b"DXT5" => (Fmt::Bc3, 0, None),
            [113, 0, 0, 0] => (Fmt::Rgba16f, 0, None),
            [114, 0, 0, 0] => (Fmt::R32f, 0, None),
            b"DX10" => {
                let dxgi = u32le(b, 128);
                off = 148;
                match dxgi {
                    71 | 72 => (Fmt::Bc1, 0, None),
                    74 | 75 => (Fmt::Bc2, 0, None),
                    77 | 78 => (Fmt::Bc3, 0, None),
                    28 | 29 => (Fmt::Rgba8, 0, None),
                    10 => (Fmt::Rgba16f, 0, None),
                    41 => (Fmt::R32f, 0, None),
                    x => return Err(format!("DXGI format {x}")),
                }
            }
            f => return Err(format!("fourcc {f:?}")),
        }
    } else if bits == 8 {
        (Fmt::R8, 8, None)
    } else {
        let masks = [
            u32le(b, 92),
            u32le(b, 96),
            u32le(b, 100),
            if pf_flags & 1 != 0 { u32le(b, 104) } else { 0 },
        ];
        (Fmt::Rgba8, bits, Some(masks))
    };
    let mut img = Image {
        fmt,
        width,
        height,
        depth,
        layers,
        mips,
        data: Vec::new(),
    };
    for _layer in 0..layers {
        for m in 0..mips {
            let (w, h, size) = img.level_size(m);
            if let Some(masks) = swizzle {
                let bpp = (src_bpp / 8) as usize;
                let n = (w * h) as usize * (depth >> m).max(1) as usize;
                let src = b.get(off..off + n * bpp).ok_or("short DDS")?;
                let mut out = Vec::with_capacity(n * 4);
                for p in src.chunks_exact(bpp) {
                    let mut v = 0u32;
                    for (i, &c) in p.iter().enumerate() {
                        v |= (c as u32) << (8 * i);
                    }
                    for (k, &mask) in masks.iter().enumerate() {
                        if mask == 0 {
                            out.push(if k == 3 { 255 } else { 0 });
                        } else {
                            let sh = mask.trailing_zeros();
                            let bits = (mask >> sh).count_ones();
                            let x = (v & mask) >> sh;
                            out.push(((x * 255) / ((1 << bits) - 1)) as u8);
                        }
                    }
                }
                off += n * bpp;
                img.data.push(out);
            } else {
                let src = b.get(off..off + size).ok_or("short DDS")?;
                img.data.push(src.to_vec());
                off += size;
            }
        }
    }
    Ok(img)
}

/// Truecolour or greyscale TGA (raw or RLE) as RGBA8 or R8, bottom row first: the
/// viewer keeps bottom-left-origin files in file order and flips top-left ones
/// (`0x6cd650`), and uploads row 0 to v = 0 (the meshes carry Maya UVs).
pub fn tga(b: &[u8]) -> Result<Image, String> {
    if b.len() < 18 {
        return Err("short TGA".into());
    }
    let idlen = b[0] as usize;
    let cmap = b[1];
    let typ = b[2];
    let w = u16::from_le_bytes([b[12], b[13]]) as usize;
    let h = u16::from_le_bytes([b[14], b[15]]) as usize;
    let bpp = b[16] as usize / 8;
    let desc = b[17];
    if cmap != 0 || !matches!(typ, 2 | 3 | 10 | 11) {
        return Err(format!("TGA type {typ}"));
    }
    let mut p = 18 + idlen;
    let n = w * h;
    let mut px = Vec::with_capacity(n * bpp);
    if typ >= 10 {
        while px.len() < n * bpp {
            let c = *b.get(p).ok_or("short TGA")?;
            p += 1;
            let count = (c & 0x7f) as usize + 1;
            if c & 0x80 != 0 {
                let v = b.get(p..p + bpp).ok_or("short TGA")?;
                for _ in 0..count {
                    px.extend_from_slice(v);
                }
                p += bpp;
            } else {
                px.extend_from_slice(b.get(p..p + count * bpp).ok_or("short TGA")?);
                p += count * bpp;
            }
        }
        px.truncate(n * bpp);
    } else {
        px.extend_from_slice(b.get(p..p + n * bpp).ok_or("short TGA")?);
    }
    let top_origin = desc & 0x20 != 0;
    let grey = bpp == 1;
    let mut out = Vec::with_capacity(n * if grey { 1 } else { 4 });
    for y in 0..h {
        let sy = if top_origin { h - 1 - y } else { y };
        let row = &px[sy * w * bpp..(sy + 1) * w * bpp];
        for x in 0..w {
            let s = &row[x * bpp..(x + 1) * bpp];
            match bpp {
                1 => out.push(s[0]),
                3 => out.extend_from_slice(&[s[2], s[1], s[0], 255]),
                4 => out.extend_from_slice(&[s[2], s[1], s[0], s[3]]),
                _ => return Err(format!("TGA {bpp} bytes per pixel")),
            }
        }
    }
    Ok(Image {
        fmt: if grey { Fmt::R8 } else { Fmt::Rgba8 },
        width: w as u32,
        height: h as u32,
        depth: 1,
        layers: 1,
        mips: 1,
        data: vec![out],
    })
}

/// A cross image cut into six faces exactly as `0x6ce7b0` does on the bottom-up rows
/// (face order as passed to the cube texture constructor).
pub fn cross_to_cube(img: &Image) -> Image {
    let bpp = if img.fmt == Fmt::R8 { 1 } else { 4 };
    let w = img.width as usize;
    let fw = w / 3;
    let fh = img.height as usize / 4;
    let src = &img.data[0];
    let face = |f: &dyn Fn(usize, usize) -> (usize, usize)| -> Vec<u8> {
        let mut out = Vec::with_capacity(fw * fh * bpp);
        for y in 0..fh {
            for x in 0..fw {
                let (row, col) = f(y, x);
                let o = (row * w + col) * bpp;
                out.extend_from_slice(&src[o..o + bpp]);
            }
        }
        out
    };
    let data = vec![
        face(&|y, x| (fh + y, x)),
        face(&|y, x| (fh - 1 - y, 2 * fw - 1 - x)),
        face(&|y, x| (4 * fh - 1 - y, 2 * fw - 1 - x)),
        face(&|y, x| (fh + y, 2 * fw + x)),
        face(&|y, x| (3 * fh - 1 - y, 2 * fw - 1 - x)),
        face(&|y, x| (fh + y, fw + x)),
    ];
    Image {
        fmt: img.fmt,
        width: fw as u32,
        height: fh as u32,
        depth: 1,
        layers: 6,
        mips: 1,
        data,
    }
}

/// Box-filtered mip chain for uncompressed RGBA8/R8 images (`numMipmaps 0` means a full chain).
pub fn build_mips(img: &mut Image, srgb: bool) {
    if img.fmt.compressed() || img.mips > 1 || img.depth > 1 {
        return;
    }
    let bpp = if img.fmt == Fmt::R8 { 1 } else { 4 };
    let levels = 32 - img.width.max(img.height).leading_zeros();
    let to_lin = |v: u8| -> f32 {
        let c = v as f32 / 255.0;
        if srgb {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        } else {
            c
        }
    };
    let to_byte = |c: f32| -> u8 {
        let c = if srgb {
            if c <= 0.0031308 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
        } else {
            c
        };
        (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };
    let mut data = Vec::new();
    for layer in 0..img.layers as usize {
        let mut cur = img.data[layer].clone();
        let (mut w, mut h) = (img.width as usize, img.height as usize);
        data.push(cur.clone());
        for _ in 1..levels {
            let nw = (w / 2).max(1);
            let nh = (h / 2).max(1);
            let mut next = vec![0u8; nw * nh * bpp];
            for y in 0..nh {
                for x in 0..nw {
                    for c in 0..bpp {
                        let mut s = 0.0;
                        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            let sx = (x * 2 + dx).min(w - 1);
                            let sy = (y * 2 + dy).min(h - 1);
                            let v = cur[(sy * w + sx) * bpp + c];
                            s += if c == 3 { v as f32 / 255.0 } else { to_lin(v) };
                        }
                        s *= 0.25;
                        next[(y * nw + x) * bpp + c] = if c == 3 {
                            (s.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                        } else {
                            to_byte(s)
                        };
                    }
                }
            }
            cur = next;
            w = nw;
            h = nh;
            data.push(cur.clone());
        }
    }
    img.mips = levels;
    img.data = data;
}
