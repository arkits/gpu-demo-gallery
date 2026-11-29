//! The demo: its state each frame (0x41e4b0) and drawing.
use std::collections::HashMap;

use glam::Vec3;

use crate::Error;
use crate::args::Args;
use crate::bugs::Bugs;
use crate::data::Files;
use crate::fly::{self, Driver, Rig};
use crate::gpu::{Gpu, Samplers};
use crate::image;
use crate::listen::{Listen, fmod_volume};
use crate::nma::{self, Node};
use crate::panel::Panel;
use crate::preset::Preset;
use crate::render::{FrameIn, Lichens, Overlay, OverlayKind, Renderer, Sliders};
use crate::rock::{Rock, RockCB};
use crate::scene::Scene;
use crate::slices::Slices;
use crate::state::{Event, State};
use crate::water::{Water, WaterIn};
use crate::{random, rng};

pub struct Demo {
    pub args: Args,
    scene_nma: Node,
    pub scene: Scene,
    pub st: State,
    /// Entropy for the seeds the original took from the performance counter.
    entropy: u64,
    slices: Slices,
    samplers: Samplers,
    rock: Rock,
    renderer: Renderer,
    water: Water,
    bugs: Bugs,
    fly: Driver,
    listen: Listen,
    panel: Panel,
    /// demo+0x12fe8: how loud the water was last frame.
    water_level: f32,
    /// When each waterfall began (demo+0x25a8), animated seconds.
    emitters: Vec<f64>,
    start_xz: [f32; 2],
    water_clear: bool,
    wet_clear: bool,
    water_load: Option<Vec<[f32; 12]>>,
    click: Option<(Vec3, Vec3)>,
    ctrl_click: bool,
    aspect: f32,
    lichen_cache: HashMap<i32, [wgpu::Texture; 3]>,
    lichens_shown: Option<[i32; 3]>,
    pub sliders: Sliders,
    lights_dirty: bool,
    field_dirty: bool,
    files_presets: Vec<String>,
    /// Slices built a frame, if set (tests).
    pub build_limit: Option<i32>,
    /// Draw the help pictures and logo.
    pub show_overlays: bool,
    sounds: Vec<&'static str>,
    levels: [f32; 5],
}

fn find_slider(sliders: &Node, name: &str) -> f32 {
    for c in sliders.nodes("constants") {
        if c.text("paramName") == name {
            return c.num("value", 0) as f32;
        }
    }
    0.0
}

