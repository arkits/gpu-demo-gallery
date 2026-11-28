//! What every part shares: the scene world, textures, files and the random
//! generators.

use crate::Error;
use crate::data::Files;
use crate::image::{Image, Textures};
use crate::rng::{Rand, Rnd2, Rnd3};
use crate::scene::{Model, World};
use crate::tds;

pub struct Ctx {
    pub w: World,
    pub tex: Textures,
    pub files: Files,
    pub rand: Rand,
    pub rnd2: Rnd2,
    pub rnd3: Rnd3,
}

impl Ctx {
    pub fn new(files: Files) -> Ctx {
        Ctx { w: World::default(), tex: Textures::default(), files, rand: Rand::default(), rnd2: Rnd2::default(), rnd3: Rnd3::default() }
    }

    /// FUN_00448060 and the textures its materials name (0x10, flags 3).
    pub fn model(&mut self, name: &str, dir: &str) -> Result<Model, Error> {
        let f = tds::load(self.files.get(name)?).map_err(|e| format!("{name}: {e}"))?;
        let before = self.w.textures.len();
        let m = self.w.load_3ds(f, dir);
        for id in before..self.w.textures.len() {
            let n = self.w.textures[id].clone();
            if let Ok(mut im) = self.files.image(&n) {
                im.convert(0x10);
                self.tex.set(id, &n, &im, 3);
            }
        }
        Ok(m)
    }

    /// FUN_0040e980: a texture from a file.
    pub fn texture_file(&mut self, name: &str, bits: u32, flags: u32) -> Result<usize, Error> {
        let mut im = self.files.image(name)?;
        im.convert(bits);
        let id = self.w.new_texture(name);
        self.tex.set(id, name, &im, flags);
        Ok(id)
    }

    /// FUN_0040ea10: a texture from an image (converted to 0x10).
    pub fn texture_from(&mut self, name: &str, im: &Image, flags: u32) -> usize {
        self.texture_bits(name, im, 0x10, flags)
    }

    pub fn texture_bits(&mut self, name: &str, im: &Image, bits: u32, flags: u32) -> usize {
        let mut im = im.clone();
        im.convert(bits);
        let id = self.w.new_texture(name);
        self.tex.set(id, name, &im, flags);
        id
    }
}
