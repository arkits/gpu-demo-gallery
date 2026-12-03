//! The demo mode (Dawning.exe's AnimationLoop): the four chapters of atiscript.txt in
//! turn, each run by its script's events against the camera's frame (FUN_00407020),
//! with the transitions of transitions.txt, the flashes, and the Rage logo.
use crate::Error;
use crate::d3d::{self, Device, Gpu, Source, TextureId, Vertex};
use crate::data::Files;
use crate::particles;
use crate::prism::{self, Light, State, View};
use crate::scene::{Chapter, Event, Scene};

pub const FILES: &[&str] = &[];
pub const KINDS: &[&str] = &[".ras"];
pub const REQUIRED: &[&str] = &["atiscript.txt"];
/// The music stays in the pack as the archive has it; nothing goes beside it.
pub const SOUNDS: &[&str] = &[];
pub const BUTTONS: &[(&str, &str)] = &[];
pub const SLIDERS: &[(&str, f32, f32)] = &[];

/// The virtual screen the demo is laid out on.
const SCREEN: (f32, f32) = (640.0, 480.0);

struct Run {
    chapter: usize,
    states: Vec<State>,
    /// Index of the frame source ("Camera") among the objects.
    camera: usize,
    /// Events already done.
    done: Vec<bool>,
    /// Seconds since the chapter began.
    time: f32,
    /// Seconds since the chapter reached its last frame.
    ending: Option<f32>,
    /// Tag 1: the Rage logo in the corner.
    logo: bool,
    /// The chapter's particle systems, in the order of its particle events.
    particles: Vec<Emission>,
}

/// A particle system as the script runs it (`0x40a1d0`, `0x40ac30`).
struct Emission {
    event: usize,
    system: particles::System,
    /// Still within its Delay: it does not move.
    waiting: f32,
    /// Seconds since it last started; past ResetTimeOut it starts again.
    since: f32,
    /// Starts left before it goes for good (0: there is no end).
    repeats: i32,
    gone: bool,
}

pub struct Demo {
    scene: Scene,
    tex: Vec<TextureId>,
    white: TextureId,
    logo_tex: Option<TextureId>,
    /// gfx/glow000-003 with their .pcx alpha: the FlareReflection glows (0x420ac0).
    glow_tex: Vec<TextureId>,
    /// The pictures of each particle file.
    particle_tex: Vec<Vec<TextureId>>,
    run: Run,
    logo_on: bool,
    pub time: f64,
    still: bool,
    finished: bool,
    cues: Vec<String>,
    stats: (usize, usize),
}

impl Demo {
    pub fn new(gpu: &Gpu, dev: &mut Device, files: &Files) -> Result<Self, Error> {
        let scene = Scene::load(files)?;
        let tex = scene
            .textures
            .images
            .iter()
            .zip(&scene.textures.mips)
            .map(|(img, &mips)| dev.texture(gpu, img, mips > 1))
            .collect();
        let white = dev.texture(gpu, &crate::image::Image::solid([255; 4]), false);
        let logo_tex = files
            .get("gfx/onscreenlogo.tga")
            .ok()
            .and_then(|d| crate::image::read("onscreenlogo.tga", d).ok())
            .map(|img| {
                match files
                    .get("gfx/alpha_onscreenlogo.tga")
                    .ok()
                    .and_then(|d| crate::image::read("alpha.tga", d).ok())
                {
                    Some(a) => img.with_alpha(&a),
                    None => img,
                }
            })
            .map(|img| dev.texture(gpu, &img, false));
        let mut glow_tex = Vec::new();
        for i in 0..4 {
            let img = crate::image::read("glow.tga", files.get(&format!("gfx/glow{i:03}.tga"))?)?;
            let a = crate::image::read("glow.pcx", files.get(&format!("gfx/glow{i:03}.pcx"))?)?;
            glow_tex.push(dev.texture(gpu, &img.with_alpha(&a), false));
        }
        let particle_tex = scene
            .particles
            .iter()
            .map(|(_, def)| {
                def.images
                    .iter()
                    .map(|img| dev.texture(gpu, img, false))
                    .collect()
            })
            .collect();
        let run = Run::start(&scene, 0);
        Ok(Self {
            glow_tex,
            particle_tex,
            scene,
            tex,
            white,
            logo_tex,
            run,
            logo_on: true,
            time: 0.0,
            still: false,
            finished: false,
            cues: vec!["cleofin1-6s".into()],
            stats: (0, 0),
        })
    }