impl Demo {
    pub fn new(gpu: &Gpu, files: &Files, surface: wgpu::TextureFormat) -> Result<Self, Error> {
        let args = Args::parse(std::str::from_utf8(files.get("bin/args.txt")?)?)?;
        let scene_nma = nma::read_text(files.get("models/scenebs.nma")?)?;
        let bkg_nma = nma::read_text(files.get("models/background.nma")?)?;
        let (grid, ring, depth) = args.sizes();
        let samplers = Samplers::new(gpu, args.aniso);
        let vol = |name: &str| -> Result<wgpu::TextureView, Error> {
            let v = image::volume(name, files.get(name)?)?;
            Ok(gpu.volume(name, &v).create_view(&Default::default()))
        };
        let hyper = [
            vol("textures/noise_half_16cubed_mips_00.vol")?,
            vol("textures/noise_half_16cubed_mips_01.vol")?,
            vol("textures/noise_half_16cubed_mips_02.vol")?,
            vol("textures/noise_half_16cubed_mips_03.vol")?,
        ];
        let uncomp = [
            vol("textures/random_noise_00_32x32x32_with_mips.vol")?,
            vol("textures/random_noise_01_32x32x32_with_mips.vol")?,
            vol("textures/random_noise_02_32x32x32_with_mips.vol")?,
        ];
        let rock = Rock::new(
            gpu,
            &samplers,
            &scene_nma,
            grid as u32,
            depth as u32,
            ring as u32,
            &hyper,
        )?;
        let img =
            |name: &str| -> Result<image::Image, Error> { image::read(name, files.get(name)?) };
        let tex = |name: &str| -> Result<wgpu::TextureView, Error> {
            Ok(gpu
                .image(name, &img(name)?)
                .create_view(&Default::default()))
        };
        let sky = gpu.cross_cube("skyCube", &img("textures/skycube.tga")?.base());
        let sky_view = sky.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        // rockWetnessVelTexA: half the volume's size, one byte of wetness per
        // texel held in a word (see rock.wgsl).
        let wet_size = (grid as u64 / 2) * (grid as u64 / 2) * (depth as u64 / 2) * 4;
        let wet = gpu.buffer("rockWetnessVelTexA", wet_size, wgpu::BufferUsages::STORAGE);
        let overlays = vec![
            (OverlayKind::Logo, "textures/logo.tga"),
            (OverlayKind::PressF1, "textures/pressf1.tga"),
            (OverlayKind::Help, "textures/helpscr.tga"),
            (OverlayKind::About, "textures/about.tga"),
        ]
        .into_iter()
        .map(|(k, n)| -> Result<_, Error> {
            let i = img(n)?;
            Ok((
                k,
                gpu.image(n, &i).create_view(&Default::default()),
                (i.width, i.height),
            ))
        })
        .collect::<Result<Vec<_>, Error>>()?;
        let renderer = Renderer::new(
            gpu,
            &samplers,
            &rock,
            surface,
            &uncomp,
            &sky_view,
            &wet,
            [
                tex("textures/detail_color.tga")?,
                tex("textures/detail_noise.tga")?,
            ],
            tex("textures/spectrum.tga")?,
            overlays,
        )?;
        let slider_cb = {
            fn find(n: &Node) -> Option<&Node> {
                if n.kind == "ConstantBuffer" && n.name == "SliderCB" {
                    return Some(n);
                }
                n.fields.iter().find_map(|(_, v)| match v {
                    nma::Value::Nodes(ns) => ns.iter().find_map(find),
                    _ => None,
                })
            }
            find(&bkg_nma).ok_or("SliderCB")?.clone()
        };
        let s = |n| find_slider(&slider_cb, n);
        let sliders = Sliders {
            bump_scale: s("bump_scale"),
            parallax_depth: s("parallax_depth"),
            parallax_distance: s("parallax_distance"),
            fog_density: s("fog_density"),
            vine_thickness: s("vine_thickness"),
            diffuse_light: s("diffuse_light"),
            spec_light: s("spec_light"),
            light_wrap: s("light_wrap"),
            color_saturation: s("color_saturation"),
            texture_scale: s("texture_scale"),
            rainbow_degrees: s("rainbow_degrees"),
            rainbow_strength: s("rainbow_strength"),
            ambient_occlusion_exp: s("ambient_occlusion_exp"),
            pad: [0.0; 3],
        };
        let water_nma = nma::read_text(files.get("models/particlewater.nma")?)?;
        let water = Water::new(
            gpu,
            &samplers,
            &rock,
            &water_nma,
            &renderer.lights_buf,
            &renderer.spec_view,
            files,
            crate::render::SAMPLES,
            wet,
        )?;
        let nma_file = |n: &str| -> Result<Node, Error> { nma::read_text(files.get(n)?) };
        let fly_nma = nma_file("models/fly.nma")?;
        let bugs = Bugs::new(
            gpu,
            &samplers,
            &nma_file("models/flock.nma")?,
            &fly_nma,
            &nma_file("models/geo_fly.nma")?,
            &rock.cb,
            &rock.field_view,
            [&renderer.diffuse_view, &renderer.spec_view],
            [
                tex("textures/df_body_color.tga")?,
                tex("textures/df_body_norm.tga")?,
                tex("textures/df_limb_color.tga")?,
                tex("textures/df_limb_norm.tga")?,
            ],
        )?;
        let fly = Driver::new(Rig::new(&fly_nma)?);
        let listen = Listen::new(gpu, &rock.cb, water.particles());
        let cb: Vec<(String, f32, f32)> = slider_cb
            .nodes("constants")
            .iter()
            .map(|c| {
                (
                    c.text("paramName").to_string(),
                    c.num("min", 0) as f32,
                    c.num("max", 0) as f32,
                )
            })
            .collect();
        let panel = Panel::new(
            gpu,
            surface,
            &cb,
            &img("textures/sliderbar.tga")?,
            &img("textures/sliderbutton.tga")?,
        );
        let presets = files.presets();
        let first = presets.first().ok_or("no presets")?.clone();
        let p = Preset::read(files.get(&first)?)?;
        let scene = Scene::from_preset(&p, grid as u32);
        let d = Self {
            args,
            scene_nma,
            scene,
            st: State::new(),
            entropy: 0x9e3779b97f4a7c15,
            slices: Slices::new(grid, ring, depth),
            samplers,
            rock,
            renderer,
            water,
            bugs,
            fly,
            listen,
            panel,
            water_level: 0.0,
            emitters: Vec::new(),
            start_xz: [1.0, 1.0],
            water_clear: true,
            wet_clear: true,
            water_load: None,
            click: None,
            ctrl_click: false,
            aspect: 4.0 / 3.0,
            lichen_cache: HashMap::new(),
            lichens_shown: None,
            sliders,
            lights_dirty: true,
            field_dirty: true,
            files_presets: presets,
            build_limit: None,
            show_overlays: true,
            sounds: Vec::new(),
            levels: [0.0; 5],
        };
        Ok(d)
    }

