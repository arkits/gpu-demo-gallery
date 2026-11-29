use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::render::Player;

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
        meshes: &[u8],
        textures: &[u8],
    ) -> Result<WebPlayer, JsError> {
        let size = (
            canvas.width().clamp(1, 3840),
            canvas.height().clamp(1, 2400),
        );
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instance = wgpu::Instance::new(desc);
        Player::new(
            &instance,
            wgpu::SurfaceTarget::Canvas(canvas),
            size,
            meshes,
            textures,
            1.0 / 60.0,
        )
        .await
        .map(Self)
        .map_err(|error| JsError::new(&error.to_string()))
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.0.resize(width, height);
    }

    pub fn frame(&mut self, now_ms: f64) {
        self.0.frame(now_ms / 1000.0);
    }

    pub fn command(&mut self, command: &str) {
        self.0.renderer.sim.command(command);
        self.0.renderer.invalidate();
    }

    pub fn rates(&mut self, low: f32, high: f32) {
        self.0.renderer.sim.rates(low, high);
    }

    pub fn spin(&mut self, speed: f32) {
        self.0.renderer.sim.spin = speed.clamp(0.0, 1.5);
    }

    pub fn look(&mut self, dx: f32, dy: f32) {
        self.0.renderer.sim.look(dx, dy);
        self.0.renderer.invalidate();
    }

    pub fn zoom(&mut self, amount: f32) {
        self.0.renderer.sim.zoom(amount);
        self.0.renderer.invalidate();
    }

    pub fn fps(&self) -> f32 {
        self.0.renderer.sim.fps
    }
}
