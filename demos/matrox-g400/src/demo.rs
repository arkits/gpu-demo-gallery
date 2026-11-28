//! The demo: menu, show and credits, as Matrox.exe runs them.
use crate::Error;
use crate::d3d::{self, Device, Gpu, Source, TextureId, Vertex};
use crate::data::Files;
use crate::render::{self, View};
use crate::scene::{self, Scene};

/// Kept from the demo's folder: everything the program opens.
pub const FILES: &[&str] = &[];
pub const KINDS: &[&str] = &[
    ".pdi", ".cfg", ".bin", ".dsc", ".ani", ".cam", ".lig", ".mtr", ".txt", ".shp", ".rsrc",
];
pub const REQUIRED: &[&str] = &["a.1-0.dsc", "matroxscens-cam_int1.1-0.cam", "back.iff"];
pub const SOUNDS: &[&str] = &["song.wav", "song.flac"];

/// The show ends here and fades out over the second before (DAT_004aae48).
pub const END: f64 = 123.0;

pub struct Demo {
    pub scene: Scene,
    tex: Vec<TextureId>,
    target: Option<((u32, u32), TextureId)>,
    pub time: f64,
    dt: f64,
    fade: f64,
    still: bool,
    cues: Vec<String>,
    stats: (usize, usize),
    /// si_Water: the 512x512 reflection and the water's bump map (waterbump.pic).
    reflection: Option<TextureId>,
    water_bump: Option<TextureId>,
}

impl Demo {
    pub fn new(gpu: &Gpu, dev: &mut Device, files: &Files) -> Result<Self, Error> {
        let scene = Scene::load(files)?;
        let mut tex = Vec::with_capacity(scene.textures.len());
        for t in &scene.textures {
            let id = match &t.bump {
                Some(b) => crate::tex::upload_bump(gpu, dev, t.image.width, t.image.height, b),
                None => crate::tex::upload(gpu, dev, &t.image, t.class),
            };
            tex.push(id);
        }
        let water_bump = match files.get("waterbump.pic") {
            Ok(d) if scene.config.bumpmapping => {
                let (i, _) = crate::image::pic(d)?;
                let b = crate::scene::bump_map_of(&i);
                Some(crate::tex::upload_bump(gpu, dev, i.width, i.height, &b))
            }
            _ => None,
        };
        Ok(Self {
            reflection: None,
            water_bump,
            scene,
            tex,
            target: None,
            time: 0.0,
            dt: 0.0,
            fade: 1.0,
            still: false,
            cues: vec!["song*".into()],
            stats: (0, 0),
        })
    }

    /// One frame of the show (0x444e30).
    pub fn step(&mut self, dt: f64) {
        if self.still {
            return;
        }
        self.dt = dt;
        self.time += dt;
        if self.fade > 0.0 {
            self.fade = (self.fade - dt).max(0.0);
        }
        if self.time > END - 1.0 && self.time <= END {
            self.fade = self.time - (END - 1.0);
        }
        if self.time > END {
            self.time = 0.0;
            self.fade = 1.0;
        }
        self.scene.update(self.time as f32);
    }

    pub fn freeze(&mut self, seconds: f64, _keys: &str) {
        self.time = seconds;
        self.fade = 0.0;
        self.scene.update(seconds as f32);
        self.still = true;
    }
    pub fn key(&mut self, _key: &str, _down: bool) -> bool {
        false
    }
    pub fn pointer(&mut self, _x: f64, _y: f64, _buttons: u8) {}
    pub fn wheel(&mut self, _amount: f64) {}
    pub fn cues(&mut self) -> Vec<String> {
        std::mem::take(&mut self.cues)
    }
    pub fn slider(&self, _i: usize) -> f32 {
        0.0
    }
    pub fn set_slider(&mut self, _i: usize, _v: f32) {}
    pub fn report(&self) -> String {
        format!("t {:.2} triangles {} models {}", self.time, self.stats.0, self.stats.1)
    }

