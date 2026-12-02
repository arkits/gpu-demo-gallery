//! The browser player: WebGPU on a canvas; the page feeds input and plays sounds.

use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::game::Key;
use crate::player::Player;
use crate::res::bundle::Bundles;

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
}

/// The demo's resources as they arrive.
#[wasm_bindgen]
#[derive(Default)]
pub struct WebFiles(Bundles);

#[wasm_bindgen]
impl WebFiles {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }
    /// Adds a part of the pack made by `scripts/pack.sh`, or one of the demo's
    /// own `bundle/` files.
    pub fn append(&mut self, data: &[u8]) -> Result<(), JsError> {
        crate::app::add_pack(&mut self.0, data).map_err(|e| JsError::new(&e))
    }
    /// Fails with what is missing.
    pub fn check(&self) -> Result<(), JsError> {
        use crate::res::bundle::kind;
        let need = [
            (kind::shader_library(), "base"),
            (kind::config(), "core/rendering/renderer"),
            (kind::unit(), "units/cave/cave"),
        ];
        for (k, n) in need {
            if self.0.get_named(k, n).is_none() {
                return Err(JsError::new(&format!("{n} is missing")));
            }
        }
        Ok(())
    }
    pub fn count(&self) -> usize {
        self.0.len()
    }
}

fn key(code: &str) -> Option<Key> {
    Some(match code {
        "KeyW" => Key::W,
        "KeyA" => Key::A,
        "KeyS" => Key::S,
        "KeyD" => Key::D,
        "KeyQ" => Key::Q,
        "KeyE" => Key::E,
        "Space" => Key::Space,
        "Enter" | "NumpadEnter" => Key::Enter,
        "F1" => Key::F1,
        "F2" => Key::F2,
        "F3" => Key::F3,
        "F4" => Key::F4,
        "KeyP" => Key::P,
        "KeyO" => Key::O,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        _ => return None,
    })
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
        let mut player = Player::create(&instance, Some(target), size, files.0)
            .await
            .map_err(|e| JsError::new(&e))?;
        // The page exposes the benchmark pause control.
        player.game.debug = true;
        Ok(WebPlayer(player))
    }
    pub fn resize(&mut self, width: u32, height: u32) {
        self.0.resize(width, height);
    }
    pub fn frame(&mut self, now: f64) {
        self.0.frame(now);
    }
    /// Whether the page handles the key (by `KeyboardEvent.code`).
    pub fn handles(code: &str) -> bool {
        key(code).is_some()
    }
    pub fn key(&mut self, code: &str, down: bool, repeat: bool) {
        let Some(k) = key(code) else { return };
        if down {
            if !repeat {
                self.0.input.pressed.insert(k);
            }
            self.0.input.held.insert(k);
        } else {
            self.0.input.held.remove(&k);
        }
    }
    /// Releases every key (the page lost focus).
    pub fn release(&mut self) {
        self.0.input.held.clear();
    }
    /// Mouse movement in pixels.
    pub fn mouse(&mut self, dx: f32, dy: f32) {
        self.0.input.mouse += glam::Vec2::new(dx, dy);
    }
    /// Wheel notches, up positive.
    pub fn wheel(&mut self, notches: f32) {
        self.0.input.wheel += notches;
    }
    /// Whether the camera follows the mouse (Space toggles it, as in the original).
    pub fn mouse_focus(&self) -> bool {
        self.0.game.mouse_focus
    }
    pub fn state(&self) -> String {
        format!("{:?}", self.0.game.state)
    }
    /// Sounds started since the last call: [id, name, looping, positional] each.
    pub fn started(&mut self) -> js_sys::Array {
        let a = js_sys::Array::new();
        for v in self.0.take_started() {
            let e = js_sys::Array::new();
            e.push(&v.id.into());
            e.push(&v.name.into());
            e.push(&v.looping.into());
            e.push(&v.pos.is_some().into());
            a.push(&e);
        }
        a
    }
    pub fn stopped(&mut self) -> Vec<u32> {
        self.0.take_stopped()
    }
    /// Left and right gains of every positional voice: id, l, r, ...
    pub fn gains(&self) -> Vec<f32> {
        let mut out = Vec::new();
        for v in &self.0.voices {
            if let Some([l, r]) = self.0.gains(v) {
                out.extend([v.id as f32, l, r]);
            }
        }
        out
    }
    /// A sound decoded to f32 PCM: channels, rate, then samples interleaved.
    pub fn sound(&self, name: &str) -> Option<Vec<f32>> {
        let pcm = crate::audio::decode(self.0.sound(name)?)?;
        let mut out = vec![pcm.channels as f32, pcm.rate as f32];
        out.extend(pcm.samples);
        Some(out)
    }
}
