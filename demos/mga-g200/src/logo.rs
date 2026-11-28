//! The Matrox logo (set up in the main function, frame FUN_00406660, reset
//! FUN_00406590) and its "LineFlare" of leaves (FUN_00401930, draw
//! FUN_004020d0).

use crate::image::Image;
use crate::math::{M34, V3};
use crate::parts::Pic;
use crate::render::{PVert, Renderer};
use crate::scene::{Id, Kind, Mtl, World};
use crate::{Ctx, Error};

pub struct LineFlare {
    pub node: Id,
    leaves: Vec<Id>,
    speeds: Vec<f32>,
    glow_mtl: Mtl,
    /// Glow sprite +0x100.
    pub glow_alpha: f32,
}

impl LineFlare {
    fn new(c: &mut Ctx, glow: &Image, ray: &Image, n: usize) -> Result<LineFlare, Error> {
        let ray_t = c.texture_from("ALineFlare", ray, 1);
        let glow_t = c.texture_from("LineFlareGlow", glow, 1);
        let mut rm = Mtl { tex1: Some(ray_t), ..Default::default() };
        rm.set_src(4);
        rm.set_dst(1);
        rm.set_mode(1);
        let ray_m = c.w.mtl(rm);
        let mut gm = Mtl { tex1: Some(glow_t), ..Default::default() };
        gm.set_src(4);
        gm.set_dst(1);
        gm.set_mode(1);
        let node = c.w.add("", Kind::Dummy);
        c.w.nodes[node].kind = Kind::LineFlare;
        let leaf = c.model("matrox.dat/leaf.3ds", "matrox.dat/")?;
        let src = c.w.find(&leaf, "Leaf").ok_or("Leaf")?;
        let mut leaves = vec![];
        for _ in 0..n {
            let k = c.w.clone_mesh(src);
            let mi = c.w.mesh_of(k);
            for v in &mut c.w.meshes[mi].verts {
                v.p.1 = ((v.p.1 as f64 - 280.0) * 7.5) as f32;
            }
            let s = (c.rnd3.next() % 1.0 - -0.8) as f32;
            for v in &mut c.w.meshes[mi].verts {
                v.p = v.p.scale(s);
            }
            for f in &mut c.w.meshes[mi].faces {
                f.mtl = Some(ray_m);
                f.alpha = 0.3;
            }
            c.w.meshes[mi].bounds();
            c.w.attach(k, node);
            leaves.push(k);
        }
        let speeds: Vec<f32> = (0..n).map(|_| ((c.rnd3.next() - 5.0) * 0.035) as f32).collect();
        for _ in 0..600 {
            for (i, &l) in leaves.iter().enumerate() {
                let r = M34::euler(0.0, (speeds[i] as f64 * 0.05) as f32, 0.0);
                let m = &mut c.w.nodes[l].local;
                *m = M34 { r: M34::mul3(&m.r, &r.r), t: r.rotate(m.t) };
            }
        }
        Ok(LineFlare { node, leaves, speeds, glow_mtl: gm, glow_alpha: 1.0 })
    }

    /// FUN_00402090.
    fn reset(&mut self, c: &mut Ctx) {
        for s in &mut self.speeds {
            *s = ((c.rnd3.next() - 5.0) * 0.035) as f32;
        }
    }
}

