//! The cloud layers between the seabed and the globe (set up in the main
//! function, frame FUN_00406d80, reset FUN_00406c20).

use crate::math::{M34, V3};
use crate::render::Renderer;
use crate::scene::{Id, Mtl};
use crate::{Ctx, Error};

pub struct Heaven {
    scenes: [Id; 4],
    cams: [Id; 4],
    surfs: [Id; 4],
    mtls: [usize; 4],
    /// +0x44 progress, +0x48.. alphas of Surf04, 03, 02, 01.
    p: f32,
    a: [f32; 4],
    first: bool,
    /// +0x64 started, +0x68 finished, +0x6c the globe may start.
    pub started: bool,
    pub finished: bool,
    pub globe_cue: bool,
}

impl Heaven {
    pub fn new(c: &mut Ctx) -> Result<Heaven, Error> {
        let mut scenes = [0; 4];
        let mut cams = [0; 4];
        for i in 0..4 {
            scenes[i] = c.w.scene();
            cams[i] = c.w.camera();
            c.w.attach(cams[i], scenes[i]);
            let cm = c.w.cam(cams[i]);
            cm.near = 0.0;
            cm.far = if i == 3 { 700.0 } else { 600.0 };
            cm.viewport(0.0, 0.0, 1.0, 1.0);
            let s = c.w.scene_p(scenes[i]);
            s.ambient = [1.0; 3];
            s.fog_mode = 0;
        }
        let file = c.model("matrox.dat/heaven.3ds", "matrox.dat/")?;
        let mut surfs = [0; 4];
        for (i, name) in ["Surf01", "Surf02", "Surf03", "Surf04"].iter().enumerate() {
            let n = c.w.find(&file, name).ok_or("heaven surface")?;
            let local = c.w.nodes[n].local;
            let k = c.w.clone_mesh(n);
            c.w.nodes[k].local = local;
            surfs[i] = k;
        }
        let mut mtls = [0; 4];
        for (i, name) in ["clouds4", "clouds3", "clouds2", "clouds1"].iter().enumerate() {
            let t = c.texture_file(&format!("matrox.dat/{name}.jpg"), 0x10, 3)?;
            let mut m = Mtl { tex1: Some(t), ..Default::default() };
            m.set_src(4);
            m.set_dst(1);
            m.set_mode(1);
            mtls[i] = c.w.mtl(m);
            let mi = c.w.mesh_of(surfs[i]);
            for f in &mut c.w.meshes[mi].faces {
                f.mtl = Some(mtls[i]);
                f.alpha = 0.0;
            }
            c.w.attach(surfs[i], scenes[i]);
        }
        Ok(Heaven { scenes, cams, surfs, mtls, p: 0.0, a: [0.0; 4], first: true, started: false, finished: false, globe_cue: false })
    }

    /// FUN_00406c20 (the first time also turns the cameras upwards).
    pub fn reset(&mut self, c: &mut Ctx) {
        let e = M34::euler(1.570_796_4, 1.570_796_4, 0.0);
        for &cam in &self.cams {
            c.w.nodes[cam].local.t = V3(0.0, -150.0, 0.0);
            if self.first {
                c.w.nodes[cam].local.pre_rotate(&e);
            }
        }
        self.first = false;
        self.p = 0.0;
        self.a = [0.0; 4];
        self.started = false;
        self.finished = false;
        self.globe_cue = false;
    }

    /// FUN_00406d80, `dt` in milliseconds.
    pub fn frame(&mut self, c: &mut Ctx, r: &mut Renderer, dt: i32) {
        if !self.started || self.finished {
            return;
        }
        let f1 = (dt as f64 * 0.06) as f32;
        let f3 = (f1 as f64 * 0.003) as f32;
        let spins = [f1 * 0.002f64 as f32, f3, f1 * 0.002f64 as f32, (f1 as f64 * 0.001) as f32];
        for (i, &s) in spins.iter().enumerate() {
            let rz = M34::euler(0.0, 0.0, s);
            c.w.nodes[self.cams[i]].local.pre_rotate(&rz);
        }
        self.p -= (dt as f64 * -0.02) as f32;
        for &cam in &self.cams {
            c.w.nodes[cam].local.t.1 = (self.p as f64 * 0.6 - 140.0) as f32;
        }
        let p = self.p;
        let up = |v: &mut f32, k: f64, cap: f32| {
            *v -= (f1 as f64 * k) as f32;
            if cap < *v {
                *v = cap;
            }
        };
        let down = |v: &mut f32, d: f32| {
            *v -= d;
            if *v < 0.0 {
                *v = 0.0;
            }
        };
        let a = &mut self.a;
        if p < 20.0 {
            up(&mut a[0], -0.003, 0.4);
        } else if p < 40.0 {
            up(&mut a[0], -0.003, 0.4);
            up(&mut a[1], -0.003, 0.4);
        } else if p < 60.0 {
            down(&mut a[0], f3);
            up(&mut a[1], -0.003, 0.4);
            up(&mut a[2], -0.008, 0.4);
        } else if p < 80.0 {
            down(&mut a[0], f3);
            down(&mut a[1], f3);
            down(&mut a[2], f3);
            up(&mut a[3], -0.008, 1.0);
        } else {
            down(&mut a[0], f3);
            down(&mut a[1], f3);
            down(&mut a[2], f3);
            down(&mut a[3], (f1 as f64 * 0.004) as f32);
            if a[3] < 0.35 {
                self.globe_cue = true;
            }
            if a[1] <= 0.0 && a[2] <= 0.0 && a[3] <= 0.0 {
                self.finished = true;
            }
        }
        // Surf04 gets +0x48 ... Surf01 +0x54.
        for i in 0..4 {
            let mi = c.w.mesh_of(self.surfs[i]);
            let alpha = self.a[3 - i];
            for f in &mut c.w.meshes[mi].faces {
                f.alpha = alpha;
            }
        }
        r.end();
        r.state(0, true);
        for i in 0..4 {
            let m = c.w.mtls[self.mtls[i]].clone();
            r.set_material(&m);
            if self.a[3 - i] != 0.0 {
                c.w.render(self.scenes[i], self.cams[i], r);
            }
            if i < 3 {
                r.end();
            }
        }
        r.state(0, false);
        r.end();
    }
}