    /// The scene, as si_Scene draws it (0x451640) for one pass.
    fn scene_pass(&mut self, dev: &mut Device, view: &mut View, reflected_only: bool) {
        let scene = &mut self.scene;
        let lights: Vec<usize> = (0..scene.lights.len()).filter(|&i| scene.lights[i].flags & 2 != 0).collect();
        dev.set_render_state(d3d::SHADEMODE, 2);
        dev.set_render_state(d3d::ZENABLE, 1);
        dev.set_render_state(d3d::ZWRITEENABLE, 1);
        dev.set_render_state(d3d::SPECULARENABLE, 0);
        dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
        dev.set_render_state(d3d::FOGENABLE, 0);
        // Texture filter mode 2: trilinear (0x44ded0).
        for s in 0..3 {
            dev.set_texture_stage_state(s, d3d::MAGFILTER, 2);
            dev.set_texture_stage_state(s, d3d::MINFILTER, 2);
            dev.set_texture_stage_state(s, d3d::MIPFILTER, 3);
        }
        dev.set_texture_stage_state(0, d3d::COLOROP, 5);
        dev.set_texture_stage_state(0, d3d::COLORARG1, 2);
        dev.set_texture_stage_state(0, d3d::COLORARG2, 0);
        dev.set_texture_stage_state(0, d3d::ALPHAOP, 4);
        dev.set_texture_stage_state(0, d3d::ALPHAARG1, 2);
        dev.set_texture_stage_state(0, d3d::ALPHAARG2, 0);
        dev.set_texture_stage_state(0, d3d::ADDRESS, 1);
        render::background(dev, view);
        dev.set_render_state(d3d::ZFUNC, 4);
        let tex = self.tex.clone();
        let gpu = render::Gpu { tex: &tex };
        let mut sorted: Vec<(f32, Option<usize>)> = Vec::new();
        let mut tris = 0;
        let mut drawn = 0;
        for &i in &scene.list.clone() {
            let m = &scene.models[i];
            if m.mesh.is_none() || m.flags & scene::WATER != 0 || (reflected_only && m.flags & scene::REFLECTED == 0) {
                continue;
            }
            view.set_model(&m.world);
            let Some(depth) = render::in_view(view, m.mesh.as_ref().unwrap()) else { continue };
            if let Some(c) = &m.anim.shape {
                let x = c.at(scene.time);
                let m = &mut scene.models[i];
                if let Some(mesh) = &mut m.mesh {
                    render::shape(mesh, &m.shapes, x);
                }
            }
            let m = &scene.models[i];
            if m.flags & scene::HIDDEN != 0 {
                continue;
            }
            if m.mesh.as_ref().unwrap().transparent {
                sorted.push((depth + m.bias, Some(i)));
            } else {
                let (t, d) = render::draw_model(dev, &gpu, scene, view, i, &lights);
                tris += t;
                drawn += d;
            }
        }
        if !reflected_only && self.scene.config.water_reflections {
            self.water(dev, view);
        }
        let scene = &mut self.scene;
        // The fire's place in the order, projected with whatever model matrix is current.
        let (p, _) = view.project([10.32, 0.33, -7.7]);
        sorted.push((p[2], None));
        // qsort, farthest first (0x451a60).
        sorted.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        for (_, e) in sorted {
            if let Some(i) = e {
                view.set_model(&scene.models[i].world);
                let (t, d) = render::draw_model(dev, &gpu, scene, view, i, &lights);
                tris += t;
                drawn += d;
            }
        }
        self.stats = (tris, drawn);
    }