    /// Mixes in outside randomness (the original seeded from the clock and the
    /// performance counter).
    pub fn seed(&mut self, e: u64) {
        self.entropy ^= e.wrapping_mul(0x9e3779b97f4a7c15);
    }

    /// 0x422610: `srand(timeGetTime())` at start, so each run differs.
    pub fn seed_clock(&mut self, ms: u64) {
        self.st.rand.srand(ms as u32);
        self.seed(ms);
    }

    /// A line for tests: time, frame, autopilot and waterfalls.
    pub fn report(&self) -> String {
        format!(
            "t {:.2} frame {} auto {} emitters {} help {:.2} bugs {} sound {:.2?}",
            self.st.anim,
            self.st.frame,
            u8::from(self.st.auto),
            self.emitters.len(),
            self.st.help,
            self.bugs.drawn,
            self.levels,
        )
    }

    fn entropy16(&mut self) -> u32 {
        self.entropy ^= self.entropy << 13;
        self.entropy ^= self.entropy >> 7;
        self.entropy ^= self.entropy << 17;
        (self.entropy >> 20) as u32 & 0x7fff
    }

    /// 0x426b50 ('g'): new rock, new seeds, noise transforms.
    pub fn new_geometry(&mut self) {
        let grid = self.slices.grid as u32;
        let (field, octave, prewarp) = random::geometry(grid, &mut self.st.rand);
        let t = self.entropy16();
        self.st.rand.srand(t);
        let mut seeds = [0u32; 64];
        for s in &mut seeds {
            let _ = self.st.rand.next();
            let q = self.entropy16();
            *s = rng::scramble(q & 0x7fff ^ (q >> 15) & 0x7fff);
        }
        self.scene.table = rng::table(&seeds, &mut self.st.rand);
        self.scene.blob_trans = random::blob_translations(&mut self.st.rand);
        let (rot, trans) = random::bkg_xforms(&mut self.st.rand);
        self.scene.bkg_rot = rot;
        self.scene.bkg_trans = trans;
        self.scene.seeds = seeds;
        self.scene.field = field;
        self.scene.octave = octave;
        self.scene.prewarp = prewarp;
        self.rock_reset();
    }

    /// 0x404530's tail: the rock is rebuilt from scratch, the waterfalls and
    /// the wetness go (0x426b50, 0x427e10: demo+0x2b2a, 0x2b2b).
    fn rock_reset(&mut self) {
        self.slices.reset();
        self.field_dirty = true;
        self.st.emitter_timer = 5.0;
        self.water_clear = true;
        self.wet_clear = true;
        self.emitters.clear();
    }

