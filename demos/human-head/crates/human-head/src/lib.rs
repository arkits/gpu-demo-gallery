//! NVIDIA's Human Head (2007, GeForce 8800 Ultra): Eugene d'Eon's texture-space subsurface
//! scattering of Doug Jones' head, rebuilt from HumanHead.exe (NVDemoView, OpenGL and Cg).
// Constants are the program's own.
#![allow(clippy::approx_constant, clippy::excessive_precision)]
pub mod demo;
pub mod files;
pub mod image;
pub mod math;
pub mod player;
pub mod render;
pub mod scene;
pub mod ui;
#[cfg(target_arch = "wasm32")]
mod web;

use std::collections::HashMap;

pub use files::Files;

pub type Error = Box<dyn std::error::Error>;

pub const TITLE: &str = "Human Head";

/// `displayArgs.txt` as the demo writes it (`0x40bd70`): a 1920 × 1200 window, the scene drawn
/// at 2304 × 1440 and filtered down. The port keeps that ratio to its window.
pub const RENDER_SCALE: f32 = 1.2;

/// The demo's paths are relative to `bin` (`..\textures\x.tga`); the files are keyed from the
/// demo's folder.
pub fn path_of(name: &str) -> String {
    let n = name.replace('\\', "/");
    n.trim_start_matches("../")
        .trim_start_matches("./")
        .to_owned()
}

pub fn render_size(window: (u32, u32)) -> (u32, u32) {
    (
        ((window.0 as f32 * RENDER_SCALE).round() as u32).max(1),
        ((window.1 as f32 * RENDER_SCALE).round() as u32).max(1),
    )
}

pub struct App {
    pub scene: scene::Scene,
    pub renderer: render::Renderer,
    pub programs: render::ProgramMap,
    pub demo: demo::Demo,
    pub ui: ui::Ui,
    /// The final pass's shader and input as keys 0–5 set them (`0x411eb0`).
    final_fs: [usize; 2],
}

impl App {
    pub fn new(
        files: &Files,
        device: wgpu::Device,
        queue: wgpu::Queue,
        window: (u32, u32),
        progress: &mut dyn FnMut(&str),
    ) -> Result<App, Error> {
        let read = |p: &str| files.read(&path_of(p));
        let args =
            String::from_utf8_lossy(&files.read("bin/args.txt").ok_or("missing bin/args.txt")?)
                .into_owned();
        let mut lines = args
            .lines()
            .map(|l| l.split("//").next().unwrap_or("").trim());
        let (sc, geo, menu) = (
            lines.next().unwrap_or(""),
            lines.next().unwrap_or(""),
            lines.next().unwrap_or(""),
        );
        let scene_node = nv_scene::read(&read(sc).ok_or(format!("missing {sc}"))?)
            .map_err(|e| format!("{sc}: {e}"))?;
        // args.txt says geo_skin1; the file is geo_Skin1 (Windows does not mind).
        let geo_node = nv_scene::read(&read(geo).ok_or(format!("missing {geo}"))?)
            .map_err(|e| format!("{geo}: {e}"))?;
        let menu_text =
            String::from_utf8_lossy(&read(menu).ok_or(format!("missing {menu}"))?).into_owned();
        let menu_node = nv_scene::nma::read(&menu_text).map_err(|e| format!("{menu}: {e}"))?;
        let mut scene = scene::Scene::build(&scene_node, &geo_node, &menu_node)?;
        let mut renderer = render::Renderer::new(device, queue, window, render_size(window));
        // The programs as the viewer compiled them (tools/hh_compile.py).
        let index: HashMap<String, String> = parse_index(&String::from_utf8_lossy(
            &files
                .read("asm/index.json")
                .ok_or("missing asm/index.json (run tools/hh_compile.py)")?,
        ))?;
        let mut programs = HashMap::new();
        for p in &scene.programs {
            let (entry, profile) = p.profile.split_once('|').unwrap();
            let key = format!("{}|{entry}|{profile}", p.file);
            let asm = index.get(&key).ok_or(format!("no listing for {key}"))?;
            let text = String::from_utf8_lossy(
                &files
                    .read(&format!("asm/{asm}"))
                    .ok_or(format!("missing asm/{asm}"))?,
            )
            .into_owned();
            programs.insert(p.name.clone(), renderer.add_program(&text, &p.name)?);
        }
        // The viewer's built-in programs the menus draw with.
        for (name, file) in [
            ("_scr_tex", "_scr_tex.vp40"),
            ("_tex_mod_color", "_tex_mod_color.fp40"),
            ("_texture", "_texture.fp40"),
        ] {
            let profile = if file.contains(".vp") {
                "gp4vp"
            } else {
                "gp4fp"
            };
            let key = format!("..\\shaders\\{file}|main|{profile}");
            let asm = index.get(&key).ok_or(format!("no listing for {key}"))?;
            let text = String::from_utf8_lossy(
                &files
                    .read(&format!("asm/{asm}"))
                    .ok_or(format!("missing asm/{asm}"))?,
            )
            .into_owned();
            programs.insert(name.to_owned(), renderer.add_program(&text, name)?);
        }
        renderer.load(&scene, &read, progress)?;
        if let Some(t) = files.read("bin/slider_params.txt") {
            scene.load_slider_params(&String::from_utf8_lossy(&t));
        }
        let mut demo = demo::Demo::new(&mut scene)?;
        let ui = ui::Ui::new(&menu_node, &scene)?;
        demo.preset(&mut scene, 0);
        let final_fs = [
            *programs.get("finalComp1_f").ok_or("no finalComp1_f")?,
            *programs.get("finalComp2_f").ok_or("no finalComp2_f")?,
        ];
        Ok(App {
            scene,
            renderer,
            programs,
            demo,
            ui,
            final_fs,
        })
    }

