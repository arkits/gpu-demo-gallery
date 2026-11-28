//! Textures as si_Texture makes them (0x452ba0): 16-bit surfaces in the shipped
//! configuration (texture_format 0: pictures RGB565, opaque .pic ARGB1555, blending .pic
//! ARGB4444), with every mip level box-filtered from the first, already-reduced level
//! (0x4423d0), down to 1x1. The GPU reads the reduced levels back to 8 bits per channel.
use crate::d3d::{Device, Gpu, TextureId};
use crate::image::Image;
use crate::scene::Class;

/// Pack then unpack a pixel as 0x441890 and 0x441560 do: what the surface holds, in the
/// 8-bit form the exe's own filters read (low bits zero).
fn reduce(class: Class, p: [u8; 4]) -> [u8; 4] {
    let [r, g, b, a] = p;
    match class {
        Class::Picture => [r & 0xf8, g & 0xfc, b & 0xf8, 255],
        Class::Opaque => [
            r & 0xf8,
            g & 0xf8,
            b & 0xf8,
            if a & 0x80 != 0 { 255 } else { 0 },
        ],
        Class::Alpha => [r & 0xf0, g & 0xf0, b & 0xf0, a & 0xf0],
        Class::Bump => p,
    }
}

/// How the hardware widens a surface's channels when it samples them.
fn widen(class: Class, p: [u8; 4]) -> [u8; 4] {
    let w5 = |v: u8| v | (v >> 5);
    let w6 = |v: u8| v | (v >> 6);
    let w4 = |v: u8| v | (v >> 4);
    let [r, g, b, a] = p;
    match class {
        Class::Picture => [w5(r), w6(g), w5(b), a],
        Class::Opaque => [w5(r), w5(g), w5(b), a],
        Class::Alpha => [w4(r), w4(g), w4(b), w4(a)],
        Class::Bump => p,
    }
}

/// Mean of each 2^level square of the first level (0x4423d0), shifted down.
fn level(base: &Image, shift: u32) -> Image {
    let (w, h) = ((base.width >> shift).max(1), (base.height >> shift).max(1));
    let n = 1u32 << shift;
    let (bw, bh) = (base.width, base.height);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut s = [0u32; 4];
            for dy in 0..n.min(bh) {
                for dx in 0..n.min(bw) {
                    let (sx, sy) = ((x * n + dx).min(bw - 1), (y * n + dy).min(bh - 1));
                    let i = ((sy * bw + sx) * 4) as usize;
                    for c in 0..4 {
                        s[c] += u32::from(base.rgba[i + c]);
                    }
                }
            }
            let count = n.min(bw) * n.min(bh);
            let sh = count.trailing_zeros();
            rgba.extend(s.map(|v| (v >> sh) as u8));
        }
    }
    Image {
        width: w,
        height: h,
        rgba,
    }
}

/// The surfaces of a texture, widest first.
pub fn levels(image: &Image, class: Class) -> Vec<Image> {
    let base = image.clone().map(|p| reduce(class, p));
    let mut out = Vec::new();
    let mut shift = 0;
    loop {
        let l = if shift == 0 {
            base.clone()
        } else {
            level(&base, shift).map(|p| reduce(class, p))
        };
        let done = l.width == 1 && l.height == 1;
        out.push(l.map(|p| widen(class, p)));
        if done {
            break;
        }
        shift += 1;
    }
    out
}

pub fn upload(gpu: &Gpu, dev: &mut Device, image: &Image, class: Class) -> TextureId {
    dev.texture_levels(gpu, &levels(image, class))
}

/// A bump map as the bump stage reads it: du and dv biased by 128 in red and green,
/// mip levels as 0x452ef0 makes them (signed means of the first level).
pub fn upload_bump(gpu: &Gpu, dev: &mut Device, w: u32, h: u32, d: &[[i8; 2]]) -> TextureId {
    let mut levels = Vec::new();
    let mut shift = 0;
    loop {
        let (lw, lh) = ((w >> shift).max(1), (h >> shift).max(1));
        let n = 1u32 << shift;
        let mut rgba = Vec::with_capacity((lw * lh * 4) as usize);
        for y in 0..lh {
            for x in 0..lw {
                let (mut su, mut sv) = (0i32, 0i32);
                for dy in 0..n.min(h) {
                    for dx in 0..n.min(w) {
                        let (sx, sy) = ((x * n + dx).min(w - 1), (y * n + dy).min(h - 1));
                        let p = d[(sy * w + sx) as usize];
                        su += i32::from(p[0]);
                        sv += i32::from(p[1]);
                    }
                }
                let sh = 2 * shift;
                let (u, v) = ((su >> sh) as i8, (sv >> sh) as i8);
                rgba.extend([
                    (i32::from(u) + 128) as u8,
                    (i32::from(v) + 128) as u8,
                    255,
                    255,
                ]);
            }
        }
        levels.push(Image {
            width: lw,
            height: lh,
            rgba,
        });
        if lw == 1 && lh == 1 {
            break;
        }
        shift += 1;
    }
    dev.texture_levels(gpu, &levels)
}
