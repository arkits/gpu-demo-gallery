use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::data::Files;
use crate::player::Player;

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

fn failed(e: crate::Error) -> JsError {
    JsError::new(&e.to_string())
}

/// The demo files as they arrive.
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
        Files::open(pack).map(Self).map_err(failed)
    }
    /// Adds another part of a split pack.
    pub fn append(&mut self, pack: &[u8]) -> Result<(), JsError> {
        self.0.extend(pack).map_err(failed)
    }
    /// A file by its path below the demo folder; unwanted ones are dropped.
    pub fn insert(&mut self, path: &str, data: Vec<u8>) {
        self.0.insert(path, data);
    }
    /// Fails with the name of what is missing.
    pub fn check(&self) -> Result<(), JsError> {
        self.0.check().map_err(failed)
    }
    /// Whether the files hold `path` (with a leading folder or not).
    pub fn wanted(path: &str) -> bool {
        crate::data::wanted(path)
    }
}

/// Browser handle to a running player.
#[wasm_bindgen]
pub struct WebPlayer(Player);

#[wasm_bindgen]
impl WebPlayer {
    pub async fn create(canvas: HtmlCanvasElement, files: WebFiles) -> Result<WebPlayer, JsError> {
        let size = (canvas.width(), canvas.height());
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instance = wgpu::Instance::new(desc);
        let target = wgpu::SurfaceTarget::Canvas(canvas);
        let player = Player::new(&instance, target, size, files.0).await;
        player.map(WebPlayer).map_err(failed)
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
    /// A key by its `KeyboardEvent.key`.
    pub fn key(&mut self, key: &str) {
        self.0.demo.key(key);
    }
    /// Position as fractions of the canvas from its top left; buttons 1 left, 2 right,
    /// 4 middle.
    pub fn pointer(&mut self, x: f32, y: f32, buttons: u8, ctrl: bool) {
        self.0.demo.pointer(x, y, buttons, ctrl);
    }
    /// One-shot sounds to start, by path.
    pub fn cues(&mut self) -> Vec<String> {
        self.0
            .demo
            .take_sounds()
            .into_iter()
            .map(String::from)
            .collect()
    }
    /// The looping sounds, by path.
    pub fn loops(&self) -> Vec<String> {
        self.0
            .demo
            .sound_levels()
            .into_iter()
            .map(|(n, _)| n.to_string())
            .collect()
    }
    /// Their volumes now, in the order of `loops`.
    pub fn levels(&self) -> Vec<f32> {
        self.0
            .demo
            .sound_levels()
            .into_iter()
            .map(|(_, v)| v)
            .collect()
    }
    /// A sound's bytes, for the page to decode.
    pub fn sound(&self, path: &str) -> Option<Vec<u8>> {
        self.0.files.get(path).ok().map(<[u8]>::to_vec)
    }
    /// What tests look at.
    pub fn report(&self) -> String {
        self.0.demo.report()
    }
    pub fn error(&self) -> Option<String> {
        self.0.error.clone()
    }
}
