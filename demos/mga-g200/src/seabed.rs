//! The seabed intro (FUN_00408bf0, FUN_00409290, FUN_00409530).

use crate::fx::{Flare, Krakula, Rings};
use crate::math::V3;
use crate::render::Renderer;
use crate::scene::{Id, Model};
use crate::{Ctx, Error};

pub struct Seabed {
    land: Model,
    sky: Model,
    land_scene: Id,
    cam: Id,
    sky_cam: Id,
    lite: Id,
    flare: Flare,
    rings_a: Rings,
    rings_b: Rings,
    krakula: Krakula,
    kraka_tex: usize,
    /// 0x45e8d8 time, 0x464cec speed, 0x464cf0 fade-in clock.
    pub time: f32,
    speed: f32,
    fade_in: f32,
    far: f32,
    dts: [f32; 24],
    done: [bool; 4],
    first_init: bool,
}

impl Seabed {
    pub fn new(c: &mut Ctx) -> Result<Seabed, Error> {
        let land = c.model("matrox.dat/landnea.3ds", "matrox.dat/")?;
        let seabed = c.files.image("matrox.dat/seabed.jpg")?;
        // Sixteen middle tiles of 256 and twelve border tiles of 512 pixels.
        let mids = [
            (0, 0, "midl_01"), (1, 0, "midl_02"), (2, 0, "midl_03"), (3, 0, "midl_04"),
            (0, 1, "midl_05"), (1, 1, "midl_06"), (2, 1, "midl_07"), (3, 1, "midl_08"),
            (0, 2, "midl_09"), (1, 2, "midl_10"), (2, 2, "midl_11"), (3, 2, "midl_12"),
            (0, 3, "midl_13"), (1, 3, "midl_14"), (2, 3, "midl_15"), (3, 3, "midl_16"),
        ];
        let bords = [
            (0, 0, "bord_01"), (1, 0, "bord_02"), (2, 0, "bord_03"), (3, 0, "bord_04"),
            (0, 1, "bord_05"), (3, 1, "bord_06"), (0, 2, "bord_07"), (3, 2, "bord_08"),
            (0, 3, "bord_09"), (1, 3, "bord_10"), (2, 3, "bord_11"), (3, 3, "bord_12"),
        ];
        for (tiles, size, base) in [(&mids[..], 256, 512), (&bords[..], 512, 0)] {
            for &(x, y, name) in tiles {
                let (x0, y0) = (x * size + base, y * size + base);
                let mut im = seabed.crop(x0, y0, x0 + size, y0 + size).resample(256, 256);
                im.bits = 0x18;
                im.convert(0x10);
                let t = c.texture_from("Tile", &im, 3);
                let n = c.w.find(&land, name).ok_or("seabed tile")?;
                let mi = c.w.mesh_of(n);
                // FUN_00409150 with 128: the exe passes 128 for 256 tiles.
                let k = (128.0f32 - 1.0) / 128.0;
                for f in &mut c.w.meshes[mi].faces {
                    for t in &mut f.uv {
                        t[0] *= k;
                        t[1] *= k;
                    }
                }
                let m = c.w.meshes[mi].faces[0].mtl.ok_or("tile material")?;
                c.w.mtls[m].tex1 = Some(t);
            }
        }
        let water_tex = c.texture_file("matrox.dat/water.jpg", 0x10, 3)?;
        let water = c.w.find(&land, "water").ok_or("water")?;
        c.w.nodes[water].local.t.1 -= -10.0;
        let wm = c.w.meshes[c.w.mesh_of(water)].faces[0].mtl.ok_or("water mtl")?;
        c.w.mtls[wm].diffuse = [0.1, 0.1, 0.6];
        c.w.mtls[wm].tex1 = Some(water_tex);

        let sky = c.model("matrox.dat/skynet.3ds", "matrox.dat/")?;
        let skym = sky.meshes[0];
        c.w.nodes[skym].local.t.1 -= 0.3;
        let smi = c.w.mesh_of(skym);
        let mids: Vec<usize> = c.w.meshes[smi].faces.iter().filter_map(|f| f.mtl).collect();
        for m in mids {
            c.w.mtls[m].shading = 0;
        }
        let sky_cam = c.w.camera();
        c.w.attach(sky_cam, sky.scene);
        c.w.cam(sky_cam).zoom = 1e-4;

        let land_scene = land.scene;
        let cam = land.cameras[0];
        {
            let cm = c.w.cam(cam);
            cm.far = 900.0;
            cm.near = 0.01;
            cm.ratio = 0.01 / 900.0;
        }
        {
            let s = c.w.scene_p(land_scene);
            s.ambient = [0.2, 0.3, 0.4];
            s.fog_mode = 1;
            s.fog = [1.0; 3];
            s.fog_end = 0.99;
            s.fog_start = 0.65;
        }
        let flare_tex = c.texture_file("matrox.dat/flare.jpg", 0x10, 0)?;
        let glow_tex = c.texture_file("matrox.dat/glow.jpg", 0x10, 0)?;
        let flare = Flare::new(&mut c.w, &mut c.rand, flare_tex, glow_tex, 0x78);
        c.w.attach(flare.node, land_scene);
        let g1 = c.files.image("matrox.dat/grad1.jpg")?;
        let g2 = c.files.image("matrox.dat/grad2.jpg")?;
        let t1 = c.texture_from("EExplodeRing", &g1, 1);
        let rings_a = Rings::new(&mut c.w, &mut c.rand, &mut c.rnd2, t1, 0x14, 0.0, 0x0090_0000);
        let t2 = c.texture_from("EExplodeRing", &g2, 1);
        let rings_b = Rings::new(&mut c.w, &mut c.rand, &mut c.rnd2, t2, 5, 0.006, 0x0090_a000);
        let lite = c.w.find_rec(&land, "lite").ok_or("lite")?;
        c.w.lamp(lite).set_range(400.0);

        // The caustics replace the water's texture (FUN_0040b7b0).
        let mut kim = crate::image::Image::new(128, 128);
        kim.bits = 0x10;
        let kraka_tex = c.texture_from("Krakula", &kim, 1);
        {
            let m = &mut c.w.mtls[wm];
            m.tex1 = Some(kraka_tex);
            m.tex2 = None;
            m.diffuse = [0.0; 3];
            m.set_src(1);
            m.set_dst(1);
            m.shading = 0;
            m.set_mode(0);
        }
        Ok(Seabed {
            land,
            sky,
            land_scene,
            cam,
            sky_cam,
            lite,
            flare,
            rings_a,
            rings_b,
            krakula: Krakula::new(),
            kraka_tex,
            time: 1.0,
            speed: 0.0,
            fade_in: 0.0,
            far: 900.0,
            dts: [0.0; 24],
            done: [false; 4],
            first_init: true,
        })
    }