    pub fn draw(&mut self, gpu: &Gpu, dev: &mut Device) {
        let (ww, wh) = dev.size();
        // The demo draws 4:3 (its projection assumes it): the largest such picture.
        let (w, h) = if ww * 3 > wh * 4 { (wh * 4 / 3, wh) } else { (ww, ww * 3 / 4) };
        let (w, h) = (w.max(4), h.max(3));
        if self.target.is_none_or(|t| t.0 != (w, h)) {
            self.target = Some(((w, h), dev.render_target(gpu, (w, h))));
        }
        let rt = self.target.unwrap().1;
        if self.scene.config.water_reflections {
            // The reflection first, camera flipped through the water (0x453480).
            let r = *self.reflection.get_or_insert_with(|| dev.render_target(gpu, (512, 512)));
            dev.set_render_target(Some(r));
            dev.clear(7, 0xff00_0000, 1.0, 0);
            let mut mirror = View::new(&self.scene.camera, 512.0, 512.0, true);
            self.scene_pass(dev, &mut mirror, true);
        }
        dev.set_render_target(Some(rt));
        dev.clear(7, 0xff00_0000, 1.0, 0);
        let mut view = View::new(&self.scene.camera, w as f32, h as f32, false);
        self.scene_pass(dev, &mut view, false);
        if self.fade > 0.0 {
            // The fade quad (0x44f500): black with alpha.
            let a = ((self.fade * 255.0) as u32).min(255);
            let c = a << 24;
            dev.set_texture(0, None);
            dev.set_render_state(d3d::ZFUNC, 8);
            dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
            dev.set_render_state(d3d::SRCBLEND, 5);
            dev.set_render_state(d3d::DESTBLEND, 6);
            let v = |x: f32, y: f32| Vertex::screen(x, y, 0.999, 0.001).color(c);
            let q = [v(0.0, 0.0), v(w as f32, 0.0), v(w as f32, h as f32), v(0.0, h as f32)];
            dev.draw(d3d::TRIANGLELIST, 0x1c4, Source::Data(&q), Some(&[0, 1, 2, 0, 2, 3]));
            dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
            dev.set_render_state(d3d::ZFUNC, 4);
        }
        // Into the window, centred.
        dev.set_render_target(None);
        dev.clear(7, 0xff00_0000, 1.0, 0);
        let (x0, y0) = (((ww - w) / 2) as f32, ((wh - h) / 2) as f32);
        dev.set_render_state(d3d::ZENABLE, 0);
        dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
        dev.set_texture(0, Some(rt));
        dev.set_texture_stage_state(0, d3d::COLOROP, d3d::SELECTARG1);
        dev.set_texture_stage_state(0, d3d::ALPHAOP, d3d::SELECTARG1);
        dev.set_texture_stage_state(0, d3d::MAGFILTER, 1);
        dev.set_texture_stage_state(0, d3d::MINFILTER, 1);
        dev.set_texture_stage_state(0, d3d::MIPFILTER, 1);
        dev.set_texture_stage_state(0, d3d::ADDRESS, 3);
        let v = |x: f32, y: f32, u: f32, vv: f32| Vertex::screen(x0 + x, y0 + y, 0.5, 1.0).uv(0, u, vv);
        let (fw, fh) = (w as f32, h as f32);
        let q = [v(0.0, 0.0, 0.0, 0.0), v(fw, 0.0, 1.0, 0.0), v(fw, fh, 1.0, 1.0), v(0.0, fh, 0.0, 1.0)];
        dev.draw(d3d::TRIANGLELIST, 0x144, Source::Data(&q), Some(&[0, 1, 2, 0, 2, 3]));
        dev.set_render_state(d3d::ZENABLE, 1);
    }

