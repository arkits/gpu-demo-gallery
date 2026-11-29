//! DDS textures as the demo ships them (written by NVIDIA Texture Tools):
//! DXT1, DXT5, ATI2 (BC5), A8R8G8B8 and A16B16G16R16F (fourcc 113), 2D or cube.

use crate::res::reader::Rd;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bc1,
    Bc3,
    Bc5,
    Bgra8,
    Rgba16f,
}

impl Format {
    /// Bytes per 4×4 block (or per pixel for uncompressed formats) and block size.
    pub fn block(self) -> (usize, usize) {
        match self {
            Format::Bc1 => (8, 4),
            Format::Bc3 | Format::Bc5 => (16, 4),
            Format::Bgra8 => (4, 1),
            Format::Rgba16f => (8, 1),
        }
    }
    pub fn level_size(self, w: u32, h: u32) -> usize {
        let (b, s) = self.block();
        let bw = (w as usize).div_ceil(s);
        let bh = (h as usize).div_ceil(s);
        bw * bh * b
    }
}

pub struct Dds<'a> {
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub faces: u32,
    pub format: Format,
    pub data: &'a [u8],
}

pub fn parse(d: &[u8]) -> Result<Dds<'_>, String> {
    if d.get(..4) != Some(b"DDS ") {
        return Err("not a DDS".into());
    }
    let mut r = Rd::at(d, 12);
    let height = r.u32();
    let width = r.u32();
    let mut r = Rd::at(d, 28);
    let mips = r.u32().max(1);
    let mut r = Rd::at(d, 80);
    let pf_flags = r.u32();
    let fourcc = r.bytes(4).to_vec();
    let bits = r.u32();
    let masks = [r.u32(), r.u32(), r.u32(), r.u32()];
    let caps2 = Rd::at(d, 112).u32();
    let format = if pf_flags & 4 != 0 {
        match &fourcc[..] {
            b"DXT1" => Format::Bc1,
            b"DXT5" => Format::Bc3,
            b"ATI2" => Format::Bc5,
            [113, 0, 0, 0] => Format::Rgba16f,
            f => return Err(format!("DDS fourcc {f:?}")),
        }
    } else if bits == 32 && masks == [0xff0000, 0xff00, 0xff, 0xff00_0000] {
        Format::Bgra8
    } else {
        return Err(format!("DDS format bits {bits} masks {masks:x?}"));
    };
    let faces = if caps2 & 0x200 != 0 { 6 } else { 1 };
    Ok(Dds {
        width,
        height,
        mips,
        faces,
        format,
        data: &d[128..],
    })
}

impl Dds<'_> {
    /// (face, mip, width, height, bytes)
    pub fn levels(&self) -> Vec<(u32, u32, u32, u32, &[u8])> {
        let mut out = Vec::new();
        let mut o = 0;
        for face in 0..self.faces {
            for m in 0..self.mips {
                let w = (self.width >> m).max(1);
                let h = (self.height >> m).max(1);
                let n = self.format.level_size(w, h);
                let Some(b) = self.data.get(o..o + n) else {
                    return out;
                };
                out.push((face, m, w, h, b));
                o += n;
            }
        }
        out
    }
}

/// Decodes a BC1/BC3/BC5 block row-major into RGBA8 (fallback when the GPU has
/// no BC support). BC5 gives (r, g, 0, 255) like D3D's BC5_UNORM.
pub fn decode_block(f: Format, b: &[u8], out: &mut [[u8; 4]; 16]) {
    fn c565(c: u16) -> [u8; 3] {
        let r = ((c >> 11) & 31) as u32;
        let g = ((c >> 5) & 63) as u32;
        let b = (c & 31) as u32;
        [
            (r * 255 / 31) as u8,
            (g * 255 / 63) as u8,
            (b * 255 / 31) as u8,
        ]
    }
    fn color(b: &[u8], out: &mut [[u8; 4]; 16], alpha1: bool) {
        let c0 = u16::from_le_bytes([b[0], b[1]]);
        let c1 = u16::from_le_bytes([b[2], b[3]]);
        let (a, bb) = (c565(c0), c565(c1));
        let mut p = [[0u8; 4]; 4];
        p[0] = [a[0], a[1], a[2], 255];
        p[1] = [bb[0], bb[1], bb[2], 255];
        if c0 > c1 || !alpha1 {
            for i in 0..3 {
                p[2][i] = ((2 * a[i] as u32 + bb[i] as u32) / 3) as u8;
                p[3][i] = ((a[i] as u32 + 2 * bb[i] as u32) / 3) as u8;
            }
            p[2][3] = 255;
            p[3][3] = 255;
        } else {
            for i in 0..3 {
                p[2][i] = ((a[i] as u32 + bb[i] as u32) / 2) as u8;
            }
            p[2][3] = 255;
            p[3] = [0, 0, 0, 0];
        }
        let bits = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        for (i, o) in out.iter_mut().enumerate() {
            let px = p[(bits >> (2 * i) & 3) as usize];
            o[..3].copy_from_slice(&px[..3]);
            if alpha1 {
                o[3] = px[3];
            }
        }
    }
    fn alpha(b: &[u8]) -> [u8; 16] {
        let (a0, a1) = (b[0] as u32, b[1] as u32);
        let mut t = [0u32; 8];
        t[0] = a0;
        t[1] = a1;
        if a0 > a1 {
            for i in 1..7 {
                t[i + 1] = ((7 - i as u32) * a0 + i as u32 * a1) / 7;
            }
        } else {
            for i in 1..5 {
                t[i + 1] = ((5 - i as u32) * a0 + i as u32 * a1) / 5;
            }
            t[6] = 0;
            t[7] = 255;
        }
        let mut bits = 0u64;
        for (i, &x) in b[2..8].iter().enumerate() {
            bits |= (x as u64) << (8 * i);
        }
        std::array::from_fn(|i| t[(bits >> (3 * i) & 7) as usize] as u8)
    }
    match f {
        Format::Bc1 => color(b, out, true),
        Format::Bc3 => {
            color(&b[8..16], out, false);
            let a = alpha(&b[..8]);
            for i in 0..16 {
                out[i][3] = a[i];
            }
        }
        Format::Bc5 => {
            let r = alpha(&b[..8]);
            let g = alpha(&b[8..16]);
            for i in 0..16 {
                out[i] = [r[i], g[i], 0, 255];
            }
        }
        _ => {}
    }
}
