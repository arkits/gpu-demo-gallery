//! ALIBI images (FUN_00414680) and textures (FUN_0040e980 / FUN_0040ea10):
//! JPEG decoding, pixel formats, the power-of-two resample (FUN_00415740)
//! and box-filtered mipmaps (FUN_0040ec00).

use crate::Error;

/// An image in 32-bit ARGB as the exe keeps it (bytes r, g, b, a here),
/// with the format (+0x20 bits) it was last converted to.
#[derive(Clone, Debug)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<[u8; 4]>,
    pub bits: u32,
}

impl Image {
    pub fn new(w: u32, h: u32) -> Image {
        Image { w, h, px: vec![[0, 0, 0, 0]; (w * h) as usize], bits: 0x20 }
    }

    pub fn jpeg(data: &[u8]) -> Result<Image, Error> {
        let mut d = jpeg_decoder::Decoder::new(data);
        let px = d.decode()?;
        let info = d.info().ok_or("jpeg: no info")?;
        let (w, h) = (u32::from(info.width), u32::from(info.height));
        let out: Vec<[u8; 4]> = match info.pixel_format {
            jpeg_decoder::PixelFormat::L8 => px.iter().map(|&l| [l, l, l, 255]).collect(),
            jpeg_decoder::PixelFormat::RGB24 => px.chunks(3).map(|c| [c[0], c[1], c[2], 255]).collect(),
            _ => return Err("jpeg: pixel format".into()),
        };
        Ok(Image { w, h, px: out, bits: 0x18 })
    }

    /// FUN_00414dd0 for the formats the demo uses: the pixels as the exe
    /// would read them back after converting to `bits`.
    pub fn convert(&mut self, bits: u32) {
        match bits {
            // RGB565, expanded by shifting (FUN_004185e0 / FUN_00418530).
            0x10 => {
                for p in &mut self.px {
                    *p = [p[0] & 0xf8, p[1] & 0xfc, p[2] & 0xf8, 255];
                }
            }
            // 1555 with the alpha bit set.
            0xe | 0xf => {
                for p in &mut self.px {
                    *p = [p[0] & 0xf8, p[1] & 0xf8, p[2] & 0xf8, 255];
                }
            }
            0x18 => {
                for p in &mut self.px {
                    p[3] = 255;
                }
            }
            _ => {}
        }
        if bits != 0x20 || self.bits == 0x18 {
            // 24-bit to 32 sets alpha; 32 keeps it.
        }
        self.bits = bits;
    }

    /// FUN_00415cb0: a sub-rectangle; outside the image is black.
    pub fn crop(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Image {
        let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let mut o = Image::new(w, h);
        o.bits = self.bits;
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let (sx, sy) = (x + x0, y + y0);
                if sx >= 0 && sy >= 0 && (sx as u32) < self.w && (sy as u32) < self.h {
                    o.px[(y as u32 * w + x as u32) as usize] = self.px[(sy as u32 * self.w + sx as u32) as usize];
                }
            }
        }
        o
    }

    /// FUN_00415740 for 32-bit images: 16.16 steps from 0, 4-bit bilinear
    /// weights, clamped at the last row and column.
    pub fn resample(&self, nw: u32, nh: u32) -> Image {
        if nw == self.w && nh == self.h {
            return self.clone();
        }
        let sx = ((self.w as i64) << 16) / nw as i64;
        let sy = ((self.h as i64) << 16) / nh as i64;
        let mut o = Image::new(nw, nh);
        o.bits = self.bits;
        let mut fy = 0i64;
        for y in 0..nh {
            let y0 = (fy >> 16) as u32;
            let wy = ((fy >> 12) & 15) as u32;
            let y1 = if y0 + 1 < self.h { y0 + 1 } else { y0 };
            let mut fx = 0i64;
            for x in 0..nw {
                let x0 = (fx >> 16) as u32;
                let wx = ((fx >> 12) & 15) as u32;
                let x1 = if x0 + 1 < self.w { x0 + 1 } else { x0 };
                let p = |xx: u32, yy: u32| self.px[(yy * self.w + xx) as usize];
                let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
                let mut out = [0u8; 4];
                for k in 0..4 {
                    let v = a[k] as u32 * (16 - wx) * (16 - wy)
                        + b[k] as u32 * wx * (16 - wy)
                        + c[k] as u32 * (16 - wx) * wy
                        + d[k] as u32 * wx * wy;
                    out[k] = (v >> 8).min(255) as u8;
                }
                o.px[(y * nw + x) as usize] = out;
                fx += sx;
            }
            fy += sy;
        }
        o
    }
}

/// FUN_0040ebd0: the largest power of two not above `v` (512 at most).
pub fn pow2(v: u32) -> u32 {
    if v > 0x1ff {
        return 0x200;
    }
    let mut r = 0;
    let mut k = 1;
    for _ in 0..10 {
        if k <= v {
            r = k;
        }
        k <<= 1;
    }
    r
}

/// A texture's pixels as uploaded.
#[derive(Clone, Debug, Default)]
pub struct TexData {
    pub name: String,
    pub w: u32,
    pub h: u32,
    /// RGBA levels, largest first.
    pub levels: Vec<Vec<u8>>,
    /// +0x34: bit 0 filtered, bit 1 mipmapped.
    pub flags: u32,
    pub dirty: bool,
    /// The image as kept for updates (procedural textures).
    pub image: Option<Image>,
}

#[derive(Default)]
pub struct Textures {
    pub list: Vec<TexData>,
}

impl Textures {
    /// FUN_0040eb60 + upload: square power of two, optional mipmaps, the
    /// card's format for `bits` (16-bit becomes RGB565, 32 stays).
    pub fn set(&mut self, id: usize, name: &str, img: &Image, flags: u32) {
        if self.list.len() <= id {
            self.list.resize_with(id + 1, Default::default);
        }
        let n = pow2(img.w).max(pow2(img.h));
        let mut im = if n != img.w || n != img.h {
            let bits = img.bits;
            let mut e = img.clone();
            e.convert(0x20);
            let mut r = e.resample(n, n);
            r.convert(bits);
            r
        } else {
            img.clone()
        };
        let bits = im.bits;
        im.convert(if bits == 0x20 { 0x20 } else { 0x10 });
        let mut levels = vec![rgba(&im)];
        if flags & 2 != 0 {
            let mut cur = im.clone();
            while cur.w > 1 {
                let h = cur.w / 2;
                let mut nx = Image::new(h, h);
                for y in 0..h {
                    for x in 0..h {
                        let mut acc = [0u32; 4];
                        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            let p = cur.px[((y * 2 + dy) * cur.w + x * 2 + dx) as usize];
                            for k in 0..4 {
                                acc[k] += p[k] as u32;
                            }
                        }
                        nx.px[(y * h + x) as usize] = acc.map(|v| (v >> 2) as u8);
                    }
                }
                nx.bits = cur.bits;
                nx.convert(if bits == 0x20 { 0x20 } else { 0x10 });
                levels.push(rgba(&nx));
                cur = nx;
            }
        }
        self.list[id] = TexData { name: name.into(), w: n, h: n, levels, flags, dirty: true, image: Some(im) };
    }
}

fn rgba(im: &Image) -> Vec<u8> {
    im.px.iter().flat_map(|p| *p).collect()
}