    pub fn step(&mut self, dt: f64) {
        if self.still || self.finished {
            return;
        }
        self.time += dt;
        let dt = dt as f32;
        self.run.step(&self.scene, dt);
        let ch = &self.scene.chapters[self.run.chapter];
        let out = ch.transition_out.map_or(0.0, |t| t.duration);
        if self.run.ending.is_some_and(|e| e >= out) {
            if self.run.chapter + 1 < self.scene.chapters.len() {
                let logo = self.run.logo;
                self.run = Run::start(&self.scene, self.run.chapter + 1);
                self.run.logo = logo;
            } else {
                self.finished = true;
                self.cues.push("-cleofin1-6s".into());
            }
        }
    }

    /// Goes to `seconds` from the start by running the timeline there.
    pub fn freeze(&mut self, seconds: f64, _keys: &str) {
        self.run = Run::start(&self.scene, 0);
        self.time = 0.0;
        self.finished = false;
        let step = 1.0 / 60.0;
        while self.time + step <= seconds && !self.finished {
            self.step(step);
        }
        self.still = true;
    }

    pub fn key(&mut self, key: &str, down: bool) -> bool {
        if !down {
            return false;
        }
        match key {
            // Toggles the Rage logo, as the demo's L key does.
            "l" | "L" => {
                self.logo_on = !self.logo_on;
                true
            }
            "r" | "R" => {
                self.run = Run::start(&self.scene, 0);
                self.time = 0.0;
                self.finished = false;
                self.cues.push("cleofin1-6s".into());
                true
            }
            _ => false,
        }
    }

    pub fn pointer(&mut self, _x: f64, _y: f64, _buttons: u8) {}
    pub fn wheel(&mut self, _amount: f64) {}
    pub fn quit(&self) -> bool {
        false
    }
    pub fn cues(&mut self) -> Vec<String> {
        std::mem::take(&mut self.cues)
    }
    pub fn slider(&self, _i: usize) -> f32 {
        0.0
    }
    pub fn set_slider(&mut self, _i: usize, _v: f32) {}
    pub fn report(&self) -> String {
        let ch = &self.scene.chapters[self.run.chapter];
        let particles: usize = self.run.particles.iter().map(|e| e.system.count()).sum();
        format!(
            "{} frame {:.1} t {:.2}s, {} draws, {} triangles, {particles} particles",
            ch.name, self.run.states[self.run.camera].frame, self.time, self.stats.0, self.stats.1
        )
    }

    pub fn draw(&mut self, gpu: &Gpu, dev: &mut Device) {
        let _ = gpu;
        let (ww, wh) = dev.size();
        let (vw, vh) = fit(ww, wh);
        let (x0, y0) = ((ww - vw) as f32 / 2.0, (wh - vh) as f32 / 2.0);
        let ch = &self.scene.chapters[self.run.chapter];
        let c = ch.clear;
        dev.clear(7, pack([c[0], c[1], c[2], 1.0]), 1.0, 0);
        dev.set_viewport([x0, y0, vw as f32, vh as f32, 0.0, 1.0]);
        let view = self.run.view(&self.scene);
        let lights = self.run.lights(&self.scene);
        let (v, p) = view.matrices();
        dev.set_world(glam::Mat4::IDENTITY);
        dev.set_view(v);
        dev.set_projection(p);
        dev.set_render_state(d3d::LIGHTING, 0);
        dev.set_render_state(d3d::ZENABLE, 1);
        dev.set_render_state(d3d::SPECULARENABLE, 0);
        // The animated pictures stand in for their first frame.
        let mut tex = self.tex.clone();
        for at in &ch.anim_textures {
            if !at.frames.is_empty() {
                let k = (self.run.time * at.fps) as usize % at.frames.len();
                tex[at.target] = self.tex[at.frames[k]];
            }
        }
        let frame = prism::Frame {
            chapter: ch,
            states: &self.run.states,
            lights: &lights,
            view: &view,
            tex: &tex,
            white: self.white,
            time: self.run.time,
        };
        prism::draw(&frame, dev);
        self.flares(dev, &view, &lights);
        self.particles(dev, &view);
        self.overlays(dev, (x0, y0, vw as f32, vh as f32));
    }

