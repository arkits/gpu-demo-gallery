use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use sushi_engine::Archive;

use crate::Player;

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

/// Browser handle to a running player.
#[wasm_bindgen]
pub struct WebPlayer(Player);

#[wasm_bindgen]
impl WebPlayer {
    /// `archive` is the user's `Sushi.ati` or its repacked form.
    pub async fn create(
        canvas: HtmlCanvasElement,
        archive: Vec<u8>,
        logo: Vec<u8>,
    ) -> Result<WebPlayer, JsError> {
        let size = (canvas.width(), canvas.height());
        let desc = wgpu::InstanceDescriptor::new_without_display_handle();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..desc
        });
        let target = wgpu::SurfaceTarget::Canvas(canvas);
        // Unpacked first so the packed bytes are freed before the demo is parsed:
        // wasm memory never shrinks, so the peak is what a phone must have.
        let archive = {
            let bytes = archive;
            Archive::open(&bytes).map_err(|e| JsError::new(&e.to_string()))?
        };
        let player = Player::new(&instance, target, size, archive, &logo).await;
        player
            .map(WebPlayer)
            .map_err(|e| JsError::new(&e.to_string()))
    }
    pub fn ready(&mut self) -> bool {
        self.0.ready()
    }
    pub fn warmed(&self) -> f32 {
        self.0.warmed()
    }
    pub fn resize(&mut self, width: u32, height: u32) {
        self.0.resize(width, height);
    }
    /// `now` in seconds.
    pub fn frame(&mut self, now: f64) {
        self.0.frame(now);
    }
    pub fn titles(&self) -> Vec<String> {
        self.0.titles()
    }
    /// Draws one fixed moment of a chapter, counted from 0.
    pub fn freeze(&mut self, chapter: usize, time: f64) {
        self.0.show.go(chapter);
        self.0.show.set_time(time);
        if !self.0.show.paused() {
            self.0.show.key(" ");
        }
    }
    pub fn go(&mut self, chapter: usize) {
        self.0.show.go(chapter);
    }
    pub fn chapter(&self) -> usize {
        self.0.show.chapter()
    }
    pub fn paused(&self) -> bool {
        self.0.show.paused()
    }
    pub fn brightness(&self) -> f32 {
        self.0.show.brightness()
    }
    pub fn time(&self) -> f32 {
        self.0.show.time()
    }
    pub fn take_restart(&mut self) -> bool {
        self.0.show.take_restart()
    }
    pub fn key(&mut self, key: &str) -> bool {
        self.0.show.key(key)
    }
    pub fn drag(&mut self, dx: f32, dy: f32) {
        self.0.show.drag(dx, dy);
    }
    pub fn zoom(&mut self, amount: f32) {
        self.0.show.zoom(amount);
    }
}
