//! The browser player: WebGPU on a canvas, content from the deployment's packs.

use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::app::Demo;
use crate::gpu::Gpu;
use crate::ue::{Assets, MemSource, Source};

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

/// The demo's files as they arrive.
#[wasm_bindgen]
#[derive(Default)]
pub struct WebFiles(MemSource);

#[wasm_bindgen]
impl WebFiles {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }
    /// Adds a part made by `scripts/pack.sh` (xz or raw).
    pub fn append(&mut self, data: &[u8]) -> Result<(), JsError> {
        self.0.add_pack(data).map(|_| ()).map_err(|e| JsError::new(&e))
    }
    /// Fails with what is missing.
    pub fn check(&self) -> Result<(), JsError> {
        if let Some(f) = self.0.incomplete().first() {
            return Err(JsError::new(&format!("{f} is incomplete")));
        }
        for f in ["Lunar/Content/Lunar_final.umap", "Engine/GlobalShaderCache-PCD3D_SM5.bin"] {
            if !self.0.exists(f) {
                return Err(JsError::new(&format!("{f} is missing")));
            }
        }
        Ok(())
    }
    pub fn count(&self) -> usize {
        self.0.len()
    }
}

#[wasm_bindgen]
pub struct WebPlayer {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    demo: Demo,
    last: Option<f64>,
}

#[wasm_bindgen]
impl WebPlayer {
    /// `shadow_res`: 0 for the original's r.Shadow.MaxResolution (9000),
    /// limited by the GPU.
    pub async fn create(canvas: HtmlCanvasElement, files: WebFiles, shadow_res: u32) -> Result<WebPlayer, JsError> {
        let size = (canvas.width().max(1), canvas.height().max(1));
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instance = wgpu::Instance::new(desc);
        let surface = instance.create_surface(wgpu::SurfaceTarget::Canvas(canvas)).map_err(|e| JsError::new(&e.to_string()))?;
        let gpu = Gpu::new(&instance, Some(&surface)).await.map_err(|e| JsError::new(&e))?;
        let caps = surface.get_capabilities(gpu.adapter.as_ref().unwrap());
        let format = caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(caps.formats[0]);
        let mut config = surface.get_default_config(gpu.adapter.as_ref().unwrap(), size.0, size.1).ok_or_else(|| JsError::new("canvas not supported"))?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&gpu.device, &config);
        let max = gpu.device.limits().max_texture_dimension_2d;
        let res = if shadow_res == 0 { 9000 } else { shadow_res }.min(max);
        let demo = Demo::new(Assets::new(Box::new(files.0)), gpu, size, res).map_err(|e| JsError::new(&e))?;
        Ok(WebPlayer { surface, config, demo, last: None })
    }
    pub fn resize(&mut self, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(&self.demo.frame.r.gpu.device, &self.config);
        self.demo.resize(self.config.width, self.config.height);
    }
    /// `now` in seconds.
    pub fn frame(&mut self, now: f64) {
        let dt = self.last.map_or(0.0, |l| (now - l).clamp(0.0, 0.1)) as f32;
        self.last = Some(now);
        self.demo.tick(dt);
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => {
                self.surface.configure(&self.demo.frame.r.gpu.device, &self.config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        self.demo.render(&view, self.config.format);
        self.demo.frame.r.gpu.queue.present(frame);
    }
    pub fn toggle_pause(&mut self) {
        self.demo.paused = !self.demo.paused;
    }
    pub fn paused(&self) -> bool {
        self.demo.paused
    }
    pub fn time(&self) -> f32 {
        self.demo.time
    }
    pub fn set_time(&mut self, t: f32) {
        self.demo.time = t.max(0.0);
    }
    /// Sounds that start with the level (Ogg Vorbis, for decodeAudioData).
    pub fn sound_count(&self) -> usize {
        self.demo.sounds.len()
    }
    pub fn sound(&self, i: usize) -> Vec<u8> {
        self.demo.sounds.get(i).cloned().unwrap_or_default()
    }

    /// Shaders or inputs the port lacks in the last frame (for checks).
    pub fn missing(&self) -> String {
        self.demo.frame.missing.join("\n")
    }
}