    /// The particles (0x429df0): each a square facing the camera, turned in the picture's
    /// plane, in the order they appeared.
    fn particles(&self, dev: &mut Device, view: &View) {
        let ch = &self.scene.chapters[self.run.chapter];
        for e in self.run.particles.iter().filter(|e| !e.gone) {
            let Event::Particle { system, .. } = &ch.events[e.event] else {
                continue;
            };
            let def = &self.scene.particles[*system].1;
            for s in e.system.sprites(def) {
                if view.to_view(s.position)[2] < view.front {
                    continue;
                }
                let h = s.size * 0.5;
                let (sin, cos) = s.angle.sin_cos();
                let (r, u) = (view.rows[0], view.rows[1]);
                let corner = |x: f32, y: f32, uv: [f32; 2]| {
                    let (x, y) = ((x * cos - y * sin) * h, (x * sin + y * cos) * h);
                    let p = [0, 1, 2].map(|c| s.position[c] + r[c] * x + u[c] * y);
                    let mut v = Vertex::at(glam::Vec3::new(p[0], p[1], p[2]));
                    v.uv[0] = uv;
                    v
                };
                let verts = [
                    corner(-1.0, 1.0, [0.0, 0.0]),
                    corner(1.0, 1.0, [1.0, 0.0]),
                    corner(-1.0, -1.0, [0.0, 1.0]),
                    corner(1.0, -1.0, [1.0, 1.0]),
                ];
                // The three materials of 0x42c140: by the picture's alpha, added, multiplied.
                let (src, dst) = match def.kinds[s.image] {
                    particles::Kind::Alpha => (5, 6),
                    particles::Kind::Added => (2, 2),
                    particles::Kind::Multiplied => (1, 3),
                };
                dev.set_texture(0, Some(self.particle_tex[*system][s.image]));
                dev.set_texture(1, None);
                dev.set_texture_stage_state(0, d3d::COLOROP, d3d::SELECTARG1);
                dev.set_texture_stage_state(0, d3d::COLORARG1, d3d::TA_TEXTURE);
                dev.set_texture_stage_state(0, d3d::ALPHAOP, d3d::SELECTARG1);
                dev.set_texture_stage_state(0, d3d::ALPHAARG1, d3d::TA_TEXTURE);
                dev.set_texture_stage_state(0, d3d::MAGFILTER, 2);
                dev.set_texture_stage_state(0, d3d::MINFILTER, 2);
                dev.set_texture_stage_state(0, d3d::MIPFILTER, 0);
                dev.set_texture_stage_state(1, d3d::COLOROP, d3d::DISABLE);
                dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
                dev.set_render_state(d3d::SRCBLEND, src);
                dev.set_render_state(d3d::DESTBLEND, dst);
                dev.set_render_state(d3d::ZENABLE, 1);
                dev.set_render_state(d3d::ZWRITEENABLE, 0);
                dev.set_render_state(d3d::FOGENABLE, 0);
                dev.set_render_state(d3d::CULLMODE, 1);
                let fvf = d3d::FVF_XYZ | d3d::FVF_DIFFUSE | 0x100;
                dev.draw(d3d::TRIANGLESTRIP, fvf, Source::Data(&verts), None);
            }
        }
    }

