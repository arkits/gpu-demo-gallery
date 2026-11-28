//! The demo: its state each frame (0x41e4b0) and drawing.
use std::collections::HashMap;

use glam::Vec3;

use crate::Error;
use crate::args::Args;
use crate::camera::Camera;
use crate::data::Files;
use crate::gpu::{Gpu, Samplers};
use crate::image;
use crate::nma::{self, Node};
use crate::preset::Preset;
use crate::render::{FrameIn, Lichens, Overlay, OverlayKind, Renderer, Sliders};
use crate::rock::{Rock, RockCB};
use crate::scene::Scene;
use crate::slices::Slices;

pub struct Demo {
    pub args: Args,
    scene_nma: Node,
    pub scene: Scene,
    pub camera: Camera,
    slices: Slices,
    samplers: Samplers,
    rock: Rock,
    renderer: Renderer,
    lichen_cache: HashMap<i32, [wgpu::Texture; 3]>,
    lichens_shown: Option<[i32; 3]>,
    pub sliders: Sliders,
    lights_dirty: bool,
    field_dirty: bool,
    /// Animated (pausable) and real time, seconds.
    pub anim_time: f64,
    pub real_time: f64,
    pub brightness: f32,
    files_presets: Vec<String>,
    /// Frames left to keep building at full speed (tests).
    pub build_limit: i32,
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
        let rock = Rock::new(gpu, &samplers, &scene_nma, grid as u32, depth as u32, ring as u32, &hyper)?;
        let img = |name: &str| -> Result<image::Image, Error> { image::read(name, files.get(name)?) };
        let tex = |name: &str| -> Result<wgpu::TextureView, Error> {
            Ok(gpu.image(name, &img(name)?).create_view(&Default::default()))
        };
        let sky = gpu.cross_cube("skyCube", &img("textures/skycube.tga")?.base());
        let sky_view = sky.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        // rockWetnessVelTexA: half the volume, RGBA8, as a buffer of words.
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
            Ok((k, gpu.image(n, &i).create_view(&Default::default()), (i.width, i.height)))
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
            [tex("textures/detail_color.tga")?, tex("textures/detail_noise.tga")?],
            tex("textures/spectrum.tga")?,
            overlays,
        )?;
        let slider_cb = {
            fn find<'a>(n: &'a Node) -> Option<&'a Node> {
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
        let presets = files.presets();
        let first = presets.first().ok_or("no presets")?.clone();
        let p = Preset::read(files.get(&first)?)?;
        let scene = Scene::from_preset(&p, grid as u32);
        let mut d = Self {
            args,
            scene_nma,
            scene,
            camera: Camera::default(),
            slices: Slices::new(grid, ring, depth),
            samplers,
            rock,
            renderer,
            lichen_cache: HashMap::new(),
            lichens_shown: None,
            sliders,
            lights_dirty: true,
            field_dirty: true,
            anim_time: 0.0,
            real_time: 0.0,
            brightness: 1.0,
            files_presets: presets,
            build_limit: 3,
        };
        d.load_preset(files, &first)?;
        Ok(d)
    }

    pub fn presets(&self) -> &[String] {
        &self.files_presets
    }

    pub fn load_preset(&mut self, files: &Files, name: &str) -> Result<(), Error> {
        let p = Preset::read(files.get(name)?)?;
        let grid = self.slices.grid as u32;
        self.scene = Scene::from_preset(&p, grid);
        self.camera.distance = p.cam[0];
        self.camera.yaw = p.cam[1];
        self.camera.pitch = p.cam[2];
        self.camera.look_at = Vec3::new(p.cam[3], p.cam[4], p.cam[5]);
        self.camera.spin = [0.0; 2];
        self.slices.reset();
        self.field_dirty = true;
        self.lights_dirty = true;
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
                [gpu.image("lichen", &c), gpu.image("lichen bump", &b), gpu.image("lichen disp", &dsp)],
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

    pub fn step(&mut self, dt: f64) {
        self.anim_time += dt;
        self.real_time += dt;
    }

    fn rock_cb(&self) -> RockCB {
        let (g, d) = (self.slices.grid as f32, self.slices.depth as f32);
        let h = self.slices.height;
        let eye = self.camera.eye();
        let m = |a: [glam::Mat4; 4]| a.map(|m| m.to_cols_array());
        RockCB {
            voxel_dim: [g, d, g, 0.0],
            inv_voxel_dim: [1.0 / g, 1.0 / d, 1.0 / g, 0.0],
            inv_voxel_dim_m1: [1.0 / (g - 1.0), 1.0 / d, 1.0 / (g - 1.0), 0.0],
            ws_voxel_size: [2.0 / (g - 1.0), (g - 1.0) / 2.0, 0.0, 0.0],
            uvw_to_ws_y: [h, 1.0 / h, 0.0, 0.0],
            octave: m(self.scene.octave_mats()),
            prewarp: m(self.scene.prewarp_mats()),
            time: [self.anim_time as f32, self.real_time as f32, 0.0, 0.0],
            eye: [eye.x, eye.y, eye.z, 0.0],
            look_at: [self.camera.look_at.x, self.camera.look_at.y, self.camera.look_at.z, 0.0],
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
        gpu.queue.write_buffer(&self.rock.cb, 0, bytemuck::bytes_of(&self.rock_cb()));
        if self.field_dirty {
            self.rock.set_field(gpu, &self.scene.field);
            self.field_dirty = false;
        }
        let work = self.slices.update(self.camera.look_at.y, self.build_limit, self.args.cull_floaters, &self.scene.field);
        self.rock.build(gpu, enc, &work);
        let (bump, disp) = self.scene.bump_disp(&self.args);
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let eye = self.camera.eye();
        let overlays: Vec<(OverlayKind, Overlay)> = Vec::new();
        let f = FrameIn {
            sliders: self.sliders,
            lights: self.scene.lights(),
            lights_changed: std::mem::take(&mut self.lights_dirty),
            view: self.camera.view(),
            proj: self.camera.proj(aspect),
            eye: eye.to_array(),
            blob_xform1: self.scene.blob_xform1(),
            bkg_xform: self.scene.bkg_xforms(),
            anim_time: self.anim_time as f32,
            real_time: self.real_time as f32,
            planar: self.scene.planar,
            bump,
            disp,
            mip_bias: self.args.mip_bias,
            brightness: self.brightness,
            glow_str: 1.0,
            draw_rock: self.brightness > 0.0,
            rainbow_color: [1.0; 4],
            rainbow_dir: [0.0, 1.0, 0.0],
            overlays: &overlays,
        };
        self.renderer.frame(gpu, &self.samplers, &self.rock, enc, out, size, &f);
        let _ = &self.scene_nma;
        Ok(())
    }
}
