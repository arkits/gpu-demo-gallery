//! Bump maps: a world texture of format 5 is a height map, turned into du/dv when it is
//! uploaded (0x42ac40). Each mip level's heights are the level above averaged two by two;
//! each level's du/dv come from those heights through a wrapping 3x3 Sobel filter (0x42b03d):
//! the surface normal (-dh/dx, -dh/dy, 1), with heights a 255th, normalised; U is its y and V
//! its x, times 127 and divided by the level's number plus one, truncated. The picture holds
//! U and V biased by 128 in red and green, as the device's bump stage reads them.
use crate::image::Image;

/// Every level of the du/dv mip chain from a height map (its red channel).
pub fn levels(height: &Image) -> Vec<Image> {
    let (mut w, mut h) = (height.width.max(1) as usize, height.height.max(1) as usize);
    let mut heights: Vec<u8> = height.rgba.chunks_exact(4).map(|p| p[0]).collect();
    heights.resize(w * h, 0);
    let mut out = Vec::new();
    let mut level = 0;
    loop {
        out.push(dudv(&heights, w, h, level));
        if w == 1 && h == 1 {
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let at = |x: usize, y: usize| heights[y.min(h - 1) * w + x.min(w - 1)] as u32;
        let mut next = Vec::with_capacity(nw * nh);
        for y in 0..nh {
            for x in 0..nw {
                // 0x42ae36: one texel kept, two averaged, or four.
                let v = match (w, h) {
                    (1, 1) => at(0, 0),
                    (1, _) => (at(0, 2 * y) + at(0, 2 * y + 1)) >> 1,
                    (_, 1) => (at(2 * x, 0) + at(2 * x + 1, 0)) >> 1,
                    _ => {
                        (at(2 * x, 2 * y)
                            + at(2 * x + 1, 2 * y)
                            + at(2 * x, 2 * y + 1)
                            + at(2 * x + 1, 2 * y + 1))
                            >> 2
                    }
                };
                next.push(v as u8);
            }
        }
        heights = next;
        (w, h) = (nw, nh);
        level += 1;
    }
    out
}

fn dudv(heights: &[u8], w: usize, h: usize, level: usize) -> Image {
    let at = |x: usize, y: usize| heights[(y % h) * w + (x % w)] as f32;
    let mut rgba = Vec::with_capacity(w * h * 4);
    let scale = 127.0 / (level + 1) as f32;
    for y in 0..h {
        let (above, below) = (y + h - 1, y + 1);
        for x in 0..w {
            let (left, right) = (x + w - 1, x + 1);
            let k = 1.0 / 255.0;
            let column = |c: usize| at(c, above) + 2.0 * at(c, y) + at(c, below);
            let row = |r: usize| at(left, r) + 2.0 * at(x, r) + at(right, r);
            let gx = -(column(right) - column(left)) * k;
            let gy = -(row(below) - row(above)) * k;
            let inv = 1.0 / (gx * gx + gy * gy + 1.0).sqrt();
            // __ftol truncates towards zero.
            let u = (gy * inv * scale) as i32;
            let v = (gx * inv * scale) as i32;
            rgba.extend([(u + 128) as u8, (v + 128) as u8, 0, 255]);
        }
    }
    Image {
        width: w as u32,
        height: h as u32,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heights(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> Image {
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let v = f(x, y);
                rgba.extend([v, v, v, v]);
            }
        }
        Image {
            width: w,
            height: h,
            rgba,
        }
    }

    #[test]
    fn flat_is_unbent_and_chain_is_full() {
        let l = levels(&heights(8, 4, |_, _| 77));
        assert_eq!(l.len(), 4);
        assert_eq!((l[3].width, l[3].height), (1, 1));
        assert!(
            l.iter()
                .all(|i| i.rgba.chunks(4).all(|p| p[0] == 128 && p[1] == 128))
        );
    }

    #[test]
    fn rising_to_the_right_gives_negative_v() {
        // Heights climb 10 a texel in x: Sobel sums 4 * 20 / 255 = 0.3137, so
        // V = trunc(127 * -0.3137 / sqrt(1 + 0.3137^2)) = -38 and U = 0, away from the wrap.
        let l = levels(&heights(16, 16, |x, _| (x * 10) as u8));
        let p = &l[0].rgba[(5 * 16 + 5) * 4..];
        assert_eq!((p[0] as i32 - 128, p[1] as i32 - 128), (0, -38));
        // The next level halves its slope's weight: divided by two.
        let q = &l[1].rgba[(2 * 8 + 2) * 4..];
        assert!((q[1] as i32 - 128) < 0 && (q[1] as i32 - 128) > -38);
    }
}