    /// FlareReflection lights (0x4212f0): a glow billboard at the light, as wide as the
    /// light's FlareReflectionScale, its picture cycling through four at 25 a second.
    fn flares(&self, dev: &mut Device, view: &View, lights: &[Light]) {
        let frame = (self.run.time * 25.0) as usize % 4;
        for l in lights.iter().filter(|l| l.on && l.flare) {
            if view.to_view(l.pos)[2] < 0.0 {
                continue;
            }
            let h = l.flare_scale * 0.5;
            let (r, u) = (view.rows[0], view.rows[1]);
            let corner = |sx: f32, sy: f32, uv: [f32; 2]| {
                let p = [0, 1, 2].map(|c| l.pos[c] + r[c] * sx * h + u[c] * sy * h);
                let mut v = Vertex::at(glam::Vec3::new(p[0], p[1], p[2]));
                v.uv[0] = uv;
                v
            };
            let verts = [
                corner(-1.0, 1.0, [0.0, 0.0]),
                corner(1.0, 1.0, [1.0, 0.0]),
                corner(-1.0, -1.0, [0.0, 1.0]),
                corner(1.0, -1.0, [1.0, 1.0]),
            ];
            dev.set_texture(0, Some(self.glow_tex[frame]));
            dev.set_texture(1, None);
            dev.set_texture_stage_state(0, d3d::COLOROP, d3d::SELECTARG1);
            dev.set_texture_stage_state(0, d3d::COLORARG1, d3d::TA_TEXTURE);
            dev.set_texture_stage_state(0, d3d::ALPHAOP, d3d::SELECTARG1);
            dev.set_texture_stage_state(0, d3d::ALPHAARG1, d3d::TA_TEXTURE);
            dev.set_texture_stage_state(0, d3d::MAGFILTER, 2);
            dev.set_texture_stage_state(0, d3d::MINFILTER, 2);
            dev.set_texture_stage_state(0, d3d::MIPFILTER, 0);
            dev.set_texture_stage_state(1, d3d::COLOROP, d3d::DISABLE);
            dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
            dev.set_render_state(d3d::SRCBLEND, 5);
            dev.set_render_state(d3d::DESTBLEND, 6);
            dev.set_render_state(d3d::ZENABLE, 1);
            dev.set_render_state(d3d::ZWRITEENABLE, 0);
            dev.set_render_state(d3d::FOGENABLE, 0);
            dev.set_render_state(d3d::CULLMODE, 1);
            let fvf = d3d::FVF_XYZ | d3d::FVF_DIFFUSE | 0x100;
            dev.draw(d3d::TRIANGLESTRIP, fvf, Source::Data(&verts), None);
        }
    }

