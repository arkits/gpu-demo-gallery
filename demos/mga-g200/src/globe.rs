//! The earth (set up in the main function, frame FUN_00407c60, reset in the
//! main function's second-loop set-up): textured globe, cloud shell, a blue
//! sphere and two comets of sparks.

use crate::math::{M34, V3};
use crate::render::Renderer;
use crate::rng::Rand;
use crate::scene::{Face, Id, Kind, MeshData, Model, Mtl, Sprite, SpriteCloud, Vert, World};
use crate::{Ctx, Error};

/// FUN_00401250 / FUN_00401520: sparks thrown off a point on a sphere.
pub struct Comet {
    pub node: Id,
    cloud: usize,
    life: Vec<f32>,
    vel: Vec<V3>,
    phase: f32,
    step: f32,
}

impl Comet {
    fn new(w: &mut World, rnd: &mut Rand, flare: usize, glow: usize, n: usize) -> Comet {
        for _ in 0..4 {
            rnd_path(rnd);
        }
        let mut m = Mtl { tex1: Some(flare), ..Default::default() };
        m.set_mode(1);
        m.set_src(4);
        m.set_dst(1);
        let spark = w.mtl(m);
        let mut g = Mtl { tex1: Some(glow), shading: 1, ..Default::default() };
        g.set_mode(1);
        g.set_src(4);
        g.set_dst(1);
        let glow_m = w.mtl(g);
        let mut cloud = SpriteCloud::default();
        let mut life = vec![];
        for i in 0..n {
            cloud.sprites.push(Sprite { pos: V3(1e8, 0.0, 0.0), mtl: if i == 0 { glow_m } else { spark }, alpha: 0.0 });
            cloud.sizes.push(0.4);
            life.push(rnd.frand());
        }
        w.clouds.push(cloud);
        let c = w.clouds.len() - 1;
        let node = w.add("", Kind::Sprites(c));
        Comet { node, cloud: c, life, vel: vec![V3::ZERO; n], phase: 0.0, step: 0.016 }
    }

    /// FUN_004018b0.
    fn reset(&mut self, w: &mut World, rnd: &mut Rand) {
        let c = &mut w.clouds[self.cloud];
        for i in 0..c.sprites.len() {
            c.sprites[i].alpha = 0.0;
            c.sprites[i].pos = V3(1e8, 0.0, 0.0);
            c.sizes[i] = 0.4;
            self.life[i] = rnd.frand();
            self.vel[i] = V3::ZERO;
        }
    }

    /// FUN_00401520.
    fn update(&mut self, w: &mut World, rnd: &mut Rand, a: f32, b: f32, cc: f32) {
        let e = V3(((b + a) as f64).sin() as f32, ((b + a) as f64).cos() as f32, ((cc + a) as f64).sin() as f32);
        let e = e.scale(1.0 / e.len()).scale(33.0);
        let ry = M34::euler(0.0, 0.007, 0.0);
        let c = &mut w.clouds[self.cloud];
        for i in 0..c.sprites.len() {
            self.life[i] = (self.life[i] as f64 - self.step as f64 * -1.16) as f32;
            let limit = rnd.frand() as f64 * 0.5 - -0.5;
            if limit <= self.life[i] as f64 {
                self.life[i] = 0.0;
                let x = rnd.frand() as f64 - 0.5;
                let y = rnd.frand() as f64 - 0.5;
                let z = rnd.frand() as f64 - 0.5;
                let k = self.step * 2.337;
                self.vel[i] = V3(z as f32 * k, y as f32 * k, x as f32 * k);
                c.sizes[i] = 0.6;
                c.sprites[i].pos = e;
                c.sprites[i].alpha = 0.0;
            }
            c.sizes[i] = (c.sizes[i] as f64 * 1.018) as f32;
            c.sprites[i].pos = c.sprites[i].pos + self.vel[i];
            c.sprites[i].alpha = ((1.0 - self.life[i]) as f64 * 0.7) as f32;
            c.sprites[i].pos = ry.apply(c.sprites[i].pos);
        }
        c.sprites[0].alpha = 1.0;
        c.sprites[0].pos = e;
        c.sizes[0] = 3.5;
        self.phase += self.step;
        if 1.0 <= self.phase {
            self.phase -= 1.0;
            rnd_path(rnd);
        }
    }
}