    /// 0x425010 ('t'): three lichens for a random motif.
    pub fn new_textures(&mut self) {
        let old = self.scene.lichen[0];
        let (l, p) = random::textures(&self.args, old, None, &mut self.st.rand);
        self.scene.lichen = l;
        self.scene.planar = p;
    }

    /// 0x4239e0 ('l'): three random lights.
    pub fn new_lights(&mut self, vivid: bool) {
        let (c, d) = random::lights(vivid, &mut self.st.rand);
        self.scene.light_col = c;
        self.scene.light_dir = d;
        self.scene.light_angle = 0.0;
        self.lights_dirty = true;
    }

    /// 0x427e10: a preset, numbered or at random (0x427d10).
    pub fn preset(&mut self, files: &Files, which: Option<i32>, stop: bool) -> Result<(), Error> {
        let name = match which {
            Some(n) => format!("presets/{n:08}.roc"),
            None => {
                let n = self.files_presets.len() as i32;
                if n == 0 {
                    return Ok(());
                }
                let k = self.st.rand.next() % n;
                self.files_presets[k as usize].clone()
            }
        };
        if !files.has(&name) {
            return Ok(());
        }
        if stop {
            self.st.autopilot_off(true);
        }
        self.load_preset(files, &name)
    }

    pub fn presets(&self) -> &[String] {
        &self.files_presets
    }

    pub fn load_preset(&mut self, files: &Files, name: &str) -> Result<(), Error> {
        let p = Preset::read(files.get(name)?)?;
        let grid = self.slices.grid as u32;
        self.scene = Scene::from_preset(&p, grid);
        self.scene.table = rng::table(&self.scene.seeds, &mut self.st.rand);
        // 0x427e10: the bug camera stops, and starts again two frames on if
        // the preset was saved with it.
        self.st.bug_cam_in = -1;
        self.st.set_bug_cam(false, true);
        if !p.emitters.is_empty() {
            let seed = self.st.rand.next() as f32 / 32767.0;
            let t = self.st.anim as f32;
            self.water_load = Some(crate::water::load_emitters(
                &p.emitters,
                t,
                self.water.lifetime(),
                seed,
            ));
        }
        let c = &mut self.st.camera;
        c.distance = p.cam[0];
        c.yaw = p.cam[1];
        c.pitch = p.cam[2];
        c.look_at = Vec3::new(p.cam[3], p.cam[4], p.cam[5]);
        c.spin = [0.0; 2];
        self.st.look_target = c.look_at;
        self.rock_reset();
        // One waterfall per run of emitters sharing a rate (0x4172a0).
        let mut last = None;
        for e in &p.emitters {
            if last != Some(e.pos[3]) {
                self.emitters.push(self.st.anim);
                last = Some(e.pos[3]);
            }
        }
        self.lights_dirty = true;
        if self.st.auto {
            self.st.resume_blend();
        }
        Ok(())
    }

    fn lichens(&mut self, gpu: &Gpu, files: &Files) -> Result<(), Error> {
        let want = self.scene.lichens(&self.args);
        if self.lichens_shown == Some(want) {
            return Ok(());
        }
        for &l in &want {
            if self.lichen_cache.contains_key(&l) {
                continue;
            }
            let pick = |base: &str| -> Result<image::Image, Error> {
                for ext in ["dds", "tga"] {
                    let n = format!("{base}.{ext}");
                    if files.has(&n) {
                        return image::read(&n, files.get(&n)?);
                    }
                }
                Err(format!("missing {base}").into())
            };
            let c = pick(&format!("textures_big/lichen{l}"))?;
            let b = pick(&format!("textures_big/dxdy/lichen{l}_bump"))?;
            let dsp = pick(&format!("textures_big/disp/lichen{l}_disp"))?;
            self.lichen_cache.insert(
                l,
                [
                    gpu.image("lichen", &c),
                    gpu.image("lichen bump", &b),
                    gpu.image("lichen disp", &dsp),
                ],
            );
        }
        let v = |l: i32, k: usize| self.lichen_cache[&l][k].create_view(&Default::default());
        let views = [
            v(want[0], 0),
            v(want[1], 0),
            v(want[2], 0),
            v(want[0], 1),
            v(want[1], 1),
            v(want[2], 1),
            v(want[0], 2),
            v(want[1], 2),
            v(want[2], 2),
        ];
        self.renderer.set_lichens(gpu, &Lichens { views });
        self.lichens_shown = Some(want);
        Ok(())
    }