    /// The flash, the transition and the logo over the picture.
    fn overlays(&self, dev: &mut Device, (x0, y0, w, h): (f32, f32, f32, f32)) {
        let ch = &self.scene.chapters[self.run.chapter];
        let frame = self.run.states[self.run.camera].frame;
        let quad = |dev: &mut Device,
                    rect: [f32; 4],
                    color: [f32; 4],
                    tex: Option<TextureId>,
                    add: bool| {
            let (l, t, r, b) = (rect[0], rect[1], rect[2], rect[3]);
            let c = pack(color);
            let v = |x: f32, y: f32, u: f32, vv: f32| {
                let mut p = Vertex::screen(x0 + x * w / SCREEN.0, y0 + y * h / SCREEN.1, 0.0, 1.0);
                p.diffuse = c;
                p.uv[0] = [u, vv];
                p
            };
            let verts = [
                v(l, t, 0.0, 0.0),
                v(r, t, 1.0, 0.0),
                v(l, b, 0.0, 1.0),
                v(r, b, 1.0, 1.0),
            ];
            dev.set_texture(0, tex);
            dev.set_texture(1, None);
            dev.set_texture_stage_state(
                0,
                d3d::COLOROP,
                if tex.is_some() {
                    d3d::MODULATE
                } else {
                    d3d::SELECTARG2
                },
            );
            dev.set_texture_stage_state(0, d3d::COLORARG1, d3d::TA_TEXTURE);
            dev.set_texture_stage_state(0, d3d::COLORARG2, d3d::TA_DIFFUSE);
            dev.set_texture_stage_state(
                0,
                d3d::ALPHAOP,
                if tex.is_some() {
                    d3d::MODULATE
                } else {
                    d3d::SELECTARG2
                },
            );
            dev.set_texture_stage_state(0, d3d::ALPHAARG1, d3d::TA_TEXTURE);
            dev.set_texture_stage_state(0, d3d::ALPHAARG2, d3d::TA_DIFFUSE);
            dev.set_texture_stage_state(0, d3d::MAGFILTER, 2);
            dev.set_texture_stage_state(0, d3d::MINFILTER, 2);
            dev.set_texture_stage_state(0, d3d::MIPFILTER, 0);
            dev.set_texture_stage_state(1, d3d::COLOROP, d3d::DISABLE);
            dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
            dev.set_render_state(d3d::SRCBLEND, if add { 2 } else { 5 });
            dev.set_render_state(d3d::DESTBLEND, if add { 2 } else { 6 });
            dev.set_render_state(d3d::ZENABLE, 0);
            dev.set_render_state(d3d::ZWRITEENABLE, 0);
            dev.set_render_state(d3d::FOGENABLE, 0);
            dev.set_render_state(d3d::CULLMODE, 1);
            let fvf = d3d::FVF_XYZRHW | d3d::FVF_DIFFUSE | 0x100;
            dev.draw(d3d::TRIANGLESTRIP, fvf, Source::Data(&verts), None);
        };
        for e in &ch.events {
            if let Event::Flash {
                start,
                middle,
                end,
                color,
            } = *e
                && frame >= start
                && frame < end
            {
                let k = if frame < middle {
                    (frame - start) / (middle - start).max(1e-3)
                } else {
                    1.0 - (frame - middle) / (end - middle).max(1e-3)
                };
                let c = color.map(|v| v * k);
                quad(
                    dev,
                    [0.0, 0.0, SCREEN.0, SCREEN.1],
                    [c[0], c[1], c[2], 1.0],
                    None,
                    true,
                );
            }
        }
        if self.run.logo
            && self.logo_on
            && let Some(t) = self.logo_tex
        {
            // onscreenlogo.tga at its own size, flush in the lower right corner of the
            // 640x480 logo view (0x411600).
            let (lw, lh) = (128.0, 128.0);
            quad(
                dev,
                [SCREEN.0 - lw, SCREEN.1 - lh, SCREEN.0, SCREEN.1],
                [1.0; 4],
                Some(t),
                false,
            );
        }
        // transitions.txt: 1 black to normal, 2 white to normal, 3 and 4 with the music,
        // 5 normal to black, 6 to white, 7 and 8 with the music.
        let mut fade = None;
        if let Some(t) = ch.transition_in
            && self.run.time < t.duration
        {
            let k = 1.0 - self.run.time / t.duration.max(1e-3);
            let white = t.effect == 2 || t.effect == 4;
            fade = Some((if white { 1.0 } else { 0.0 }, k));
        }
        if let (Some(t), Some(e)) = (ch.transition_out, self.run.ending) {
            let k = (e / t.duration.max(1e-3)).min(1.0);
            let white = t.effect == 6 || t.effect == 8;
            fade = Some((if white { 1.0 } else { 0.0 }, k));
        }
        if let Some((c, k)) = fade {
            quad(
                dev,
                [0.0, 0.0, SCREEN.0, SCREEN.1],
                [c, c, c, k],
                None,
                false,
            );
        }
    }
}

impl Run {
    fn start(scene: &Scene, chapter: usize) -> Self {
        let ch = &scene.chapters[chapter];
        let states: Vec<State> = ch.objects.iter().map(State::new).collect();
        let camera = ch
            .objects
            .iter()
            .position(|o| o.name == ch.start_camera)
            .or_else(|| {
                ch.objects
                    .iter()
                    .position(|o| o.anims.iter().flatten().any(|a| !a.vft.camera.is_empty()))
            })
            .unwrap_or(0);
        let mut r = Self {
            chapter,
            states,
            camera,
            done: vec![false; ch.events.len()],
            time: 0.0,
            ending: None,
            logo: true,
            particles: Vec::new(),
        };
        // `0x40a9e0`: every system from its start, a Delay still to wait out.
        for (event, e) in ch.events.iter().enumerate() {
            if let Event::Particle {
                system,
                delay,
                repeat,
                ..
            } = e
            {
                let mut s = particles::System::new(1 + event as u32);
                s.restart(&scene.particles[*system].1);
                r.particles.push(Emission {
                    event,
                    system: s,
                    waiting: delay.max(0.0),
                    since: 0.0,
                    repeats: *repeat,
                    gone: false,
                });
            }
        }
        r.states[camera].anim = ch.start_camera_index;
        r.states[camera].frame = ch.start_frame;
        r.events(ch);
        r
    }

    fn object(ch: &Chapter, name: &str) -> Option<usize> {
        ch.objects.iter().position(|o| o.name == name)
    }