impl World {
    /// FUN_004020d0: the glow at the flare's origin, then the leaves turn.
    pub fn draw_lineflare(&mut self, n: Id, lf: &LineFlareRef, r: &mut Renderer, cam: Id, paused: bool) {
        let camn = self.nodes[cam].clone();
        let crate::scene::Kind::Camera(cm) = &camn.kind else { return };
        let m = self.object_to_camera_pub(&self.nodes[n].world, &camn, cm);
        let p = m.apply(V3::ZERO);
        let w = 1.0 / p.2;
        let (cx, cy, hw, hh) = cm.half_pub();
        let sx = w * hw * p.0 + cx;
        let sy = p.1 * hh * w + cy;
        if p.2 <= 1.0 && cm.near / cm.far <= p.2 {
            let h = ((hw * 60.0) / (cm.far * p.2)) * cm.zoom;
            let mut a = [sx - h, sy - h];
            let mut b = [sx + h, sy + h];
            let mut uva = [0.0f32, 0.0];
            let mut uvb = [1.0f32, 1.0];
            let lo = [cm.vp[0], cm.vp[1]];
            let hi = [cm.vp[2], cm.vp[3]];
            let ext = [(b[0] - a[0]) * 0.5, (b[1] - a[1]) * 0.5];
            let mut ok = true;
            for k in 0..2 {
                if hi[k] < a[k] || b[k] < lo[k] {
                    ok = false;
                    break;
                }
                if a[k] < lo[k] {
                    uva[k] += (lo[k] - a[k]) * 0.5 / ext[k];
                    a[k] = lo[k];
                }
                if hi[k] < b[k] {
                    uvb[k] += (hi[k] - b[k]) * 0.5 / ext[k];
                    b[k] = hi[k];
                }
            }
            if ok && 0.0 < b[0] - a[0] && 0.0 < b[1] - a[1] {
                let v = |x: f32, y: f32, u: f32, vv: f32| PVert { x, y, z: p.2, w, rgb: [1.0; 3], uv: [u, vv], uv2: [0.0; 2] };
                let quad = [
                    v(a[0], a[1], uva[0], uva[1]),
                    v(b[0], a[1], uvb[0], uva[1]),
                    v(b[0], b[1], uvb[0], uvb[1]),
                    v(a[0], b[1], uva[0], uvb[1]),
                ];
                let mut gm = lf.glow_mtl.clone();
                gm.shading = 1;
                r.set_material(&gm);
                r.draw(&quad, lf.glow_alpha, [1.0; 3], &gm);
            }
            r.end();
            if !paused {
                for (i, &l) in lf.leaves.iter().enumerate() {
                    let rot = M34::euler(0.0, (lf.speeds[i] as f64 * 0.05) as f32, 0.0);
                    let m = &mut self.nodes[l].local;
                    *m = M34 { r: M34::mul3(&m.r, &rot.r), t: rot.apply(m.t) };
                }
            }
        }
    }
}

/// What the draw needs from a LineFlare.
pub struct LineFlareRef {
    pub leaves: Vec<Id>,
    pub speeds: Vec<f32>,
    pub glow_mtl: Mtl,
    pub glow_alpha: f32,
}

pub struct Logo {
    scene: Id,
    cam: Id,
    pub flare: LineFlare,
    m1: Pic,
    m2: Pic,
    first: bool,
    /// +0x80 phase, +0x84 time, +0x88 leaf alpha, +0x8c leaf height,
    /// +0x90 wipe, +0x98 on, +4 finished.
    w80: f32,
    w84: f32,
    a88: f32,
    a8c: f32,
    w90: f32,
    pub on: bool,
    done: bool,
}

impl Logo {
    pub fn new(c: &mut Ctx) -> Result<Logo, Error> {
        let scene = c.w.scene();
        let cam = c.w.camera();
        c.w.attach(cam, scene);
        let light = c.w.light();
        {
            let l = c.w.lamp(light);
            l.inner = 20000.0;
            l.set_range(20000.0);
            l.set_mult(1.0);
            l.color = [1.0; 3];
        }
        c.w.attach(light, scene);
        c.w.nodes[light].local = M34::IDENTITY;
        c.w.nodes[light].local.t = V3(0.0, 0.0, 360.0);
        let glow = c.files.image("matrox.dat/glow2.jpg")?;
        let ray = c.files.image("matrox.dat/ray.jpg")?;
        let flare = LineFlare::new(c, &glow, &ray, 0x40)?;
        c.w.attach(flare.node, scene);
        let mut make = |rgb: &str, alpha: &str, x: f32| -> Result<Pic, Error> {
            let mut im = c.files.image(rgb)?;
            let a = c.files.image(alpha)?;
            merge_alpha(&mut im, &a);
            let t = c.texture_bits("Matrox", &im, 0x20, 0);
            let mut p = Pic::new(c, t, im.w, im.h);
            p.pos = [x, 256.0];
            p.mtl.set_src(1);
            p.mtl.set_dst(5);
            Ok(p)
        };
        let mut m1 = make("matrox.dat/matrox1.jpg", "matrox.dat/matrox1a.jpg", 64.0)?;
        let mut m2 = make("matrox.dat/matrox2.jpg", "matrox.dat/matrox2a.jpg", 320.0)?;
        m1.uv = [0.0, 0.0, 256.0, 256.0];
        m2.uv = [0.0, 0.0, 0.0, 256.0];
        {
            let cm = c.w.cam(cam);
            cm.near = 0.0;
            cm.far = 10000.0;
            cm.viewport(0.0, 0.0, 1.0, 1.0);
        }
        {
            let s = c.w.scene_p(scene);
            s.fog_mode = 0;
            s.ambient = [0.1, 0.15, 0.25];
        }
        Ok(Logo { scene, cam, flare, m1, m2, first: true, w80: 0.0, w84: 0.0, a88: 0.0, a8c: 0.0, w90: 0.0, on: false, done: false })
    }