/// FUN_00401490 (its points are never used; the draws keep `rand` in step).
fn rnd_path(rnd: &mut Rand) {
    rnd.frand();
    rnd.frand();
    rnd.frand();
}

pub struct Globe {
    scenes: [Id; 4],
    cam: Id,
    cams: [Id; 3],
    light: Id,
    lights: [Id; 3],
    globe: Model,
    earth: Id,
    clouds: Id,
    sphere: Id,
    sphere_tex: usize,
    sphere_img: crate::image::Image,
    comets: [Comet; 2],
    earth_m: M34,
    clouds_m: M34,
    cloud_mtls: Vec<usize>,
    /// +0xb8 time, +0xbc spin, +0xc0 started, +0xc4 additive phase.
    pub t: f32,
    spin: f32,
    pub started: bool,
    pub additive: bool,
}

impl Globe {
    pub fn new(c: &mut Ctx) -> Result<Globe, Error> {
        let mut scenes = [0; 4];
        for s in &mut scenes {
            *s = c.w.scene();
        }
        let globe = c.model("matrox.dat/globe.3ds", "matrox.dat/")?;
        let cloud = c.model("matrox.dat/cloud.3ds", "matrox.dat/")?;
        let cam = globe.cameras[0];
        c.w.attach(cam, scenes[0]);
        // The copies take the main camera's zoom once (FUN_004124f0).
        let zoom = c.w.cam(cam).zoom;
        let mut cams = [0; 3];
        for i in 0..3 {
            cams[i] = c.w.camera();
            c.w.attach(cams[i], scenes[i + 1]);
            c.w.cam(cams[i]).zoom = zoom;
        }
        let light = c.w.find_rec(&globe, "Light01").ok_or("Light01")?;
        {
            let l = c.w.lamp(light);
            l.inner = 1000.0;
            l.set_range(2000.0);
            l.set_mult(1.0);
            l.color = [1.0; 3];
        }
        c.w.attach(light, scenes[0]);
        let mut lights = [0; 3];
        let colors = [[1.0, 1.0, 1.0], [0.7, 0.7, 1.0], [0.2, 0.2, 1.0]];
        for i in 0..3 {
            let l = c.w.light();
            {
                let lp = c.w.lamp(l);
                lp.inner = 1000.0;
                lp.set_range(2000.0);
                lp.set_mult(1.0);
                lp.color = colors[i];
            }
            c.w.nodes[l].local = c.w.nodes[light].local;
            c.w.attach(l, scenes[i + 1]);
            lights[i] = l;
        }
        // Every globe and cloud material: added, Gouraud, filtered.
        for m in globe.mtls.iter().chain(&cloud.mtls) {
            let mm = &mut c.w.mtls[*m];
            mm.set_src(4);
            mm.set_dst(1);
            mm.shading = 2;
            if let Some(t) = mm.tex1 {
                c.tex.list[t].flags |= 1;
            }
        }
        let gm = c.w.find(&globe, "globe").ok_or("globe mesh")?;
        let earth = c.w.clone_mesh(gm);
        c.w.nodes[earth].name = "Earth".into();
        let mont = c.w.find(&globe, "Montreal").ok_or("Montreal")?;
        let ml = c.w.nodes[mont].local;
        let montreal = c.w.clone_mesh(mont);
        c.w.nodes[montreal].local = ml;
        c.w.attach(montreal, earth);
        c.w.nodes[montreal].flags &= !1;
        c.w.attach(earth, scenes[0]);
        let cm = c.w.find(&cloud, "globe").ok_or("cloud mesh")?;
        let clouds = c.w.clone_mesh(cm);
        c.w.nodes[clouds].name = "Clouds".into();
        c.w.attach(clouds, scenes[1]);
        let ci = c.w.mesh_of(clouds);
        for v in &mut c.w.meshes[ci].verts {
            v.p = v.p.scale(1.02);
        }
        c.w.meshes[ci].bounds();
        let r1 = M34::euler(0.0, -1.1, 0.0);
        c.w.nodes[clouds].local.pre_rotate(&r1);
        c.w.nodes[clouds].local.pre_rotate(&M34::euler(0.05, 0.0, 0.05));
        c.w.nodes[earth].local.pre_rotate(&r1);

        // The blue sphere: blues.jpg as 32 bits, alpha from the time.
        let mut blues = c.files.image("matrox.dat/blues.jpg")?;
        blues.convert(0x20);
        for p in &mut blues.px {
            p[3] = 0;
        }
        let sphere_tex = c.texture_bits("Blueroom", &blues, 0x20, 3);
        let mut sm = Mtl { tex1: Some(sphere_tex), ..Default::default() };
        sm.set_src(4);
        sm.set_dst(5);
        let smi = c.w.mtl(sm);
        let sphere = sphere(&mut c.w, smi, 32.0, 24, 24);
        c.w.attach(sphere, scenes[2]);
        c.w.nodes[sphere].local.pre_rotate(&M34::euler(0.03, 0.05, 0.02));

        let f3 = c.texture_file("matrox.dat/flare3.jpg", 0x10, 0)?;
        let g3 = c.texture_file("matrox.dat/glow3.jpg", 0x10, 0)?;
        let a = Comet::new(&mut c.w, &mut c.rand, f3, g3, 0x46);
        c.w.attach(a.node, scenes[3]);
        let f3b = c.texture_file("matrox.dat/flare3.jpg", 0x10, 0)?;
        let g3b = c.texture_file("matrox.dat/glow3.jpg", 0x10, 0)?;
        let b = Comet::new(&mut c.w, &mut c.rand, f3b, g3b, 0x46);
        c.w.attach(b.node, scenes[3]);

        let earth_m = c.w.nodes[earth].local;
        let clouds_m = c.w.nodes[clouds].local;
        let cloud_mtls = cloud.mtls.clone();
        let mut g = Globe {
            scenes,
            cam,
            cams,
            light,
            lights,
            globe,
            earth,
            clouds,
            sphere,
            sphere_tex,
            sphere_img: blues,
            comets: [a, b],
            earth_m,
            clouds_m,
            cloud_mtls,
            t: 0.0,
            spin: 0.0,
            started: false,
            additive: true,
        };
        g.setup(c);
        Ok(g)
    }