    fn step(&mut self, scene: &Scene, dt: f32) {
        let ch = &scene.chapters[self.chapter];
        self.time += dt;
        for (o, st) in ch.objects.iter().zip(&mut self.states) {
            let fps = st.anim(o).map_or(0.0, |a| a.fps);
            st.frame += fps * dt;
        }
        for e in &ch.events {
            if let Event::UvAnim {
                target,
                mesh,
                speed,
            } = e
                && let Some(i) = Self::object(ch, target)
            {
                for (pi, p) in ch.objects[i].parts.iter().enumerate() {
                    if mesh == "*" || p.name.eq_ignore_ascii_case(mesh) {
                        let o = &mut self.states[i].uv_offset[pi];
                        o[0] = (o[0] + speed[0] * dt) % 1.0;
                        o[1] = (o[1] + speed[1] * dt) % 1.0;
                    }
                }
            }
        }
        self.events(ch);
        self.emit(scene, dt);
        let frame = self.states[self.camera].frame;
        if frame >= ch.end_frame {
            self.states[self.camera].frame = ch.end_frame;
            *self.ending.get_or_insert(0.0) += dt;
        }
    }

    /// `0x40ac30`: the particle systems' own clocks, then their particles.
    fn emit(&mut self, scene: &Scene, dt: f32) {
        let ch = &scene.chapters[self.chapter];
        for k in 0..self.particles.len() {
            if self.particles[k].gone {
                continue;
            }
            let Event::Particle {
                system,
                target,
                position,
                reset,
                ..
            } = &ch.events[self.particles[k].event]
            else {
                continue;
            };
            let def = &scene.particles[*system].1;
            // A target's first mesh carries the system (`0x40a7a0`); else it stays put.
            let (rows, place) = target
                .as_deref()
                .and_then(|name| Self::object(ch, name))
                .and_then(|i| {
                    let (o, st) = (&ch.objects[i], &self.states[i]);
                    let a = st.anim(o)?;
                    let node = a.nodes.iter().flatten().copied().find(|&n| n < 0x1000)?;
                    let (r, t) = prism::node_transform(a, node, st.frame);
                    Some((
                        if o.orthonormal {
                            prism::orthonormal(r)
                        } else {
                            r
                        },
                        t,
                    ))
                })
                .unwrap_or((
                    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    *position,
                ));
            let e = &mut self.particles[k];
            let mut still = false;
            if e.waiting > 0.0 {
                e.waiting -= dt;
                still = e.waiting > 0.0;
            }
            if *reset < e.since {
                e.since = 0.0;
                e.system.restart(def);
                if e.repeats != 0 {
                    e.repeats -= 1;
                    if e.repeats == 0 {
                        e.gone = true;
                        continue;
                    }
                }
            }
            e.system.rows = rows;
            e.system.place = place;
            e.since += dt;
            if !still {
                e.system.step(def, dt);
            }
        }
    }

    /// The script's events against the camera's frame, in their order.
    fn events(&mut self, ch: &Chapter) {
        let frame = self.states[self.camera].frame;
        for (ei, e) in ch.events.iter().enumerate() {
            match e {
                Event::Hide {
                    frame: at,
                    target,
                    mesh,
                    visible,
                    tag,
                } => {
                    if self.done[ei] || frame < *at {
                        continue;
                    }
                    self.done[ei] = true;
                    if *tag == 1 {
                        self.logo = *visible;
                        continue;
                    }
                    let Some(i) = target.as_deref().and_then(|t| Self::object(ch, t)) else {
                        continue;
                    };
                    match mesh {
                        None => self.states[i].visible = *visible,
                        Some(m) => {
                            for (pi, p) in ch.objects[i].parts.iter().enumerate() {
                                if m == "*" || p.name.eq_ignore_ascii_case(m) {
                                    self.states[i].part_visible[pi] = *visible;
                                }
                            }
                        }
                    }
                }
                Event::Fade {
                    target,
                    start,
                    end,
                    from,
                    to,
                } => {
                    let Some(i) = Self::object(ch, target) else {
                        continue;
                    };
                    if self.done[ei] || frame < (*start as u32) as f32 {
                        continue;
                    }
                    let k = ((frame - *start as u32 as f32)
                        / (*end as u32 as f32 - *start as u32 as f32))
                        .clamp(0.0, 1.0);
                    let a = ((to - from) * k + from).clamp(0.0, 1.0);
                    let st = &mut self.states[i];
                    st.visible = true;
                    st.alpha = a;
                    if frame >= (*end as u32) as f32 {
                        self.done[ei] = true;
                        if a == 0.0 {
                            st.visible = false;
                        }
                    }
                }
                Event::Sync {
                    frame: at,
                    target,
                    index,
                    anim_frame,
                    ..
                } => {
                    if self.done[ei] || frame < *at {
                        continue;
                    }
                    self.done[ei] = true;
                    if let Some(i) = Self::object(ch, target) {
                        self.states[i].anim = *index;
                        self.states[i].frame = *anim_frame + (frame - at).max(0.0) * 0.0;
                    }
                }
                _ => {}
            }
        }
    }

