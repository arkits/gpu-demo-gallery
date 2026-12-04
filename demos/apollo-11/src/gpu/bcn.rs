//! BC1, BC3 and BC5 decoded to RGBA8 on the CPU, for GPUs without
//! `texture-compression-bc` (phones and most ARM GPUs). The block decoding is the
//! sushi-formats one (DXT1, DXT5, ATI2N), with BC5's channels in standard order.

use crate::ue::tex::Format;

/// RGBA8 texels of one `w` by `h` image held as 4x4 blocks.
pub fn decode(format: Format, w: u32, h: u32, data: &[u8]) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let (_, size) = format.block();
    let across = w.div_ceil(4);
    let mut out = vec![0; w * h * 4];
    for (i, b) in data.chunks_exact(size as usize).enumerate() {
        let px = block(format, b);
        let (bx, by) = (i % across * 4, i / across * 4);
        for (j, p) in px.iter().enumerate() {
            let (x, y) = (bx + j % 4, by + j / 4);
            if x < w && y < h {
                out[(y * w + x) * 4..][..4].copy_from_slice(p);
            }
        }
    }
    out
}

/// One 8-bit channel of a block (the BC3 alpha and BC4/BC5 encoding).
fn ramp(b: &[u8], i: usize) -> u8 {
    let (a0, a1) = (u32::from(b[0]), u32::from(b[1]));
    let mut ab = [0u8; 8];
    ab[..6].copy_from_slice(&b[2..8]);
    let code = (u64::from_le_bytes(ab) >> (3 * i) & 7) as u32;
    (match (code, a0 > a1) {
        (0, _) => a0,
        (1, _) => a1,
        (c, true) => ((8 - c) * a0 + (c - 1) * a1) / 7,
        (6, false) => 0,
        (7, false) => 255,
        (c, false) => ((6 - c) * a0 + (c - 1) * a1) / 5,
    }) as u8
}

fn block(format: Format, b: &[u8]) -> [[u8; 4]; 16] {
    if format == Format::Bc5 {
        return std::array::from_fn(|i| [ramp(b, i), ramp(&b[8..], i), 0, 255]);
    }
    let dxt1 = format == Format::Dxt1;
    let color = if dxt1 { b } else { &b[8..] };
    let c = [0, 2].map(|o| u16::from_le_bytes([color[o], color[o + 1]]));
    let rgb = c.map(|v| {
        let v = u32::from(v);
        [(v >> 11) * 255 / 31, (v >> 5 & 63) * 255 / 63, (v & 31) * 255 / 31]
    });
    let mix = |a: u32, b: u32, d: u32| [0, 1, 2].map(|i| (a * rgb[0][i] + b * rgb[1][i]) / d);
    let four = !dxt1 || c[0] > c[1];
    let pal = if four {
        [rgb[0], rgb[1], mix(2, 1, 3), mix(1, 2, 3)]
    } else {
        [rgb[0], rgb[1], mix(1, 1, 2), [0; 3]]
    };
    let bits = u32::from_le_bytes([color[4], color[5], color[6], color[7]]);
    std::array::from_fn(|i| {
        let k = (bits >> (2 * i) & 3) as usize;
        let a = if !dxt1 {
            ramp(b, i)
        } else if !four && k == 3 {
            0
        } else {
            255
        };
        [pal[k][0] as u8, pal[k][1] as u8, pal[k][2] as u8, a]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bc1_endpoints_and_thirds() {
        // Red 0xf800 and blue 0x001f, indices 0,1,2,3 in the first row.
        let b = [0x00, 0xf8, 0x1f, 0x00, 0b1110_0100, 0, 0, 0];
        let px = decode(Format::Dxt1, 4, 4, &b);
        assert_eq!(&px[0..4], &[255, 0, 0, 255]);
        assert_eq!(&px[4..8], &[0, 0, 255, 255]);
        assert_eq!(&px[8..12], &[170, 0, 85, 255]);
        assert_eq!(&px[12..16], &[85, 0, 170, 255]);
    }

    #[test]
    fn bc5_red_is_the_first_half() {
        let mut b = [0u8; 16];
        b[0] = 200; // red endpoints; all indices 0
        b[1] = 10;
        b[8] = 50; // green
        b[9] = 40;
        let px = decode(Format::Bc5, 4, 4, &b);
        assert_eq!(&px[0..4], &[200, 50, 0, 255]);
    }
}