    fn setup(&mut self, c: &mut Ctx) {
        {
            let cm = c.w.cam(self.cam);
            cm.near = 0.0;
            cm.ratio = 0.0;
            cm.far = 1000.0;
            cm.viewport(0.0, 0.0, 1.0, 1.0);
        }
        for &k in &self.cams {
            let cm = c.w.cam(k);
            cm.near = 0.0;
            cm.ratio = 0.0;
            cm.far = 1000.0;
            cm.viewport(0.0, 0.0, 1.0, 1.0);
        }
        for &s in &self.scenes {
            let sp = c.w.scene_p(s);
            sp.ambient = [0.0, 0.0, 0.01];
            sp.fog_mode = 0;
        }
    }

    /// The second loop's set-up in the main function.
    pub fn reset(&mut self, c: &mut Ctx) {
        c.w.nodes[self.earth].local = self.earth_m;
        c.w.nodes[self.clouds].local = self.clouds_m;
        self.setup(c);
        c.w.lamp(self.light).color = [1.0; 3];
        let cols = [[1.0, 1.0, 1.0], [0.7, 0.7, 1.0], [1.0, 1.0, 1.0]];
        for i in 0..3 {
            c.w.lamp(self.lights[i]).color = cols[i];
        }
        for m in &self.globe.mtls {
            let mm = &mut c.w.mtls[*m];
            mm.set_src(4);
            mm.set_dst(1);
            mm.shading = 2;
        }
        for comet in &mut self.comets {
            c.w.nodes[comet.node].flags &= !1;
            comet.reset(&mut c.w, &mut c.rand);
        }
        self.spin = 0.0;
        self.t = 0.0;
        self.started = false;
        self.additive = true;
    }

