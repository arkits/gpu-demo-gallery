//! Browser front end (WebGPU); the page (web/index.html) draws the original's ribbon UI.

use std::rc::Rc;

use wasm_bindgen::prelude::*;
use web_sys::HtmlCanvasElement;

use crate::app::{App, Pick};
use crate::camera::Drag;
use crate::content::{Files, Memory};
use crate::model::GpuModel;
use crate::render::Tracer;
use crate::session::Session;
use crate::shader::Sources;
use crate::{Error, ui};

fn js(e: Error) -> JsError {
    JsError::new(&e.to_string())
}

fn unxz(b: &[u8]) -> Result<Vec<u8>, Error> {
    use std::io::Read;
    let mut out = Vec::new();
    lzma_rust2::XzReader::new(b, false).read_to_end(&mut out)?;
    Ok(out)
}

#[wasm_bindgen(start)]
fn start() {
    console_error_panic_hook::set_once();
}

#[wasm_bindgen]
pub struct WebPlayer {
    app: App,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    annotations: Vec<Vec<(String, String)>>,
}

#[wasm_bindgen]
impl WebPlayer {
    /// `base` is the xz-compressed base pack.
    pub async fn create(canvas: HtmlCanvasElement, base: &[u8]) -> Result<WebPlayer, JsError> {
        let mut files = Memory::default();
        files.unpack(&unxz(base).map_err(js)?).map_err(js)?;
        let p = |n: &str| -> Result<String, JsError> {
            Ok(
                String::from_utf8_lossy(&files.read(&format!("programs/{n}.ptx")).map_err(js)?)
                    .into_owned(),
            )
        };
        let src = Sources::parse(
            &p("raygen")?,
            &[
                &p("uber")?,
                &p("phong")?,
                &p("metal")?,
                &p("glass")?,
                &p("carpaint")?,
            ],
        )
        .map_err(js)?;
        let (w, h) = (canvas.width().max(1), canvas.height().max(1));
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instance = wgpu::Instance::new(desc);
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| JsError::new(&e.to_string()))?;
        // Some browsers answer a high-performance request with no adapter at all while
        // an unqualified one succeeds; ask once more without the preference.
        let mut options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        };
        let adapter = match instance.request_adapter(&options).await {
            Ok(a) => Ok(a),
            Err(_) => {
                options.power_preference = wgpu::PowerPreference::None;
                instance.request_adapter(&options).await
            }
        }
        .map_err(|e| JsError::new(&format!("WebGPU adapter: {e}")))?;
        let limits = adapter.limits();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits {
                    max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
                    max_buffer_size: limits.max_buffer_size,
                    max_storage_buffers_per_shader_stage: limits
                        .max_storage_buffers_per_shader_stage
                        .min(16),
                    ..wgpu::Limits::default()
                },
                ..Default::default()
            })
            .await
            .map_err(|e| JsError::new(&format!("WebGPU device: {e}")))?;
        let caps = surface.get_capabilities(&adapter);
        let mut config = surface
            .get_default_config(&adapter, w, h)
            .ok_or_else(|| JsError::new("canvas surface unsupported"))?;
        if let Some(f) = caps.formats.iter().copied().find(|f| !f.is_srgb()) {
            config.format = f;
        }
        surface.configure(&device, &config);
        let tracer = Tracer::new(device, queue, &src, config.format).map_err(js)?;
        let annotations = ui::program_annotations(&src);
        let session = Session::new(&src);
        let app = App::new(
            tracer,
            session,
            Box::new(files),
            Box::new(|_: &dyn Files, p: &str| Err(format!("model {p} not loaded").into())),
        );
        Ok(WebPlayer {
            app,
            surface,
            config,
            annotations,
        })
    }

    pub fn catalog(&self) -> String {
        ui::catalog(&self.app)
    }

    pub fn state(&mut self) -> String {
        ui::state(&mut self.app, &self.annotations)
    }

    /// Model files still to fetch for a scene, vehicle or environment.
    pub fn missing(&self, kind: &str, index: usize) -> Vec<String> {
        let c = &self.app.catalog;
        let list = match kind {
            "scene" => c
                .scenes
                .get(index)
                .map(|s| self.app.models_of_scene(&s.path)),
            "vehicle" => c
                .vehicles
                .get(index)
                .map(|m| self.app.models_of_element(&m.mf)),
            _ => c
                .environments
                .get(index)
                .map(|m| self.app.models_of_element(&m.mf)),
        };
        list.unwrap_or_default()
            .into_iter()
            .filter(|p| !self.app.is_cached(p))
            .collect()
    }

    /// Baked model (xz) for a .sbf path.
    pub fn provide_model(&mut self, path: &str, xz: &[u8]) -> Result<(), JsError> {
        let raw = unxz(xz).map_err(js)?;
        let m = GpuModel::read(&raw).map_err(js)?;
        drop(raw);
        self.app.insert_model(path, m);
        Ok(())
    }

    pub fn load_scene(&mut self, i: usize) -> Result<(), JsError> {
        self.app.load_scene(i).map_err(js)
    }
    pub fn set_vehicle(&mut self, i: usize) -> Result<(), JsError> {
        self.app.set_vehicle(i).map_err(js)
    }
    pub fn set_environment(&mut self, i: usize) -> Result<(), JsError> {
        self.app.set_environment(i).map_err(js)
    }
    pub fn set_style(&mut self, mf: &str) -> Result<(), JsError> {
        self.app.set_style(mf).map_err(js)
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.config.width = w.max(1);
        self.config.height = h.max(1);
        self.surface
            .configure(&self.app.tracer.device, &self.config);
        self.app.restart();
    }

    pub fn frame(&mut self, now: f64) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            _ => {
                self.surface
                    .configure(&self.app.tracer.device, &self.config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        self.app
            .frame(now, &view, self.config.width, self.config.height);
        self.app.tracer.queue.present(frame);
    }

    /// button: 0 left, 1 middle, 2 right.
    pub fn pointer_down(
        &mut self,
        button: u32,
        x: f32,
        y: f32,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) {
        let (w, h) = (self.config.width as f32, self.config.height as f32);
        if self.app.pick != Pick::None && button == 0 {
            let mode = self.app.pick;
            self.app.click_pick(x, y, w, h, mode);
            self.app.pick = Pick::None;
            return;
        }
        match (button, ctrl, shift) {
            (0, true, _) => self.app.begin_drag(Drag::Pan, x, y),
            (0, _, true) => self.app.begin_drag(Drag::Truck, x, y),
            (0, _, _) => self.app.begin_drag(Drag::Orbit, x, y),
            (1, true, _) => self.app.begin_drag(Drag::Roll, x, y),
            (1, _, _) => self.app.begin_drag(Drag::Truck, x, y),
            (2, _, _) => {
                let mode = if ctrl {
                    Pick::Focus
                } else if alt {
                    Pick::Material
                } else {
                    Pick::Pivot
                };
                self.app.click_pick(x, y, w, h, mode);
            }
            _ => {}
        }
    }
    pub fn pointer_move(&mut self, x: f32, y: f32) {
        let (w, h) = (self.config.width as f32, self.config.height as f32);
        self.app.motion(x, y, w, h);
    }
    pub fn pointer_up(&mut self) {
        self.app.end_drag();
    }
    pub fn wheel(&mut self, notches: f32, shift: bool, ctrl: bool) {
        self.app.wheel(notches, shift, ctrl);
    }

    pub fn camera(&mut self, i: usize, store: bool) {
        self.app.camera_preset(i, store);
    }
    pub fn zoom_all(&mut self) {
        let a = self.config.width as f32 / self.config.height as f32;
        self.app.zoom_all(a);
    }
    pub fn speed(&mut self, faster: bool) {
        self.app.speed(faster);
    }
    pub fn set(&mut self, name: &str, v: f32) {
        ui::set(&mut self.app, name, v);
    }
    pub fn toggle(&mut self, name: &str) {
        match name {
            "hq" => self.app.hq = !self.app.hq,
            "rendering" => self.app.rendering = !self.app.rendering,
            "cycle" => {
                let on = !self.app.cycle;
                self.app.start_cycle(on);
            }
            _ => {}
        }
    }
    pub fn set_pick(&mut self, mode: &str) {
        self.app.pick = match mode {
            "material" => Pick::Material,
            "focus" => Pick::Focus,
            "pivot" => Pick::Pivot,
            _ => Pick::None,
        };
    }
    pub fn set_material_param(&mut self, name: &str, values: Vec<f32>) {
        ui::set_material_param(&mut self.app, name, &values);
    }
    pub fn render_size(&self) -> Vec<u32> {
        let (w, h) = self.app.render_size(self.config.width, self.config.height);
        vec![w, h]
    }
}