    pub fn resize(&mut self, window: (u32, u32)) -> Result<(), Error> {
        self.renderer
            .resize(&self.scene, window, render_size(window))
    }

    /// Keys 0–5 (`0x411eb0`): 0 the normal image (finalComp1 on bigRenderColorTarget), 1–5 a
    /// blurred irradiance texture through finalComp2.
    pub fn set_view(&mut self, k: u32) {
        self.demo.view = k;
        let (fs, tex) = match k {
            0 => ("finalComp1_f", "bigRenderColorTarget"),
            n => (
                "finalComp2_f",
                [
                    "textureLightBlur0",
                    "textureLightBlur1",
                    "textureLightBlur2",
                    "textureLightBlur3",
                    "textureLightBlur4",
                ][(n - 1) as usize],
            ),
        };
        if let Some(i) = self.scene.settings_index("rs_finalComp1") {
            self.scene.settings[i].fs = fs.to_owned();
        }
        if let Some(s) = self.scene.shape("quadProxy_shape_nvPrimaryRenderPass") {
            for p in &mut self.scene.shapes[s].fparams {
                if let scene::Param::Texture { name, texture, .. } = p
                    && name == "inputTex"
                {
                    *texture = tex.to_owned();
                }
            }
        }
        let _ = self.final_fs;
    }

    pub fn update(&mut self, now: f64) {
        self.demo.update(&mut self.scene, now);
    }

    pub fn render(&mut self, target: &wgpu::TextureView) -> Result<(), Error> {
        let App {
            scene,
            renderer,
            programs,
            ui,
            ..
        } = self;
        renderer.frame(scene, programs, target, &mut |r| {
            ui.prepare(r, scene, programs)
        })
    }
}

/// index.json: {"file|entry|profile": "listing", ...} (flat, written by tools/hh_compile.py).
fn parse_index(t: &str) -> Result<HashMap<String, String>, Error> {
    let mut m = HashMap::new();
    let mut s = t
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or("bad index.json")?;
    let read_str = |s: &mut &str| -> Result<String, Error> {
        let t = s.trim_start();
        let t = t.strip_prefix('"').ok_or("bad index.json")?;
        let mut out = String::new();
        let mut it = t.char_indices();
        while let Some((i, c)) = it.next() {
            match c {
                '"' => {
                    *s = &t[i + 1..];
                    return Ok(out);
                }
                '\\' => {
                    let (_, e) = it.next().ok_or("bad index.json")?;
                    out.push(e);
                }
                c => out.push(c),
            }
        }
        Err("bad index.json".into())
    };
    while !s.trim().is_empty() {
        let k = read_str(&mut s)?;
        s = s.trim_start().strip_prefix(':').ok_or("bad index.json")?;
        let v = read_str(&mut s)?;
        m.insert(k, v);
        s = s.trim_start();
        s = s.strip_prefix(',').unwrap_or(s);
    }
    Ok(m)
}
