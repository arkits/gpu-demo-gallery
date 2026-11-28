//! Pictures in the demos' formats, as RGBA rows from the first one stored.
use crate::Error;

#[derive(Debug, Clone, PartialEq)]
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

    /// The last row first.
    pub fn flipped(mut self) -> Self {
        let rows = self.rgba.chunks_exact(self.width as usize * 4).rev();
        self.rgba = rows.flatten().copied().collect();
        self
    }

    pub fn map(mut self, f: impl Fn([u8; 4]) -> [u8; 4]) -> Self {
        for p in self.rgba.chunks_exact_mut(4) {
            p.copy_from_slice(&f([p[0], p[1], p[2], p[3]]));
        }
        self
    }

    /// Half the size, each pixel the mean of four.
    pub fn half(&self) -> Self {
        let (w, h) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let (dx, dy) = (u32::from(self.width > 1), u32::from(self.height > 1));
        let at =
            |x: u32, y: u32, c: u32| u32::from(self.rgba[((y * self.width + x) * 4 + c) as usize]);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for (y, x) in (0..h).flat_map(|y| (0..w).map(move |x| (y, x))) {
            for c in 0..4 {
                let (x0, y0) = (x << dx, y << dy);
                let sum = at(x0, y0, c)
                    + at(x0 + dx, y0, c)
                    + at(x0, y0 + dy, c)
                    + at(x0 + dx, y0 + dy, c);
                rgba.push((sum / 4) as u8);
            }
        }
        Self {
            width: w,
            height: h,
            rgba,
        }
    }
}

/// By the contents: Softimage .pic, IFF ILBM, or by the name TGA. Alpha follows the
/// exe's conversions (0x441560): palette index 0 is clear, and in 24-bit pictures magenta
/// (255, 0, 255) is clear and black.
pub fn read(name: &str, d: &[u8]) -> Result<Image, Error> {
    if d.starts_with(&[0x53, 0x80, 0xf6, 0x34]) {
        pic(d).map(|(i, _)| i)
    } else if d.starts_with(b"FORM") {
        ilbm(d)
    } else if name.ends_with(".tga") {
        tga(d)
    } else {
        Err("unknown kind of picture".into())
    }
    .map_err(|e| format!("{name}: {e}").into())
}

/// Clears magenta, as format 2 and 7 do (0x441560).
pub fn key_magenta(i: Image) -> Image {
    i.map(|p| match p {
        [255, 0, 255, _] => [0, 0, 0, 0],
        [r, g, b, _] => [r, g, b, 255],
    })
}

/// A Softimage picture (0x421840): channel packets, then rows from the top, each packet
/// uncompressed, run-length or mixed. Also whether it has an alpha channel.
pub fn pic(d: &[u8]) -> Result<(Image, bool), Error> {
    let be16 = |o: usize| -> Result<u16, Error> {
        Ok(u16::from_be_bytes(
            d.get(o..o + 2).ok_or("cut short")?.try_into()?,
        ))
    };
    if d.get(88..92) != Some(b"PICT") {
        return Err("not a picture".into());
    }
    let (w, h) = (usize::from(be16(92)?), usize::from(be16(94)?));
    let mut at = 104;
    let mut packets = Vec::new();
    loop {
        let p = d.get(at..at + 4).ok_or("cut short")?;
        packets.push((p[2], p[3]));
        at += 4;
        if p[0] == 0 {
            break;
        }
    }
    let alpha = packets.iter().any(|p| p.1 & 0x10 != 0);
    let mut rgba = vec![255u8; w * h * 4];
    let byte = |at: &mut usize| -> Result<u8, Error> {
        let b = *d.get(*at).ok_or("cut short")?;
        *at += 1;
        Ok(b)
    };
    for y in 0..h {
        for &(kind, mask) in &packets {
            let channels: Vec<usize> = [(0x80, 0), (0x40, 1), (0x20, 2), (0x10, 3)]
                .iter()
                .filter(|c| mask & c.0 != 0)
                .map(|c| c.1)
                .collect();
            let mut put = |x: usize, px: &[u8]| {
                for (c, v) in channels.iter().zip(px) {
                    rgba[(y * w + x) * 4 + c] = *v;
                }
            };
            let mut px = [0u8; 4];
            let n = channels.len();
            let mut x = 0;
            match kind {
                0 => {
                    while x < w {
                        for v in px.iter_mut().take(n) {
                            *v = byte(&mut at)?;
                        }
                        put(x, &px[..n]);
                        x += 1;
                    }
                }
                1 => {
                    while x < w {
                        let count = usize::from(byte(&mut at)?);
                        for v in px.iter_mut().take(n) {
                            *v = byte(&mut at)?;
                        }
                        for _ in 0..count {
                            if x < w {
                                put(x, &px[..n]);
                            }
                            x += 1;
                        }
                    }
                }
                2 => {
                    while x < w {
                        let c = byte(&mut at)?;
                        if c < 128 {
                            for _ in 0..=c {
                                for v in px.iter_mut().take(n) {
                                    *v = byte(&mut at)?;
                                }
                                if x < w {
                                    put(x, &px[..n]);
                                }
                                x += 1;
                            }
                        } else {
                            let count = if c == 128 {
                                let hi = byte(&mut at)?;
                                let lo = byte(&mut at)?;
                                usize::from(u16::from_be_bytes([hi, lo]))
                            } else {
                                usize::from(c) - 127
                            };
                            for v in px.iter_mut().take(n) {
                                *v = byte(&mut at)?;
                            }
                            for _ in 0..count {
                                if x < w {
                                    put(x, &px[..n]);
                                }
                                x += 1;
                            }
                        }
                    }
                }
                k => return Err(format!("packet kind {k}").into()),
            }
        }
    }
    let image = Image {
        width: w as u32,
        height: h as u32,
        rgba,
    };
    Ok((image, alpha))
}