#[allow(dead_code)]
fn _unused(_: Rc<()>) {}

#[wasm_bindgen]
impl WebPlayer {
    pub fn scene_file(&self) -> String {
        ui::scene_file(&self.app, &self.annotations)
    }
    pub fn style_file(&self) -> String {
        ui::style_file(&self.app, &self.annotations)
    }
    /// Models a user scene file needs (call `provide_model` for each, then `load_scene_text`).
    pub fn missing_for_scene_text(&self, text: &str) -> Vec<String> {
        let s = crate::scene::parse_scene(text);
        s.elements
            .iter()
            .filter(|(n, _)| n == "environment" || n == "vehicle")
            .flat_map(|(_, v)| self.app.models_of_element(&crate::session::models_path(v)))
            .filter(|p| !self.app.is_cached(p))
            .collect()
    }
    pub fn load_scene_text(&mut self, text: &str) -> Result<(), JsError> {
        self.app
            .add_user_file("user/loaded.sf", text.as_bytes().to_vec());
        self.app.load_scene_path("user/loaded.sf").map_err(js)
    }
    pub fn load_style_text(&mut self, text: &str) -> Result<(), JsError> {
        self.app
            .add_user_file("user/loaded.mf", text.as_bytes().to_vec());
        self.app.set_style("user/loaded.mf").map_err(js)
    }
}
