//! UTexture2D / UTextureCube cooked platform data.
//!
//! After the properties: two FStripDataFlags (UTexture, UTexture2D), u32
//! bCooked, then per pixel format: FName format (None ends the list), skip
//! offset (absolute), SizeX, SizeY, NumSlices, PixelFormat string, FirstMip,
//! mips (u32 bCooked, bulk data, SizeX, SizeY). Cube faces are the slices of
//! each mip, stored one after another.

use super::pkg::{Package, Props, Result, err};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Dxt1,
    Dxt5,
    Bc5,
    G8,
    Bgra8,
    FloatRgba,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        Some(match s {
            "PF_DXT1" => Format::Dxt1,
            "PF_DXT5" => Format::Dxt5,
            "PF_BC5" => Format::Bc5,
            "PF_G8" => Format::G8,
            "PF_B8G8R8A8" => Format::Bgra8,
            "PF_FloatRGBA" => Format::FloatRgba,
            _ => return None,
        })
    }
    /// (block width, bytes per block)
    pub fn block(self) -> (u32, u32) {
        match self {
            Format::Dxt1 => (4, 8),
            Format::Dxt5 | Format::Bc5 => (4, 16),
            Format::G8 => (1, 1),
            Format::Bgra8 => (1, 4),
            Format::FloatRgba => (1, 8),
        }
    }
    pub fn mip_bytes(self, w: u32, h: u32) -> usize {
        let (b, n) = self.block();
        (w.div_ceil(b) * h.div_ceil(b) * n) as usize
    }
}

pub struct Mip {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct Texture {
    pub name: String,
    pub cube: bool,
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub mips: Vec<Mip>,
    pub props: Props,
}

impl Texture {
    pub fn srgb(&self) -> bool {
        self.props.bool("SRGB").unwrap_or(true)
    }
    pub fn address(&self, axis: &str) -> &str {
        self.props.enm(axis).unwrap_or("TA_Wrap")
    }
    pub fn filter(&self) -> &str {
        self.props.enm("Filter").unwrap_or("TF_Default")
    }
}

pub fn load(pkg: &Package, exp: i32) -> Result<Texture> {
    let e = pkg.export(exp);
    let cube = match pkg.class_name(e) {
        "Texture2D" => false,
        "TextureCube" => true,
        c => return err(format!("{}: {c} is not a texture", pkg.path)),
    };
    let (props, mut r) = pkg.read_props(exp)?;
    r.skip(4)?;
    let _cooked = r.u32()?;
    let pf = pkg.fname(&mut r)?;
    if pf == "None" {
        return err(format!("{}: no platform data", pkg.path));
    }
    let _skip = r.i32()?;
    let width = r.u32()?;
    let height = r.u32()?;
    let slices = r.u32()?;
    let fs = r.fstr()?;
    let Some(format) = Format::parse(&fs) else {
        return err(format!("{}: pixel format {fs}", pkg.path));
    };
    let _first = r.i32()?;
    let n = r.count()?;
    let mut mips = Vec::with_capacity(n);
    for _ in 0..n {
        r.u32()?;
        let data = pkg.bulk(&mut r)?.to_vec();
        let w = r.u32()?;
        let h = r.u32()?;
        let want = format.mip_bytes(w, h) * slices as usize;
        if data.len() != want {
            return err(format!(
                "{}: mip {w}x{h} has {} bytes, want {want}",
                pkg.path,
                data.len()
            ));
        }
        mips.push(Mip {
            width: w,
            height: h,
            data,
        });
    }
    Ok(Texture {
        name: e.name.clone(),
        cube,
        format,
        width,
        height,
        mips,
        props,
    })
}
