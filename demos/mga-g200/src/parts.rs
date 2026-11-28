//! Flat pictures on the screen (FUN_0040df72 / FUN_0040e0aa) and the two
//! parts made only of them: the star background (FUN_00407590) and
//! "Powered by" (FUN_004076e0).

use crate::render::{PVert, Renderer};
use crate::scene::Mtl;
use crate::{Ctx, Error};

/// A 640x480-screen picture: a texel rectangle `uv` shown at `pos`.
pub struct Pic {
    pub uv: [f32; 4],
    pub pos: [f32; 2],
    pub mtl: Mtl,
    pub tex_size: [f32; 2],
    /// +0x144 alpha, +0x148 depth.
    pub alpha: f32,
    pub z: f32,
}

impl Pic {
    pub fn new(c: &Ctx, tex: usize, img_w: u32, img_h: u32) -> Pic {
        let t = &c.tex.list[tex];
        Pic {
            uv: [0.0, 0.0, img_w as f32, img_h as f32],
            pos: [0.0, 0.0],
            mtl: Mtl { tex1: Some(tex), ..Default::default() },
            tex_size: [t.w as f32, t.h as f32],
            alpha: 0.0,
            z: 0.0,
        }
    }

    /// FUN_0040e0aa then renderer +0x54.
    pub fn draw(&self, r: &mut Renderer) {
        let screen = [640.0f32, 480.0];
        let mut s = [self.pos[0] + self.uv[0], self.pos[1] + self.uv[1], self.pos[0] + self.uv[2], self.pos[1] + self.uv[3]];
        let mut t = self.uv;
        for k in 0..2 {
            if screen[k] < s[k] {
                return;
            }
            if s[2 + k] < 0.0 {
                return;
            }
            if s[k] < 0.0 {
                t[k] -= s[k];
                s[k] = 0.0;
            }
            if screen[k] < s[2 + k] {
                t[2 + k] -= s[2 + k] - screen[k];
                s[2 + k] = screen[k];
            }
        }
        let (iu, iv) = (1.0 / self.tex_size[0], 1.0 / self.tex_size[1]);
        let z = if self.z == 0.0 { 0.0001 } else { self.z };
        let v = |x: f32, y: f32, u: f32, vv: f32| PVert {
            x: x / 640.0,
            y: y / 480.0,
            z,
            w: 1.0 / z,
            rgb: [1.0; 3],
            uv: [u * iu, vv * iv],
            uv2: [0.0; 2],
        };
        let quad = [v(s[0], s[1], t[0], t[1]), v(s[2], s[1], t[2], t[1]), v(s[2], s[3], t[2], t[3]), v(s[0], s[3], t[0], t[3])];
        r.set_material(&self.mtl);
        r.draw(&quad, self.alpha, [1.0; 3], &self.mtl);
    }
}

pub struct Space {
    pic: Pic,
    /// +0x10.
    pub on: bool,
}

impl Space {
    pub fn new(c: &mut Ctx) -> Result<Space, Error> {
        let im = c.files.image("matrox.dat/space.jpg")?;
        let t = c.texture_file("matrox.dat/space.jpg", 0x10, 1)?;
        let mut pic = Pic::new(c, t, im.w, im.h);
        pic.uv = [0.0, 0.0, 640.0, 480.0];
        pic.mtl.set_src(1);
        pic.mtl.set_dst(0);
        Ok(Space { pic, on: false })
    }
    pub fn frame(&mut self, r: &mut Renderer) {
        if !self.on {
            return;
        }
        r.end();
        self.pic.draw(r);
        r.end();
    }
}

pub struct Powered {
    pics: [Pic; 2],
    /// +0x14 fade, +0x1c on.
    fade: f32,
    pub on: bool,
}

impl Powered {
    pub fn new(c: &mut Ctx) -> Result<Powered, Error> {
        let mut make = |name: &str, x: f32| -> Result<Pic, Error> {
            let im = c.files.image(name)?;
            let t = c.texture_file(name, 0x10, 0)?;
            let mut p = Pic::new(c, t, im.w, im.h);
            p.pos = [x, -168.0];
            p.uv = [0.0, 0.0, 256.0, 256.0];
            p.mtl.set_src(4);
            p.mtl.set_dst(1);
            Ok(p)
        };
        let a = make("matrox.dat/powered1.jpg", 64.0)?;
        let b = make("matrox.dat/powered2.jpg", 320.0)?;
        Ok(Powered { pics: [a, b], fade: 0.0, on: false })
    }
    /// FUN_004076c0.
    pub fn reset(&mut self) {
        self.on = false;
        self.fade = 0.0;
    }
    pub fn frame(&mut self, r: &mut Renderer, dt: i32) {
        if !self.on {
            return;
        }
        self.fade += (dt as f64 * 0.03) as f32;
        if 100.0 < self.fade {
            self.fade = 100.0;
        }
        let a = (self.fade as f64 * 0.01) as f32;
        r.end();
        for p in &mut self.pics {
            p.alpha = a;
            p.draw(r);
        }
        r.end();
    }
}

/// A full-screen multiply by grey `g` (material mode 1, ZERO / SRCCOLOR,
/// constant colour, alpha 0.5), as both loops fade with.
pub fn fade(r: &mut Renderer, g: f32, z: f32, w: f32) {
    let mut m = Mtl::default();
    m.set_mode(1);
    m.set_src(0);
    m.set_dst(2);
    m.shading = 0;
    m.diffuse = [g; 3];
    r.end();
    r.state(0, true);
    let v = |x: f32, y: f32| PVert { x, y, z, w, rgb: [1.0; 3], ..Default::default() };
    let quad = [v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)];
    r.set_material(&m);
    r.draw(&quad, 0.5, [1.0; 3], &m);
    r.state(0, false);
}
