use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::{Error, assets::Assets, render::Player, simulation::Navigation};

fn js_error(error: Error) -> JsError {
    JsError::new(&error.to_string())
}

#[wasm_bindgen(start)]
fn start() {
    console_error_panic_hook::set_once();
}

#[wasm_bindgen]
pub struct WebPlayer(Player);

#[wasm_bindgen]
impl WebPlayer {
    pub async fn create(
        canvas: HtmlCanvasElement,
        scene: &[u8],
        normals: &[u8],
        displacement: &[u8],
    ) -> Result<WebPlayer, JsError> {
        let mut assets = Assets::default();
        for pack in [scene, normals, displacement] {
            assets.append(pack).map_err(js_error)?;
        }
        let size = (canvas.width().max(1), canvas.height().max(1));
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instance = wgpu::Instance::new(descriptor);
        let player = Player::new(&instance, wgpu::SurfaceTarget::Canvas(canvas), size, assets)
            .await
            .map_err(js_error)?;
        Ok(Self(player))
    }

    pub fn needs_detail_maps(&self) -> bool {
        self.0.renderer.needs_detail_maps()
    }

    pub fn load_detail_maps(&mut self, bytes: &[u8]) -> Result<(), JsError> {
        self.0.renderer.load_detail_maps(bytes).map_err(js_error)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.0.resize(width, height);
    }

    /// Canvas pixels per CSS pixel, used to size the original GUI images.
    pub fn set_ui_scale(&mut self, scale: f32) {
        self.0.renderer.ui_scale = scale.max(0.25);
    }

    pub fn frame(&mut self, now: f64) {
        self.0.frame(now);
    }

    pub fn key(&mut self, key: &str, down: bool) {
        self.0.renderer.sim.key(key, down);
    }

    pub fn look(&mut self, dx: f32, dy: f32) {
        self.0.renderer.sim.look(dx, dy);
    }

    pub fn zoom(&mut self, amount: f32) {
        self.0.renderer.sim.zoom(amount);
    }

    pub fn release_all(&mut self) {
        self.0.renderer.sim.release_all();
    }

    pub fn audio_levels(&self) -> Vec<f32> {
        self.0.renderer.audio_levels().to_vec()
    }

    pub fn navigation(&self) -> u32 {
        match self.0.renderer.sim.navigation {
            Navigation::Orbit => 1,
            Navigation::Flight => 2,
            Navigation::Autopilot => 3,
        }
    }
}