    /// FUN_00407c60.
    pub fn frame(&mut self, c: &mut Ctx, r: &mut Renderer, dt: i32, paused: bool) {
        if !self.started {
            return;
        }
        let t = self.t;
        let mut k = 1.0f32;
        if 2400.0 < t {
            if self.additive {
                for m in &self.globe.mtls {
                    c.w.mtls[*m].set_src(1);
                    c.w.mtls[*m].set_dst(0);
                }
                self.additive = false;
            }
        } else {
            k = ((t as f64 * 0.000625) as f32).min(1.0);
            let mi = c.w.mesh_of(self.earth);
            for f in &mut c.w.meshes[mi].faces {
                f.alpha = k;
            }
            let ca = ((t as f64 * 0.000_454_545_454_545_454_55) as f32).min(1.0);
            let ci = c.w.mesh_of(self.clouds);
            for f in &mut c.w.meshes[ci].faces {
                f.alpha = ca;
            }
        }
        if t <= 7200.0 {
            let b = ((t as f64 * 0.000_139_860_139_860_139_86) as f32).min(1.0);
            let a = (b as f64 * 185.0) as i64 as u8;
            for p in &mut self.sphere_img.px {
                p[3] = a;
            }
            let img = self.sphere_img.clone();
            c.tex.set(self.sphere_tex, "Blueroom", &img, 3);
            r.upload(self.sphere_tex);
        }
        if 1000.0 < t {
            for (i, comet) in self.comets.iter_mut().enumerate() {
                c.w.nodes[comet.node].flags |= 1;
                if !paused {
                    let fi = i as f32;
                    let x = ((fi as f64 - t as f64 * -0.000_257_75) - -173.0) as f32;
                    let y = ((t as f64 * 0.000_407_22 - fi as f64 * -4.1491) - -173.0) as f32;
                    let z = ((t as f64 * 0.000_349_55 - fi as f64 * -3.2591) - -173.0) as f32;
                    comet.update(&mut c.w, &mut c.rand, x, y, z);
                }
            }
        }
        if k != 1.0 {
            k = (k as f64 * 0.95 - -0.05) as f32;
        }
        c.w.animate(&self.globe, t as i32);
        let cl = c.w.nodes[self.cam].local;
        for &k2 in &self.cams {
            c.w.nodes[k2].local = cl;
        }
        let ll = c.w.nodes[self.light].local;
        for &l in &self.lights {
            c.w.nodes[l].local = ll;
        }
        self.t += (dt as f64 * (k as f64 - -1.0) * 0.5) as f32;
        let ep = c.w.nodes[self.earth].world.t;
        crate::scene::look_at(&mut c.w.nodes[self.light], ep, V3(0.0, -1.0, 0.0));
        self.spin -= (k as f64 * -0.02) as f32;
        if 1.0 < self.spin {
            self.spin = 1.0;
        }
        let a = -((dt as f64 * 0.0003) as f32 * self.spin);
        c.w.nodes[self.earth].local.pre_rotate(&M34::euler(0.0, a, 0.0));
        let b = ((-(dt as f64 * 0.0003) as f32) * self.spin) as f64 * 0.8;
        c.w.nodes[self.clouds].local.pre_rotate(&M34::euler(0.0, b as f32, 0.0));
        r.state(0, false);
        c.w.render(self.scenes[0], self.cam, r);
        r.state(0, false);
        r.end();
        c.w.render(self.scenes[1], self.cams[0], r);
        r.end();
        r.state(0, false);
        c.w.render(self.scenes[2], self.cams[1], r);
        r.end();
        r.state(0, false);
        c.w.render(self.scenes[3], self.cams[2], r);
        r.end();
        let _ = &self.cloud_mtls;
        let _ = self.sphere;
    }
}

