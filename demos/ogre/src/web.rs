use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::Player;
use crate::data::Files;

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

/// The demo files as they arrive, by name relative to the demo folder.
#[wasm_bindgen]
#[derive(Default)]
pub struct WebFiles(Files);

#[wasm_bindgen]
impl WebFiles {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }
    /// Opens a pack made by `scripts/pack.sh`.
    pub fn open(pack: &[u8]) -> Result<WebFiles, JsError> {
        let files = Files::open(pack).map_err(|e| JsError::new(&e.to_string()))?;
        Ok(Self(files))
    }
    pub fn insert(&mut self, name: &str, data: Vec<u8>) {
        self.0.insert(name, data);
    }
    /// Fails with the name of what is missing.
    pub fn check(&self) -> Result<(), JsError> {
        let names = self.0.needed().map_err(|e| JsError::new(&e.to_string()))?;
        for n in names {
            self.0.get(&n).map_err(|e| JsError::new(&e.to_string()))?;
        }
        Ok(())
    }
}

/// Browser handle to a running player.
#[wasm_bindgen]
pub struct WebPlayer(Player);

#[wasm_bindgen]
impl WebPlayer {
    pub async fn create(canvas: HtmlCanvasElement, files: &WebFiles) -> Result<WebPlayer, JsError> {
        let size = (canvas.width(), canvas.height());
        let desc = wgpu::InstanceDescriptor::new_without_display_handle();
        let instance = wgpu::util::new_instance_with_webgpu_detection(desc).await;
        let target = wgpu::SurfaceTarget::Canvas(canvas);
        let player = Player::new(&instance, target, size, &files.0).await;
        player
            .map(WebPlayer)
            .map_err(|e| JsError::new(&e.to_string()))
    }
    pub fn ready(&self) -> bool {
        self.0.ready()
    }
    pub fn resize(&mut self, width: u32, height: u32) {
        self.0.resize(width, height);
    }
    pub fn frame(&mut self, now: f64) {
        self.0.frame(now);
    }
    pub fn key(&mut self, key: &str) -> bool {
        self.0.show.key(key)
    }
    pub fn key_up(&mut self, key: &str) {
        self.0.show.key_up(key);
    }
    /// Shows one moment, for checking frames.
    pub fn freeze(&mut self, seconds: f64, yaw: f64, pitch: f64, keys: &str) {
        self.0.show.freeze(seconds, yaw, pitch, keys);
    }
    pub fn paused(&self) -> bool {
        self.0.show.paused
    }
    /// The music: [times started, on, paused, rate].
    pub fn music(&self) -> Vec<f64> {
        let m = self.0.show.music();
        vec![
            f64::from(m.start),
            f64::from(u8::from(m.on)),
            f64::from(u8::from(m.paused)),
            f64::from(m.rate),
        ]
    }
    /// A button (0 left, 1 middle, 2 right) going down or up. Positions are
    /// fractions of the canvas from its top left.
    pub fn button(&mut self, button: u8, down: bool, x: f64, y: f64) {
        self.0.show.button(button, down, x, y);
    }
    pub fn motion(&mut self, x: f64, y: f64) {
        self.0.show.motion(x, y);
    }
    pub fn zoom(&mut self, amount: f32) {
        self.0.show.zoom(amount);
    }
}
