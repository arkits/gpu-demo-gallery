//! Pictures as G_Image (grphmfc.dll) loads them: JPEG, 8-bit PCX and 24-bit TGA.
use crate::Error;

#[derive(Clone, Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn solid(c: [u8; 4]) -> Self {
        Self {
            width: 1,
            height: 1,
            rgba: c.to_vec(),
        }
    }

    pub fn flipped(mut self) -> Self {
        let row = self.width as usize * 4;
        let rows: Vec<&[u8]> = self.rgba.chunks_exact(row).rev().collect();
        self.rgba = rows.concat();
        self
    }

    /// The luminance of `mask`, scaled to this picture's size, as alpha.
    pub fn with_alpha(mut self, mask: &Image) -> Self {
        for y in 0..self.height {
            let my = (y as u64 * mask.height as u64 / self.height as u64) as u32;
            for x in 0..self.width {
                let mx = (x as u64 * mask.width as u64 / self.width as u64) as u32;
                let m = &mask.rgba[((my * mask.width + mx) * 4) as usize..][..3];
                let l = (m[0] as u32 * 30 + m[1] as u32 * 59 + m[2] as u32 * 11) / 100;
                self.rgba[((y * self.width + x) * 4 + 3) as usize] = l as u8;
            }
        }
        self
    }

    /// A box-filtered half-size copy, for mipmaps.
    pub fn half(&self) -> Self {
        let (w, h) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let mut rgba = vec![0; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let mut s = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(self.width - 1);
                        let sy = (y * 2 + dy).min(self.height - 1);
                        s += self.rgba[((sy * self.width + sx) * 4 + c) as usize] as u32;
                    }
                    rgba[((y * w + x) * 4 + c) as usize] = ((s + 2) / 4) as u8;
                }
            }
        }
        Self {
            width: w,
            height: h,
            rgba,
        }
    }
}

/// By the contents, or for TGA, which has no mark, by the name.
pub fn read(name: &str, d: &[u8]) -> Result<Image, Error> {
    let lower = name.to_ascii_lowercase();
    if d.starts_with(&[0xff, 0xd8]) {
        jpeg(d)
    } else if d.first() == Some(&10) && lower.ends_with(".pcx") {
        pcx(d)
    } else if lower.ends_with(".tga") {
        tga(d)
    } else {
        Err("unknown kind of picture".into())
    }
    .map_err(|e| format!("{name}: {e}").into())
}

fn jpeg(d: &[u8]) -> Result<Image, Error> {
    let mut dec = jpeg_decoder::Decoder::new(d);
    let px = dec.decode()?;
    let info = dec.info().ok_or("no picture")?;
    let rgba = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => px
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        jpeg_decoder::PixelFormat::L8 => px.iter().flat_map(|&l| [l, l, l, 255]).collect(),
        f => return Err(format!("JPEG pixel format {f:?}").into()),
    };
    Ok(Image {
        width: info.width as u32,
        height: info.height as u32,
        rgba,
    })
}

/// Version 5, run-length, 8 bits in one plane, the palette after the picture.
fn pcx(d: &[u8]) -> Result<Image, Error> {
    let h = d.get(..128).ok_or("cut short")?;
    let w16 = |o: usize| u16::from_le_bytes([h[o], h[o + 1]]) as u32;
    if h[3] != 8 || h[65] != 1 {
        return Err("only 8-bit PCX".into());
    }
    let (width, height) = (w16(8) - w16(4) + 1, w16(10) - w16(6) + 1);
    let line = w16(66) as usize;
    let mut idx = Vec::with_capacity(line * height as usize);
    let mut p = 128;
    while idx.len() < line * height as usize {
        let b = *d.get(p).ok_or("cut short")?;
        p += 1;
        if b >= 0xc0 && h[2] == 1 {
            let v = *d.get(p).ok_or("cut short")?;
            p += 1;
            idx.extend(std::iter::repeat_n(v, (b & 0x3f) as usize));
        } else {
            idx.push(b);
        }
    }
    let pal = if d.len() >= 769 && d[d.len() - 769] == 12 {
        Some(&d[d.len() - 768..])
    } else {
        None
    };
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let i = idx[y * line + x] as usize;
            let c = match pal {
                Some(p) => [p[i * 3], p[i * 3 + 1], p[i * 3 + 2]],
                None => [i as u8; 3],
            };
            rgba.extend([c[0], c[1], c[2], 255]);
        }
    }
    Ok(Image {
        width,
        height,
        rgba,
    })
}

fn tga(d: &[u8]) -> Result<Image, Error> {
    let h = d.get(..18).ok_or("cut short")?;
    let int = |o: usize| u32::from(u16::from_le_bytes([h[o], h[o + 1]]));
    let (width, height, bits) = (int(12), int(14), h[16]);
    let step = match (h[1], h[2], bits) {
        (0, 2, 24) => 3,
        (0, 2, 32) => 4,
        k => return Err(format!("TGA kind {k:?}").into()),
    };
    let start = 18 + usize::from(h[0]);
    let count = width as usize * height as usize;
    let raw = d.get(start..start + count * step).ok_or("cut short")?;
    let rgba = raw
        .chunks_exact(step)
        .flat_map(|p| [p[2], p[1], p[0], if step == 4 { p[3] } else { 255 }])
        .collect();
    let image = Image {
        width,
        height,
        rgba,
    };
    Ok(if h[17] & 0x20 == 0 {
        image.flipped()
    } else {
        image
    })
}