    /// The water (0x4537c0): its own vertices, the reflection looked up by screen position
    /// and moved by the scrolling bump map (0x453680).
    fn water(&mut self, dev: &mut Device, view: &mut View) {
        let (Some(wi), Some(refl)) = (self.scene.water, self.reflection) else { return };
        let m = &self.scene.models[wi];
        let Some(mesh) = &m.mesh else { return };
        if mesh.vertices.len() > 0x400 {
            return;
        }
        view.set_model(&m.world);
        let t = self.scene.time;
        let mut b = render::Batch { v: Vec::new(), flags: Vec::new() };
        for v in &mesh.vertices {
            let (p, f) = view.project(v.p);
            let mut tl = Vertex::screen(p[0], p[1], p[2], 0.5);
            tl.diffuse = (v.color & 0xffaf_afaf) | 0x00af_afaf;
            tl.specular = 0xff7f_ffff;
            let w = t * 0.8 + v.p[0] + v.p[2];
            tl.uv[0] = [
                v.p[0] * 0.8 - t * 0.2 + w.sin() * 0.1,
                v.p[2] * 0.8 - t * 0.2 + w.cos() * 0.1,
            ];
            tl.uv[1] = [p[0] / view.w, p[1] / view.h];
            b.v.push(tl);
            b.flags.push(f);
        }
        let Some((_, idx)) = mesh.groups.first() else { return };
        let list = render::visible(&b, idx, None);
        let bump = self.water_bump.filter(|_| self.scene.config.bump_water);
        dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
        dev.set_render_state(d3d::SRCBLEND, 5);
        dev.set_render_state(d3d::DESTBLEND, 6);
        if let Some(bt) = bump {
            dev.set_texture(0, Some(bt));
            dev.set_texture_stage_state(0, d3d::COLOROP, d3d::BUMPENVMAP);
            dev.set_texture_stage_state(0, d3d::COLORARG1, 2);
            dev.set_texture_stage_state(0, d3d::COLORARG2, 1);
            dev.set_texture_stage_state(0, d3d::BUMPENVMAT00, 0.35f32.to_bits());
            dev.set_texture_stage_state(0, d3d::BUMPENVMAT01, 0);
            dev.set_texture_stage_state(0, d3d::BUMPENVMAT10, 0);
            dev.set_texture_stage_state(0, d3d::BUMPENVMAT11, 0.35f32.to_bits());
            dev.set_texture_stage_state(0, d3d::BUMPENVLSCALE, 1.0f32.to_bits());
            dev.set_texture_stage_state(0, d3d::BUMPENVLOFFSET, 0);
            dev.set_texture(1, Some(refl));
            dev.set_texture_stage_state(1, d3d::TEXCOORDINDEX, 1);
            dev.set_texture_stage_state(1, d3d::COLORARG1, 2);
            dev.set_texture_stage_state(1, d3d::COLORARG2, 0);
            dev.set_texture_stage_state(1, d3d::COLOROP, d3d::MODULATE);
            dev.set_texture_stage_state(1, d3d::ALPHAARG2, 0);
            dev.set_texture_stage_state(1, d3d::ALPHAOP, d3d::SELECTARG2);
            dev.set_texture_stage_state(1, d3d::ADDRESS, 3);
        } else {
            dev.set_texture(0, Some(refl));
            dev.set_texture_stage_state(0, d3d::TEXCOORDINDEX, 1);
            dev.set_texture_stage_state(0, d3d::COLOROP, d3d::MODULATE);
            dev.set_texture_stage_state(0, d3d::COLORARG1, 2);
            dev.set_texture_stage_state(0, d3d::COLORARG2, 0);
        }
        if !list.is_empty() {
            dev.draw(d3d::TRIANGLELIST, 0x2c4, Source::Data(&b.v), Some(&list));
        }
        dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
        dev.set_texture(0, None);
        dev.set_texture_stage_state(0, d3d::COLOROP, d3d::MODULATE);
        dev.set_texture_stage_state(0, d3d::COLORARG1, 2);
        dev.set_texture_stage_state(0, d3d::COLORARG2, 0);
        dev.set_texture_stage_state(0, d3d::TEXCOORDINDEX, 0);
        dev.set_texture(1, None);
        dev.set_texture_stage_state(1, d3d::COLOROP, 1);
        dev.set_texture_stage_state(1, d3d::ALPHAOP, 1);
        dev.set_texture_stage_state(1, d3d::ADDRESS, 1);
    }
}