    /// One frame of behaviour at wall-clock `now` seconds (0x41e4b0).
    pub fn step(&mut self, files: &Files, now: f64) -> Result<(), Error> {
        if self.st.frame == 0 {
            if self.args.start_preset < 0 {
                self.new_geometry();
                self.new_textures();
                self.new_lights(false);
            } else {
                self.preset(files, Some(self.args.start_preset), true)?;
            }
        }
        if self.st.frame == 4 && !self.st.auto {
            self.st.autopilot_on();
        }
        self.st.time(now);
        self.st.camera();
        for e in std::mem::take(&mut self.st.events) {
            match e {
                Event::NewGeometry => self.new_geometry(),
                Event::NewTextures => self.new_textures(),
                Event::NewLights { vivid } => self.new_lights(vivid),
                Event::Preset(w) => {
                    let stop = w.is_some();
                    self.preset(files, w, stop)?
                }
                Event::LightAnimation => self.scene.light_anim = !self.scene.light_anim,
                Event::ClearWaterfalls => {
                    self.water_clear = true;
                    self.emitters.clear();
                    self.listen.soon();
                }
                _ => {}
            }
        }
        if self.scene.light_anim {
            self.scene.light_angle = (f64::from(self.st.adt as f32) * 0.6000000238418579
                + f64::from(self.scene.light_angle)) as f32;
            self.lights_dirty = true;
        }
        self.st.frame += 1;
        Ok(())
    }

    fn rock_cb(&self) -> RockCB {
        let (g, d) = (self.slices.grid as f32, self.slices.depth as f32);
        let h = self.slices.height;
        let eye = self.st.camera.eye();
        let m = |a: [glam::Mat4; 4]| a.map(|m| m.to_cols_array());
        RockCB {
            voxel_dim: [g, d, g, 0.0],
            inv_voxel_dim: [1.0 / g, 1.0 / d, 1.0 / g, 0.0],
            inv_voxel_dim_m1: [1.0 / (g - 1.0), 1.0 / d, 1.0 / (g - 1.0), 0.0],
            ws_voxel_size: [2.0 / (g - 1.0), (g - 1.0) / 2.0, 0.0, 0.0],
            uvw_to_ws_y: [h, 1.0 / h, 0.0, 0.0],
            octave: m(self.scene.octave_mats()),
            prewarp: m(self.scene.prewarp_mats()),
            time: [self.st.shader_time as f32, self.st.real as f32, 0.0, 0.0],
            eye: [eye.x, eye.y, eye.z, 0.0],
            look_at: [
                self.st.camera.look_at.x,
                self.st.camera.look_at.y,
                self.st.camera.look_at.z,
                0.0,
            ],
        }
    }

