//! Presets (`presets/*.roc`), as 0x427e10 reads them: a 4-byte mark, then
//! tagged blocks "\0TAG\0" with the scene's seeds, transforms, textures,
//! lights, camera, rock parameters, waterfall emitters and bug camera.
use crate::Error;

#[derive(Clone, Debug, Default)]
pub struct Xform {
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
    pub translation: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Emitter {
    pub pos: [f32; 4],
    pub vel: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Preset {
    pub version: u32,
    pub seeds: [u32; 64],
    /// blobNoiseCoordXform1..3 translations (0x426f10 writes +0xf4).
    pub blob_rot: [[f32; 3]; 3],
    /// bkgNoiseCoordXform1..3 rotations and translations.
    pub bkg_rot: [[f32; 3]; 3],
    pub bkg_trans: [[f32; 3]; 3],
    /// Lichen numbers (1-based) and planar texture scales.
    pub lichen: [i32; 3],
    pub planar: [f32; 3],
    pub light_anim: bool,
    pub light_angle: f32,
    pub light_col: [[f32; 4]; 3],
    pub light_dir: [[f32; 3]; 3],
    /// distance, yaw, pitch, look-at.
    pub cam: [f32; 6],
    pub octave: [Xform; 4],
    pub prewarp: [Xform; 4],
    pub meta: Vec<u8>,
    pub emitters: Vec<Emitter>,
    pub bug_cam: bool,
}

struct Reader<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let s = self.d.get(self.at..self.at + n).ok_or("preset cut short")?;
        self.at += n;
        Ok(s)
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn f32(&mut self) -> Result<f32, Error> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn v3(&mut self) -> Result<[f32; 3], Error> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    /// A tag read with `fread(buf, 1, n)` and compared with strncmp(buf+1, tag).
    fn tag(&mut self, tag: &str, n: usize) -> Result<(), Error> {
        let s = self.take(n)?;
        if !s[1..].starts_with(tag.as_bytes()) {
            return Err(format!("preset: expected {tag}").into());
        }
        Ok(())
    }
}

/// The 4-byte mark every preset starts with (DAT_00687044).
pub const MARK: [u8; 4] = [0x27, 0x59, 0x46, 0x08];
/// The newest version the demo reads (DAT_00687040).
pub const VERSION: u32 = 4;

impl Preset {
    pub fn read(d: &[u8]) -> Result<Self, Error> {
        let mut r = Reader { d, at: 0 };
        if r.take(4)? != MARK {
            return Err("not a preset".into());
        }
        r.tag("VER", 5)?;
        let version = r.u32()?;
        if version == 0 || version > VERSION {
            return Err(format!("preset version {version}").into());
        }
        r.tag("RND", 5)?;
        let mut seeds = [0u32; 64];
        for s in &mut seeds {
            *s = r.u32()?;
        }
        r.tag("MTX", 5)?;
        let blob_rot = [r.v3()?, r.v3()?, r.v3()?];
        let bkg_rot = [r.v3()?, r.v3()?, r.v3()?];
        let bkg_trans = [r.v3()?, r.v3()?, r.v3()?];
        r.tag("TEX", 5)?;
        let lichen = [r.u32()? as i32, r.u32()? as i32, r.u32()? as i32];
        let planar = r.v3()?;
        r.tag("LIT", 5)?;
        let light_anim = r.take(1)?[0] != 0;
        let light_angle = r.f32()?;
        let mut light_col = [[0f32; 4]; 3];
        for c in &mut light_col {
            *c = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        }
        let light_dir = [r.v3()?, r.v3()?, r.v3()?];
        r.tag("CAM", 5)?;
        let mut cam = [0f32; 6];
        for c in &mut cam {
            *c = r.f32()?;
        }
        r.tag("NT1", 5)?;
        let mut octave: [Xform; 4] = Default::default();
        for o in &mut octave {
            o.rotation = r.v3()?;
        }
        for o in &mut octave {
            o.scale = r.v3()?;
        }
        for o in &mut octave {
            o.translation = r.v3()?;
        }
        r.tag("NT2", 5)?;
        let mut prewarp: [Xform; 4] = Default::default();
        for o in &mut prewarp {
            o.rotation = r.v3()?;
        }
        for o in &mut prewarp {
            o.scale = r.v3()?;
        }
        for o in &mut prewarp {
            o.translation = r.v3()?;
        }
        r.tag("ROCK_METADATA", 15)?;
        let len = if version < 3 { 0x500 } else { 0x640 };
        let meta = r.take(len)?.to_vec();
        let mut emitters = Vec::new();
        if version > 1 {
            r.tag("EMIT", 6)?;
            let n = r.u32()?;
            for _ in 0..n {
                let pos = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                let vel = r.v3()?;
                emitters.push(Emitter { pos, vel });
            }
        }
        let mut bug_cam = false;
        if version > 3 {
            r.tag("BUGCAM", 8)?;
            bug_cam = r.take(1)?[0] != 0;
        }
        r.tag("END", 5)?;
        Ok(Self {
            version,
            seeds,
            blob_rot,
            bkg_rot,
            bkg_trans,
            lichen,
            planar,
            light_anim,
            light_angle,
            light_col,
            light_dir,
            cam,
            octave,
            prewarp,
            meta,
            emitters,
            bug_cam,
        })
    }
}