    /// FUN_00406590.
    pub fn reset(&mut self, c: &mut Ctx) {
        self.done = false;
        self.flare.reset(c);
        c.w.nodes[self.cam].local.t = V3(0.0, 120.0, 0.0);
        if self.first {
            let e = M34::euler(0.981_747_75, 1.570_796_4, 0.0);
            c.w.nodes[self.cam].local.pre_rotate(&e);
            self.first = false;
        }
        self.w80 = -0.785_398_2;
        self.a88 = 0.0;
        self.a8c = 0.0;
        self.on = false;
        self.w84 = 0.0;
    }

    /// FUN_00406660.
    pub fn frame(&mut self, c: &mut Ctx, r: &mut Renderer, dt: i32, paused: bool) {
        if !self.on {
            return;
        }
        let f3 = dt as f32;
        self.w84 -= (f3 as f64 * -0.05) as f32;
        let w = self.w84;
        if w < 20.0 {
            self.a88 = (w as f64 * 0.05) as f32;
            self.a8c = 40.0 - w;
        } else if w < 40.0 {
            self.a88 = 1.0;
            self.a8c = 40.0 - w;
        } else if w < 60.0 {
            self.a88 = 1.0;
            self.a8c = 0.0;
        } else if w <= 298.0 {
            if w <= 270.0 {
                self.a8c = 0.0;
            } else {
                self.a8c -= (f3 as f64 * 0.02) as f32;
            }
            if w <= 250.0 {
                self.a88 = 1.0;
            } else {
                self.a88 -= (f3 as f64 * 0.001) as f32;
            }
            if self.a88 < 0.0 {
                self.a88 = 0.0;
            }
            self.w80 += (f3 as f64 * 0.0005) as f32;
        } else {
            self.a88 -= (f3 as f64 * 0.002) as f32;
            if self.a88 < 0.0 {
                self.a88 = 0.0;
            }
            self.a8c -= (f3 as f64 * 0.02) as f32;
            if 380.0 < w {
                self.done = true;
            }
        }
        if !self.done {
            for &l in &self.flare.leaves {
                let mi = c.w.mesh_of(l);
                let md = &mut c.w.meshes[mi];
                for f in &mut md.faces {
                    f.alpha = self.a88;
                }
                for v in &mut md.verts {
                    v.p.1 = self.a8c - -30.0;
                }
            }
        }
        self.flare.glow_alpha = self.a88;
        let s = (self.w80 as f64).sin();
        let cz = if 150.0 <= self.w84 {
            ((-12.0 - s * -88.0) - self.a8c as f64 * 0.4) as f32
        } else {
            ((s * 88.0 - self.a8c as f64 * -0.8) - 12.0) as f32
        };
        c.w.nodes[self.cam].local.t.2 = cz;
        let mut w90 = (115.0 - s * -144.0) as f32;
        if w90 < 0.0 {
            w90 = 0.0;
        }
        if 256.0 < w90 {
            w90 = 256.0;
        }
        self.w90 = w90;
        self.m1.uv[2] = if 128.0 <= w90 { 256.0 } else { w90 + w90 };
        self.m2.uv[2] = if 128.0 <= w90 { (w90 - 128.0) * 2.0 } else { 0.0 };
        r.end();
        self.m1.draw(r);
        self.m2.draw(r);
        r.end();
        if !self.done {
            let lf = LineFlareRef {
                leaves: self.flare.leaves.clone(),
                speeds: self.flare.speeds.clone(),
                glow_mtl: self.flare.glow_mtl.clone(),
                glow_alpha: self.flare.glow_alpha,
            };
            c.w.render_with(self.scene, self.cam, r, &mut |w, n, r, cam| {
                if n == self.flare.node {
                    w.draw_lineflare(n, &lf, r, cam, paused);
                }
            });
        }
    }
}

/// FUN_004063f0: the second picture's brightness becomes the alpha.
fn merge_alpha(im: &mut Image, a: &Image) {
    im.convert(0x20);
    for (p, q) in im.px.iter_mut().zip(&a.px) {
        p[3] = q[0];
    }
}