    /// Records a frame into `out`.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        files: &Files,
        enc: &mut wgpu::CommandEncoder,
        out: &wgpu::TextureView,
        size: (u32, u32),
    ) -> Result<(), Error> {
        self.lichens(gpu, files)?;
        gpu.queue
            .write_buffer(&self.rock.cb, 0, bytemuck::bytes_of(&self.rock_cb()));
        if self.field_dirty {
            self.rock.set_field(gpu, &self.scene.field);
            self.field_dirty = false;
        }
        let limit = self.build_limit.unwrap_or(if self.st.brightness == 0.0 {
            16
        } else if self.st.slow {
            1
        } else {
            3
        });
        let work = if self.st.freeze {
            Default::default()
        } else {
            self.slices.update(
                self.st.camera.look_at.y,
                limit,
                self.args.cull_floaters,
                &self.scene.field,
            )
        };
        self.rock.build(gpu, enc, &work);
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        self.aspect = aspect;
        self.listen.read(gpu);
        self.bugs_frame(gpu);
        let win = self.water_frame(aspect);
        self.water.step(gpu, enc, &win);
        self.listen.tally(enc, self.water.cur());
        if self.st.bugs_on {
            if std::mem::take(&mut self.st.flock_reset) {
                self.bugs.reset();
            }
            self.bugs.update(gpu, enc);
        }
        let (bump, disp) = self.scene.bump_disp(&self.args);
        let eye = self.st.camera.eye();
        let overlays = self.overlays(size);
        let f = FrameIn {
            sliders: self.sliders,
            lights: self.scene.lights(),
            lights_changed: std::mem::take(&mut self.lights_dirty),
            view: self.st.camera.view(),
            proj: self.st.camera.proj(aspect),
            eye: eye.to_array(),
            blob_xform1: self.scene.blob_xform1(),
            bkg_xform: self.scene.bkg_xforms(),
            anim_time: self.st.anim as f32,
            real_time: self.st.real as f32,
            planar: self.scene.planar,
            bump,
            disp,
            mip_bias: self.args.mip_bias,
            brightness: self.st.brightness,
            glow_str: 1.0,
            draw_rock: self.st.brightness > 0.0,
            wireframe: self.st.wireframe,
            rainbow_color: [1.0; 4],
            rainbow_dir: [0.0, 1.0, 0.0],
            overlays: &overlays,
        };
        let bugs = self.st.bugs_on && !self.st.planes;
        self.panel.visible = self.st.sliders;
        self.renderer.frame(
            gpu,
            &self.samplers,
            &self.rock,
            Some(&self.water),
            bugs.then_some(&self.bugs),
            (self.st.bugs_on && self.st.planes).then_some(&self.bugs),
            Some(&mut self.panel),
            enc,
            out,
            size,
            &f,
        );
        let _ = &self.scene_nma;
        Ok(())
    }

    /// The logo and "press F1" (menu.nma; opacity falls after ten idle
    /// minutes, 0x41d090), and the help and about pictures at one texel per
    /// pixel, centred (decal2D_1to1pix).
    fn overlays(&mut self, size: (u32, u32)) -> Vec<(OverlayKind, Overlay)> {
        let (help, about) = self.st.overlays();
        if !self.show_overlays {
            return Vec::new();
        }
        let idle = (self.st.real - self.st.last_pointer).max(0.0) as f32;
        let logo = (600.0 - idle).max(0.0);
        let mut v = Vec::new();
        let quad = |scale: [f32; 2], offset: [f32; 2]| {
            [
                offset[0] - scale[0],
                offset[1] - scale[1],
                offset[0] + scale[0],
                offset[1] + scale[1],
            ]
        };
        if self.args.logo {
            let rect = quad([0.16, 0.20], [0.875, -0.555]);
            v.push((
                OverlayKind::Logo,
                Overlay {
                    rect,
                    misc: [logo, 1.0, self.st.shader_time as f32, 0.0],
                },
            ));
        }
        let f1 = if self.args.help_button { logo } else { 0.0 };
        if f1 > 0.0 {
            let rect = quad([0.16, 0.20], [0.875, -0.555]);
            v.push((
                OverlayKind::PressF1,
                Overlay {
                    rect,
                    misc: [f1, 0.0, self.st.shader_time as f32, 0.0],
                },
            ));
        }
        for (k, o) in [(OverlayKind::Help, help), (OverlayKind::About, about)] {
            if o <= 0.0 {
                continue;
            }
            let Some((w, h)) = self.renderer.overlay_size(k) else {
                continue;
            };
            let mut sx = w as f32 / size.0 as f32;
            let mut sy = h as f32 / size.1 as f32;
            if sy > 1.0 {
                sx /= sy;
                sy = 1.0;
            }
            v.push((
                k,
                Overlay {
                    rect: [-sx, -sy, sx, sy],
                    misc: [o, 0.0, 0.0, 0.0],
                },
            ));
        }
        v
    }

    pub fn key(&mut self, k: &str) {
        self.st.key(k);
    }

    /// 0x417e30: the flock's constants each frame, and with the bugs on, the
    /// dragonflies' matrices from the flock as last read back.
    fn bugs_frame(&mut self, gpu: &Gpu) {
        self.bugs.read(gpu);
        if self.st.bug_cam_in >= 0 {
            self.st.bug_cam_in -= 1;
        }
        if self.st.bug_cam_in == 0 {
            self.st.set_bug_cam(true, true);
        }
        let t = self.st.anim;
        let cam = &self.st.camera;
        let look = if self.st.bug_cam {
            self.st.bug_look
        } else {
            cam.look_at
        };
        let goals = fly::goals(t, cam.look_at.y);
        let cb = &mut self.bugs.cb;
        cb.look = [
            look.x,
            look.y,
            look.z,
            if self.st.bug_cam { 1.0 } else { 0.0 },
        ];
        cb.long_term_goal1 = goals[0].extend(0.0).to_array();
        cb.long_term_goal2 = goals[1].extend(0.0).to_array();
        cb.random_seed = self.st.rand.next() as f32 / 32767.0;
        cb.time = [t as f32, self.st.real as f32, self.st.adt as f32, 0.0];
        if !self.st.bugs_on {
            return;
        }
        let vp = cam.proj(self.aspect) * cam.view();
        let view = fly::View {
            eye: cam.eye(),
            back: cam.rotation().transform_vector3(Vec3::Z),
            planes: fly::planes(vp),
        };
        let aspect = self.aspect;
        let camera = &mut self.st.camera;
        let mut set_cam = |at: Vec3, yaw: f32, pitch: f32| {
            camera.look_at = at;
            camera.yaw = yaw;
            camera.pitch = pitch;
            camera.spin = [0.0; 2];
            fly::planes(camera.proj(aspect) * camera.view())
        };
        let f = self.fly.frame(
            t,
            &self.scene.table,
            &self.bugs.particles,
            &view,
            self.st.bug_cam,
            &mut set_cam,
        );
        let c = &self.st.camera;
        let vp = c.proj(self.aspect) * c.view();
        let opacity = if self.st.freeze || self.st.slow {
            1.0
        } else {
            0.6
        };
        self.bugs
            .set(gpu, &f, vp, c.eye(), opacity, self.st.wireframe);
        // The insects hush when the water is loud (last frame's level).
        let w = f64::from(self.water_level);
        let b = f64::from(self.st.brightness);
        let level = |sum: f32, div: f64, hush: f64, gain: f64| {
            let v = ((f64::from(sum) / div) as f32).clamp(0.0, 1.0);
            fmod_volume(((1.0 - w * hush) * gain * f64::from(v) * b) as f32)
        };
        self.levels[2] = level(f.buzz[0], 50.0, 0.6200000047683716, 0.699999988079071);
        self.levels[3] = level(f.buzz[1], 9.0, 0.550000011920929, 0.699999988079071);
        self.levels[4] = level(f.buzz[2], 2.5, 0.15000000596046448, 0.8500000238418579);
    }

    /// 0x415c40 and 0x4157f0: waterfalls expire after EmitterLifetime; more
    /// of them share the emission; the autopilot starts one now and then.
    fn water_frame(&mut self, aspect: f32) -> WaterIn {
        let now = self.st.anim;
        let life = f64::from(self.water.lifetime());
        self.emitters.retain(|t| (now - t) as f32 <= life as f32);
        let emit_scale = 2.5 / (self.emitters.len() as f32 + 1.5);
        let random_seed = self.st.rand.next() as f32 / 32767.0;
        let mut auto = false;
        if self.st.auto {
            self.st.emitter_timer -= self.st.adt as f32;
            if self.st.emitter_timer < 0.0 && self.emitters.len() < 3 {
                auto = true;
                self.st.emitter_timer = self.water.lifetime() / 2.5;
                let n = (self.start_xz[0].hypot(self.start_xz[1])).max(1e-6);
                let mut v = [-self.start_xz[0] / n, -self.start_xz[1] / n];
                let a = self.st.rand.unit() as f32;
                let b = self.st.rand.unit() as f32;
                v[0] += (a - 0.5) * 0.49;
                v[1] += (b - 0.5) * 0.49;
                let l = v[0].hypot(v[1]).max(1e-6);
                self.start_xz = [v[0] / l * 2.0, v[1] / l * 2.0];
                self.emitters.push(now);
            }
        }
        let heard = self.listen.frame(
            now,
            self.st.camera.eye(),
            &self.slices.slots.iter().map(|s| s.ypos).collect::<Vec<_>>(),
            self.slices.height,
        );
        self.water_level = heard.water;
        for k in 0..2 {
            self.levels[k] =
                fmod_volume((f64::from(heard.volumes[k]) * f64::from(self.st.brightness)) as f32);
        }
        let click = self.click.take();
        if click.is_some() {
            self.emitters.push(now);
            self.sounds.push("audio/addemitter.wav");
        }
        let view = self.st.camera.view();
        let proj = self.st.camera.proj(aspect);
        WaterIn {
            time: [
                self.st.anim as f32,
                self.st.real as f32,
                self.st.adt as f32,
                0.0,
            ],
            random_seed,
            click,
            auto,
            start_xz: self.start_xz,
            emit_scale,
            view_proj: proj * view,
            view,
            eye: self.st.camera.eye(),
            clear: std::mem::take(&mut self.water_clear),
            clear_wetness: std::mem::take(&mut self.wet_clear),
            load: self.water_load.take(),
            wet: !self.st.freeze,
        }
    }

    /// One-shot sounds started since the last call.
    pub fn take_sounds(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.sounds)
    }

    /// The looping sounds and their volumes (0x45afa0 loads them; bkg1 plays
    /// at full volume, the others follow the water and the bugs).
    pub fn sound_levels(&self) -> Vec<(&'static str, f32)> {
        vec![
            ("audio/bkg1.ogg", 1.0),
            ("audio/waterfall.ogg", self.levels[0]),
            ("audio/waterfallsplashes.ogg", self.levels[1]),
            ("audio/flycluster.ogg", self.levels[2]),
            ("audio/flybed3.ogg", self.levels[3]),
            ("audio/insectflap.ogg", self.levels[4]),
        ]
    }

    /// Pointer at fractions of the window; Ctrl with a left press plants a
    /// waterfall where the ray meets the rock (0x40e840).
    pub fn pointer(&mut self, x: f32, y: f32, buttons: u8, ctrl: bool) {
        let left_down = buttons & 1 != 0 && !self.ctrl_click;
        if ctrl
            && left_down
            && self.emitters.len() < 6
            && self.st.help <= 0.0
            && self.st.about <= 0.0
        {
            let vp = self.st.camera.proj(self.aspect) * self.st.camera.view();
            let inv = vp.inverse();
            let ndc = glam::Vec2::new(x * 2.0 - 1.0, 1.0 - y * 2.0);
            let near = inv.project_point3(ndc.extend(0.0));
            let far = inv.project_point3(ndc.extend(1.0));
            self.click = Some((self.st.camera.eye(), (far - near).normalize()));
        }
        self.ctrl_click = buttons & 1 != 0;
        self.panel.visible = self.st.sliders;
        if self
            .panel
            .pointer(x, y, buttons & 1 != 0, &mut self.sliders)
        {
            return;
        }
        self.st.pointer(x, y, buttons);
    }
}
