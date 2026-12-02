//! The browser player (wasm-bindgen + WebGPU).

use crate::app::{Demo, Key};
use crate::scene::MemFs;
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

/// The demo's files: a pack made by `scripts/pack.sh`.
#[wasm_bindgen]
pub struct WebFiles(MemFs);

#[wasm_bindgen]
impl WebFiles {
    pub fn open(pack: &[u8]) -> Result<WebFiles, JsError> {
        crate::pack::unpack(pack)
            .map(WebFiles)
            .map_err(|e| JsError::new(&e))
    }
}

#[wasm_bindgen]
pub struct WebPlayer {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    view_format: wgpu::TextureFormat,
    demo: Demo,
    last: Option<f64>,
}

fn key_of(name: &str) -> Option<Key> {
    Some(match name {
        "ArrowUp" => Key::Up,
        "ArrowDown" => Key::Down,
        "ArrowLeft" => Key::Left,
        "ArrowRight" => Key::Right,
        "Enter" => Key::Enter,
        " " => Key::Space,
        s if s.chars().count() == 1 => Key::Char(s.chars().next()?.to_ascii_lowercase()),
        _ => return None,
    })
}

#[wasm_bindgen]
impl WebPlayer {
    pub async fn create(canvas: HtmlCanvasElement, files: &WebFiles) -> Result<WebPlayer, JsError> {
        let size = (canvas.width().max(1), canvas.height().max(1));
        let desc = wgpu::InstanceDescriptor::new_without_display_handle();
        let instance = wgpu::util::new_instance_with_webgpu_detection(desc).await;
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| JsError::new(&e.to_string()))?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|e| JsError::new(&format!("WebGPU is not available: {e}")))?;
        let want = wgpu::Features::TEXTURE_COMPRESSION_BC
            | wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::DEPTH_CLIP_CONTROL
            | wgpu::Features::DUAL_SOURCE_BLENDING;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: None,
                required_features: adapter.features() & want,
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| JsError::new(&e.to_string()))?;
        let mut config = surface
            .get_default_config(&adapter, size.0, size.1)
            .ok_or_else(|| JsError::new("unsupported canvas"))?;
        // WebGPU canvases are not sRGB; draw through an sRGB view (the original's back
        // buffer is sRGB).
        config.format = config.format.remove_srgb_suffix();
        let view_format = config.format.add_srgb_suffix();
        config.view_formats = vec![view_format];
        surface.configure(&device, &config);
        let demo = Demo::new(&files.0, device, queue, view_format, size);
        Ok(WebPlayer {
            surface,
            config,
            view_format,
            demo,
            last: None,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(&self.demo.r.device, &self.config);
        self.demo.resize(self.config.width, self.config.height);
    }

    /// `now`: seconds.
    pub fn frame(&mut self, now: f64) {
        let dt = self.last.map(|l| now - l).unwrap_or(0.0);
        self.last = Some(now);
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => {
                self.surface.configure(&self.demo.r.device, &self.config);
                return;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.view_format),
            ..Default::default()
        });
        self.demo
            .frame(dt, &view, (self.config.width, self.config.height));
        self.demo.r.queue.present(frame);
    }

    pub fn sound_count(&self) -> usize {
        crate::audio::SOUNDS.len()
    }
    /// A sound file (WAV) to decode, or an empty array.
    pub fn sound_data(&self, i: usize) -> Vec<u8> {
        self.demo
            .sounds
            .get(i)
            .cloned()
            .flatten()
            .unwrap_or_default()
    }
    pub fn sound_looped(&self, i: usize) -> bool {
        crate::audio::SOUNDS
            .get(i)
            .map(|d| d.looped)
            .unwrap_or(false)
    }
    /// Per sound: loop gain this frame.
    pub fn sound_gains(&self) -> Vec<f32> {
        self.demo.audio.out.gain.clone()
    }
    pub fn sound_rates(&self) -> Vec<f32> {
        self.demo.audio.out.rate.clone()
    }
    /// One-shots started this frame: index, gain, index, gain…
    pub fn sound_starts(&self) -> Vec<f32> {
        self.demo
            .audio
            .out
            .start
            .iter()
            .flat_map(|&(i, g)| [i as f32, g])
            .collect()
    }

    /// A mouse or touch press/release at canvas pixel (`x`, `y`) from the top left.
    pub fn pointer(&mut self, x: f32, y: f32, down: bool) {
        let size = (self.config.width, self.config.height);
        self.demo.click(glam::Vec3::new(x, y, 0.0), down, size);
    }

    pub fn release_input(&mut self) {
        self.demo.release_input();
    }

    /// A key by its DOM `KeyboardEvent.key`; returns whether the demo used it.
    pub fn key(&mut self, name: &str, down: bool) -> bool {
        match key_of(name) {
            Some(k) => {
                self.demo.key(k, down);
                true
            }
            None => false,
        }
    }
}