/// IFF ILBM (iff.cpp): 8 planes, ByteRun1 or none, a palette; index 0 clear.
fn ilbm(d: &[u8]) -> Result<Image, Error> {
    let be32 = |o: usize| -> Result<usize, Error> {
        Ok(u32::from_be_bytes(d.get(o..o + 4).ok_or("cut short")?.try_into()?) as usize)
    };
    if d.get(8..12) != Some(b"ILBM") {
        return Err("no ILBM image file".into());
    }
    let (mut w, mut h, mut planes, mut comp) = (0usize, 0usize, 0usize, 0u8);
    let mut cmap: &[u8] = &[];
    let mut body: &[u8] = &[];
    let mut at = 12;
    while at + 8 <= d.len() {
        let (id, size) = (&d[at..at + 4], be32(at + 4)?);
        let chunk = d.get(at + 8..at + 8 + size).ok_or("cut short")?;
        match id {
            b"BMHD" => {
                w = usize::from(u16::from_be_bytes([chunk[0], chunk[1]]));
                h = usize::from(u16::from_be_bytes([chunk[2], chunk[3]]));
                planes = usize::from(chunk[8]);
                comp = chunk[10];
            }
            b"CMAP" => cmap = chunk,
            b"BODY" => body = chunk,
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    if planes == 0 || planes > 8 || cmap.is_empty() || body.is_empty() {
        return Err("no image data".into());
    }
    let row = w.div_ceil(16) * 2;
    let mut bits = vec![0u8; row * planes * h];
    let mut i = 0;
    let mut o = 0;
    if comp == 1 {
        while o < bits.len() && i < body.len() {
            let c = body[i] as i8;
            i += 1;
            if c >= 0 {
                let n = c as usize + 1;
                let src = body.get(i..i + n).ok_or("cut short")?;
                let n = n.min(bits.len() - o);
                bits[o..o + n].copy_from_slice(&src[..n]);
                (i, o) = (i + src.len(), o + n);
            } else if c != -128 {
                let n = (1 - c as isize) as usize;
                let v = *body.get(i).ok_or("cut short")?;
                i += 1;
                for _ in 0..n.min(bits.len() - o) {
                    bits[o] = v;
                    o += 1;
                }
            }
        }
    } else {
        let n = bits.len().min(body.len());
        bits[..n].copy_from_slice(&body[..n]);
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let mut idx = 0usize;
            for p in 0..planes {
                let b = bits[(y * planes + p) * row + x / 8];
                idx |= usize::from((b >> (7 - x % 8)) & 1) << p;
            }
            let c = cmap.get(idx * 3..idx * 3 + 3).unwrap_or(&[0, 0, 0]);
            rgba.extend([c[0], c[1], c[2], if idx == 0 { 0 } else { 255 }]);
        }
    }
    Ok(Image {
        width: w as u32,
        height: h as u32,
        rgba,
    })
}

/// TGA as 0x454150: uncompressed true colour or colour-mapped; rows put top first.
fn tga(d: &[u8]) -> Result<Image, Error> {
    let h = d.get(..18).ok_or("cut short")?;
    let int = |o: usize| u32::from(u16::from_le_bytes([h[o], h[o + 1]]));
    let (width, height, bits) = (int(12), int(14), h[16]);
    let count = width as usize * height as usize;
    let step = match (h[1], h[2], bits) {
        (0, 2, 24) => 3,
        (0, 2, 32) => 4,
        (1, 1, 8) => 1,
        k => return Err(format!("kind {k:?}").into()),
    };
    let mut start = 18 + usize::from(h[0]);
    let mut palette = None;
    if h[1] == 1 {
        let n = int(5) as usize * 3;
        palette = Some(d.get(start..start + n).ok_or("cut short")?);
        start += n;
    }
    let raw = d.get(start..start + count * step).ok_or("cut short")?;
    let rgba = raw.chunks_exact(step).flat_map(|p| match (step, palette) {
        (1, Some(c)) => {
            let i = usize::from(p[0]) * 3;
            let c = c.get(i..i + 3).unwrap_or(&[0, 0, 0]);
            [c[2], c[1], c[0], if p[0] == 0 { 0 } else { 255 }]
        }
        (3, _) => match [p[2], p[1], p[0]] {
            [255, 0, 255] => [0, 0, 0, 0],
            [r, g, b] => [r, g, b, 255],
        },
        _ => [p[2], p[1], p[0], p[3]],
    });
    let image = Image {
        width,
        height,
        rgba: rgba.collect(),
    };
    Ok(if h[17] & 0x20 == 0 {
        image.flipped()
    } else {
        image
    })
}
