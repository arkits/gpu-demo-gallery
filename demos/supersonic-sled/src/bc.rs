//! BC1/BC2/BC3 decoding for adapters without block-compressed texture support.

use crate::image::{Fmt, Image};

fn rgb565(c: u16) -> [u8; 3] {
    let r = ((c >> 11) & 31) as u32;
    let g = ((c >> 5) & 63) as u32;
    let b = (c & 31) as u32;
    [
        ((r * 527 + 23) >> 6) as u8,
        ((g * 259 + 33) >> 6) as u8,
        ((b * 527 + 23) >> 6) as u8,
    ]
}

fn color_block(b: &[u8], out: &mut [[u8; 4]; 16], bc1: bool) {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (a, bb) = (rgb565(c0), rgb565(c1));
    let mut pal = [
        [a[0], a[1], a[2], 255],
        [bb[0], bb[1], bb[2], 255],
        [0; 4],
        [0; 4],
    ];
    let mix = |x: u8, y: u8, wx: u32, wy: u32| ((x as u32 * wx + y as u32 * wy) / (wx + wy)) as u8;
    if c0 > c1 || !bc1 {
        for k in 0..3 {
            pal[2][k] = mix(a[k], bb[k], 2, 1);
            pal[3][k] = mix(a[k], bb[k], 1, 2);
        }
        pal[2][3] = 255;
        pal[3][3] = 255;
    } else {
        for k in 0..3 {
            pal[2][k] = mix(a[k], bb[k], 1, 1);
        }
        pal[2][3] = 255;
        pal[3] = [0, 0, 0, 0];
    }
    let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for (i, px) in out.iter_mut().enumerate() {
        *px = pal[((bits >> (2 * i)) & 3) as usize];
    }
}

pub fn decompress(img: &Image) -> Image {
    let mut data = Vec::new();
    for layer in 0..img.layers {
        for m in 0..img.mips {
            let (w, h, _) = img.level_size(m);
            let src = &img.data[(layer * img.mips + m) as usize];
            let (bw, bh) = (w.div_ceil(4) as usize, h.div_ceil(4) as usize);
            let bs = if img.fmt == Fmt::Bc1 { 8 } else { 16 };
            let mut out = vec![0u8; (w * h * 4) as usize];
            for by in 0..bh {
                for bx in 0..bw {
                    let blk = &src[(by * bw + bx) * bs..(by * bw + bx + 1) * bs];
                    let mut px = [[0u8; 4]; 16];
                    match img.fmt {
                        Fmt::Bc1 => color_block(blk, &mut px, true),
                        Fmt::Bc2 => {
                            color_block(&blk[8..], &mut px, false);
                            for (i, p) in px.iter_mut().enumerate() {
                                let a = (blk[i / 2] >> (4 * (i % 2))) & 15;
                                p[3] = a * 17;
                            }
                        }
                        _ => {
                            color_block(&blk[8..], &mut px, false);
                            let (a0, a1) = (blk[0] as u32, blk[1] as u32);
                            let mut pal = [a0, a1, 0, 0, 0, 0, 0, 0];
                            if a0 > a1 {
                                for k in 1..7 {
                                    pal[k + 1] = ((7 - k as u32) * a0 + k as u32 * a1) / 7;
                                }
                            } else {
                                for k in 1..5 {
                                    pal[k + 1] = ((5 - k as u32) * a0 + k as u32 * a1) / 5;
                                }
                                pal[6] = 0;
                                pal[7] = 255;
                            }
                            let mut bits = 0u64;
                            for k in 0..6 {
                                bits |= (blk[2 + k] as u64) << (8 * k);
                            }
                            for (i, p) in px.iter_mut().enumerate() {
                                p[3] = pal[((bits >> (3 * i)) & 7) as usize] as u8;
                            }
                        }
                    }
                    for (i, p) in px.iter().enumerate() {
                        let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                        if x < w as usize && y < h as usize {
                            let o = (y * w as usize + x) * 4;
                            out[o..o + 4].copy_from_slice(p);
                        }
                    }
                }
            }
            data.push(out);
        }
    }
    Image {
        fmt: Fmt::Rgba8,
        data,
        ..img.clone()
    }
}