    /// FUN_00409290.
    pub fn init(&mut self, c: &mut Ctx) {
        self.time = 1.0;
        self.done = [false; 4];
        self.speed = 0.0;
        self.fade_in = 0.0;
        self.far = 900.0;
        self.dts = [0.0; 24];
        self.rings_a.reset(&mut c.w);
        self.rings_b.reset(&mut c.w);
        c.w.detach(self.rings_a.scene);
        c.w.detach(self.rings_b.scene);
        self.flare.restore(&mut c.w, &mut c.rand);
        c.w.attach(self.flare.node, self.land_scene);
        self.first_init = false;
        self.rings_a.reset(&mut c.w);
        self.rings_b.reset(&mut c.w);
    }

    /// FUN_00409520.
    pub fn clock(&self) -> i64 {
        self.time as i64
    }

    /// FUN_00409530, `dt` in milliseconds.
    pub fn frame(&mut self, c: &mut Ctx, r: &mut Renderer, dt: f32, paused: bool) {
        let t = self.time;
        if 10240.0 < t && !self.done[3] {
            self.rings_a.reset(&mut c.w);
            c.w.attach(self.rings_a.scene, self.lite);
            self.rings_a.active = true;
            self.done[3] = true;
        }
        if 10190.0 < t && !self.done[0] {
            self.flare.stop();
            self.flare.flash(200.0, 0.99);
            self.done[0] = true;
        }
        if 10020.0 < t && !self.done[2] {
            self.rings_b.reset(&mut c.w);
            c.w.attach(self.rings_b.scene, self.lite);
            self.rings_b.active = true;
            self.done[2] = true;
        }
        if 10010.0 < t && !self.done[1] {
            self.flare.flash(120.0, 0.9);
            self.done[1] = true;
        }
        if 10310.0 < t {
            self.flare.fade();
        }
        if 11210.0 < t {
            c.w.detach(self.flare.node);
        }
        if !paused {
            let s = self.speed;
            if s < 0.14 {
                self.speed = (s as f64 * 0.002) as f32 + s - -0.0001f64 as f32;
            } else if s < 0.84 {
                self.speed = (s as f64 * 0.015) as f32 + s - -0.0001f64 as f32;
            }
            if 0.84 < self.speed {
                self.speed = 0.84;
            }
        }
        let step = if !paused {
            // The new value goes last, then everything moves down one: the
            // newest interval counts twice.
            self.dts[23] = dt;
            self.dts.copy_within(1..24, 0);
            self.dts.iter().sum::<f32>() * 0.041_666_668
        } else {
            0.0
        };
        self.time += step * self.speed;
        self.fade_in += step * 0.3;
        c.w.animate(&self.land, self.time.round_ties_even() as i32);
        let mut fade = 1.0f32;
        {
            let cm = c.w.cam(self.cam);
            cm.far = self.far;
            cm.ratio = cm.near / cm.far;
        }
        if 11000.0 < self.time {
            self.far = (900.0 - (self.time - 11000.0) as f64 * 0.37) as f32;
            fade = ((12200.0 - self.time) * 0.000_625).max(0.0);
        }
        let late = 11000.0 <= self.time;
        if late {
            r.state(1, true);
        }
        r.state(1, !late);
        {
            let s = c.w.scene_p(self.land_scene);
            s.fog = [fade; 3];
        }
        r.clear([fade; 3]);
        if !paused {
            if let Some(td) = c.tex.list.get_mut(self.kraka_tex)
                && let Some(img) = td.image.as_mut()
            {
                self.krakula.step(img);
                let img = img.clone();
                c.tex.set(self.kraka_tex, "Krakula", &img, 1);
                r.upload(self.kraka_tex);
            }
        }
        let lp = c.w.nodes[self.lite].world.t;
        self.flare.emitter = lp;
        if !paused {
            self.flare.update(&mut c.w, &mut c.rand);
        }
        let sixty = if paused { 0.0 } else { 60.0 };
        self.rings_a.update(&mut c.w, sixty);
        self.rings_b.update(&mut c.w, sixty);
        let zoom = c.w.cam(self.cam).zoom;
        c.w.cam(self.sky_cam).zoom = zoom;
        r.state(0, true);
        let cl = c.w.nodes[self.cam].local;
        let sc = &mut c.w.nodes[self.sky_cam];
        sc.local = cl;
        sc.local.t = V3(cl.t.0 * 1e-4, cl.t.1 * 1e-4 - -0.5, cl.t.2 * 1e-4);
        c.w.render(self.sky.scene, self.sky_cam, r);
        r.end();
        r.state(0, false);
        c.w.render(self.land_scene, self.cam, r);
        if self.fade_in < 1000.0 {
            let f = 1.0 - self.fade_in * 0.001;
            crate::parts::fade(r, 1.0 - f * f, 0.0, f32::INFINITY);
        }
        r.state(1, false);
    }
}