/// FUN_0044aa00 + FUN_00410da0 (spherical mapping) + FUN_00410460 (seams).
fn sphere(w: &mut World, mtl: usize, r: f32, n3: usize, n4: usize) -> Id {
    let mut md = MeshData::default();
    for j in 1..n4 {
        let phi = (j as f64 / n4 as f64) * std::f32::consts::PI as f64;
        let (sp, cp) = (phi.sin(), phi.cos());
        for i in 0..n3 {
            let th = (i as f64 / n3 as f64) * std::f32::consts::TAU as f64;
            let rr = (sp * r as f64) as f32;
            md.verts.push(Vert {
                p: V3((th.sin() * rr as f64) as f32, (cp * r as f64) as f32, (th.cos() * rr as f64) as f32),
                ..Default::default()
            });
        }
    }
    let top = md.verts.len();
    md.verts.push(Vert { p: V3(0.0, r, 0.0), ..Default::default() });
    md.verts.push(Vert { p: V3(0.0, -r, 0.0), ..Default::default() });
    let face = |v: Vec<usize>| Face { v, mtl: Some(mtl), uv: vec![[0.0; 2]; 3], uv2: vec![[0.0; 2]; 3], alpha: 1.0, emis: [0.0; 3] };
    for j in 0..n4 - 2 {
        let row = j * n3;
        for i in 1..=n3 {
            let a = row + n3 + i % n3;
            let b = row + i % n3;
            let c = row + i - 1;
            let d = row + n3 + i - 1;
            md.faces.push(face(vec![a, b, c]));
            md.faces.push(face(vec![c, d, a]));
        }
    }
    let last = (n4 - 2) * n3;
    for i in 1..=n3 {
        md.faces.push(face(vec![top, i - 1, i % n3]));
        md.faces.push(face(vec![last + i % n3, last + i - 1, top + 1]));
    }
    // Spherical coordinates per face corner, then each corner moved to
    // within half a turn of the first.
    for f in &mut md.faces {
        for (k, &vi) in f.v.iter().enumerate() {
            let p = md.verts[vi].p;
            let inv = 1.0 / (p.0 * p.0 + p.2 * p.2 + p.1 * p.1).sqrt();
            let (x, y, z) = (inv * p.0, inv * p.1, inv * p.2);
            let v = ((0.5 - (y as f64).asin() * -0.318_309_877_326_011_35) as f32) * -1.0;
            let h = (z * z + x * x).sqrt();
            let u = if h == 0.0 {
                0.0
            } else {
                let mut a = if z == 0.0 {
                    if x <= 0.0 { std::f32::consts::PI as f64 } else { 0.0 }
                } else {
                    ((x / h) as f64).acos()
                };
                if z < 0.0 {
                    a = 6.283_185_482_025_146_5 - a;
                }
                (a * 0.159_154_938_663_005_67) as f32
            };
            f.uv[k] = [u, v];
        }
        let s = 16_777_216.0f32;
        let u0 = (f.uv[0][0] * s) as i32;
        let v0 = (f.uv[0][1] * s) as i32;
        for k in 1..f.uv.len() {
            let uk = (f.uv[k][0] * -s) as i32;
            let vk = (f.uv[k][1] * -s) as i32;
            let du = ((-u0).wrapping_sub(uk)) << 8 >> 8;
            let dv = ((-v0).wrapping_sub(vk)) << 8 >> 8;
            f.uv[k] = [(du + u0) as f32 * 5.960_464_5e-8, (dv + v0) as f32 * 5.960_464_5e-8];
        }
    }
    md.normals();
    md.bounds();
    w.meshes.push(md);
    let mi = w.meshes.len() - 1;
    w.add("Torus", Kind::Mesh(mi))
}
