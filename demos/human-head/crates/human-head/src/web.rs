//! The browser player (wasm-bindgen). Points are canvas pixels, times seconds.
use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::files::Files;
use crate::player::Player;

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

/// The demo's files: a pack made by `scripts/pack.sh`.
#[wasm_bindgen]
pub struct WebFiles(Files);

#[wasm_bindgen]
impl WebFiles {
    pub fn open(pack: &[u8]) -> Result<WebFiles, JsError> {
        Files::open(pack)
            .map(WebFiles)
            .map_err(|e| JsError::new(&e.to_string()))
    }
}

#[wasm_bindgen]
pub struct WebPlayer(Player);

#[wasm_bindgen]
impl WebPlayer {
    /// `scale`: device pixels per CSS pixel (the menus are laid out in CSS pixels).
    pub async fn create(
        canvas: HtmlCanvasElement,
        files: WebFiles,
        scale: f32,
    ) -> Result<WebPlayer, JsError> {
        let size = (canvas.width(), canvas.height());
        let desc = wgpu::InstanceDescriptor::new_without_display_handle();
        let instance = wgpu::util::new_instance_with_webgpu_detection(desc).await;
        let player = Player::new(
            &instance,
            wgpu::SurfaceTarget::Canvas(canvas),
            size,
            scale,
            &files.0,
            &mut |_| {},
        )
        .await;
        drop(files);
        player
            .map(WebPlayer)
            .map_err(|e| JsError::new(&e.to_string()))
    }
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        self.0.resize(width, height, scale);
    }
    pub fn frame(&mut self, now: f64) {
        self.0.frame(now);
    }
    /// Steps the original's frame clock (30 a second) without drawing, for stills.
    pub fn advance(&mut self, seconds: f64) {
        for _ in 0..(seconds * 30.0) as usize {
            let t = self.0.app.demo.step_at;
            self.0.app.demo.step(&mut self.0.app.scene, t);
        }
    }
    pub fn preset(&mut self, i: usize) {
        self.0.app.demo.preset(&mut self.0.app.scene, i.min(5));
    }
    /// A typed character; true if it asks to quit.
    pub fn key(&mut self, key: &str) -> bool {
        key.chars().fold(false, |q, c| self.0.key(c) || q)
    }
    pub fn help_key(&mut self) {
        self.0.help_key();
    }
    pub fn mouse_button(&mut self, button: usize, down: bool, x: f64, y: f64) {
        self.0.mouse_button(button, down, x, y);
    }
    pub fn mouse_move(&mut self, x: f64, y: f64) {
        self.0.mouse_move(x, y);
    }
    pub fn quit(&self) -> bool {
        self.0.quit
    }
}