    fn view(&self, scene: &Scene) -> View {
        let ch = &scene.chapters[self.chapter];
        let o = &ch.objects[self.camera];
        let st = &self.states[self.camera];
        let (rows, eye) = match st.anim(o) {
            Some(a) if !a.vft.camera.is_empty() => prism::camera(a, st.frame),
            _ => (
                [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                [0.0; 3],
            ),
        };
        View {
            rows,
            eye,
            front: ch.front,
            back: ch.back,
            tan_x: (ch.fov * 0.5 * 0.017_453_292).tan(),
            aspect: SCREEN.0 / SCREEN.1,
        }
    }

    /// The script's lights where their objects' VUE tracks put them.
    fn lights(&self, scene: &Scene) -> Vec<Light> {
        let ch = &scene.chapters[self.chapter];
        let mut out = Vec::new();
        for def in &ch.lights {
            for (o, st) in ch.objects.iter().zip(&self.states) {
                let Some(a) = st.anim(o) else { continue };
                let Some(li) = a
                    .vft
                    .lights
                    .iter()
                    .position(|n| n.eq_ignore_ascii_case(&def.target))
                else {
                    continue;
                };
                let (i, j, f) = prism::frame_pos(a, st.frame);
                let k = &a.vft.light_keys[li];
                let lerp =
                    |x: [f32; 3], y: [f32; 3]| [0, 1, 2].map(|c| x[c] * (1.0 - f) + y[c] * f);
                let pos = lerp(
                    a.vft.positions[k[i].0 as usize],
                    a.vft.positions[k[j].0 as usize],
                );
                let col = lerp(a.vft.colors[k[i].1 as usize], a.vft.colors[k[j].1 as usize]);
                let sign = if def.brightness < 0.0 { -1.0 } else { 1.0 };
                let falloff = def.falloff.max(1e-3);
                let hotspot = def.hotspot.clamp(0.0, falloff);
                out.push(Light {
                    pos: prism::swap(pos).map(|v| v * a.scale),
                    color: col.map(|c| c * sign),
                    brightness: def.brightness.abs(),
                    hotspot2: hotspot * hotspot,
                    falloff2: falloff * falloff,
                    flare: def.flare,
                    flare_scale: def.flare_scale,
                    on: st.visible,
                });
                break;
            }
        }
        // The lights emitters carry: point lights without a hotspot, in the particle
        // system's object, their colours 0 to 255 like the script's ambient light.
        for e in self.particles.iter().filter(|e| !e.gone) {
            let Event::Particle { system, .. } = &ch.events[e.event] else {
                continue;
            };
            for g in e.system.lights(&scene.particles[*system].1) {
                out.push(Light {
                    pos: g.position,
                    color: g.color.map(|c| c / 255.0),
                    brightness: g.brightness,
                    hotspot2: 0.0,
                    falloff2: g.reach * g.reach,
                    flare: false,
                    flare_scale: 0.0,
                    on: true,
                });
            }
        }
        out
    }
}

fn pack(c: [f32; 4]) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    b(c[3]) << 24 | b(c[0]) << 16 | b(c[1]) << 8 | b(c[2])
}

/// The largest 4:3 picture in the window.
pub fn fit(ww: u32, wh: u32) -> (u32, u32) {
    if ww * 3 > wh * 4 {
        (wh * 4 / 3, wh)
    } else {
        (ww, ww * 3 / 4)
    }
}
