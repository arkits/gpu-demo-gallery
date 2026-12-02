//! The demo as one object: device, surface, resources, renderer and the ported
//! scripts, driven a frame at a time by the native and browser shells.

use glam::{Mat4, Vec2, Vec3};

use crate::game::{Game, Input, SoundCmd};
use crate::gpu::Gpu;
use crate::render::frame::Renderer;
use crate::res::bundle::{Bundles, kind};
use crate::scene::Resources;

/// A playing sound, for the shells to mix.
#[derive(Clone, Debug)]
pub struct Voice {
    pub id: u32,
    pub name: String,
    pub looping: bool,
    /// X3DAudio's CurveDistanceScaler.
    pub scaler: f32,
    pub pos: Option<Vec3>,
}

pub struct Player {
    pub gpu: Gpu,
    surface: Option<(wgpu::Surface<'static>, wgpu::SurfaceConfiguration)>,
    pub res: Resources,
    pub renderer: Renderer,
    pub game: Game,
    pub input: Input,
    size: [u32; 2],
    last: Option<f64>,
    pub voices: Vec<Voice>,
    started: Vec<Voice>,
    stopped: Vec<u32>,
}

/// Features the port uses when the adapter has them.
pub fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
    adapter.features()
        & (wgpu::Features::TEXTURE_COMPRESSION_BC | wgpu::Features::POLYGON_MODE_LINE)
}

impl Player {
    /// Opens a device for `target` (or none, to draw offscreen).
    pub async fn create(
        instance: &wgpu::Instance,
        target: Option<wgpu::SurfaceTarget<'static>>,
        size: (u32, u32),
        bundles: Bundles,
    ) -> Result<Player, String> {
        let surface = match target {
            Some(t) => Some(instance.create_surface(t).map_err(|e| e.to_string())?),
            None => None,
        };
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface.as_ref(),
                force_fallback_adapter: false,
                ..Default::default()
            })
            .await
            .map_err(|e| format!("no graphics adapter: {e}"))?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("stone giant"),
                required_features: features(&adapter),
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| format!("no device: {e}"))?;
        let gpu = Gpu::new(device, queue);
        let (surface, format) = match surface {
            Some(s) => {
                let caps = s.get_capabilities(&adapter);
                // The original's back buffer is R8G8B8A8_UNORM: tone mapping writes
                // display values.
                let format = caps
                    .formats
                    .iter()
                    .copied()
                    .find(|f| {
                        matches!(
                            f,
                            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                        )
                    })
                    .unwrap_or(caps.formats[0]);
                let mut config = s
                    .get_default_config(&adapter, size.0.max(1), size.1.max(1))
                    .ok_or("surface not supported")?;
                config.format = format;
                config.present_mode = wgpu::PresentMode::AutoVsync;
                config.alpha_mode = caps.alpha_modes[0];
                s.configure(&gpu.device, &config);
                (Some((s, config)), format)
            }
            None => (None, wgpu::TextureFormat::Rgba8Unorm),
        };
        Player::new(gpu, surface, format, size, bundles)
    }

    fn new(
        gpu: Gpu,
        surface: Option<(wgpu::Surface<'static>, wgpu::SurfaceConfiguration)>,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        bundles: Bundles,
    ) -> Result<Player, String> {
        let mut res = Resources::new(&gpu, bundles);
        let renderer = crate::app::load_renderer(&gpu, &mut res, format)?;
        let mut p = Player {
            gpu,
            surface,
            res,
            renderer,
            game: Game::new(false),
            input: Input::default(),
            size: [0, 0],
            last: None,
            voices: Vec::new(),
            started: Vec::new(),
            stopped: Vec::new(),
        };
        p.resize(size.0, size.1);
        Ok(p)
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if self.size == [w, h] {
            return;
        }
        self.size = [w, h];
        if let Some((s, c)) = &mut self.surface {
            c.width = w;
            c.height = h;
            s.configure(&self.gpu.device, c);
        }
        self.renderer.resize(&self.gpu, w, h);
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Runs the frame at `now` seconds and presents it.
    pub fn frame(&mut self, now: f64) {
        let dt = self.last.map_or(1.0 / 60.0, |l| (now - l).clamp(0.0, 0.25)) as f32;
        self.last = Some(now);
        let Some((surface, config)) = &self.surface else {
            return;
        };
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(&self.gpu.device, config);
                return;
            }
            _ => return,
        };
        let view = frame.texture.create_view(&Default::default());
        self.step(dt, &view);
        self.gpu.queue.present(frame);
    }

    /// Updates by `dt` seconds and renders into `target`.
    pub fn step(&mut self, dt: f32, target: &wgpu::TextureView) {
        let size = Vec2::new(self.size[0] as f32, self.size[1] as f32);
        let gui = self
            .game
            .update(&self.gpu, &mut self.res, dt, &self.input, size);
        self.input.pressed.clear();
        self.input.mouse = Vec2::ZERO;
        self.input.wheel = 0.0;
        self.renderer.settings.tessellation = self.game.tessellation;
        // The nv_dof branch (compute kernels over structured buffers) is not ported.
        self.renderer.settings.nv_dof = false;
        // Without line rasterization (WebGPU) the WIREFRAME shaders would draw solid.
        self.renderer.settings.wireframe = self.game.wireframe
            && self
                .gpu
                .device
                .features()
                .contains(wgpu::Features::POLYGON_MODE_LINE);
        let (scene, view) = self.game.scene(&mut self.res, &self.gpu, gui);
        let view = crate::render::frame::View { dt, ..view };
        self.renderer.render(&self.gpu, &scene, &view, target);
        for cmd in std::mem::take(&mut self.game.world.sounds) {
            match cmd {
                SoundCmd::Play {
                    id,
                    name,
                    looping,
                    volume,
                    pos,
                } => {
                    let v = Voice {
                        id,
                        name,
                        looping,
                        scaler: volume.unwrap_or(crate::audio::DEFAULT_SCALER),
                        pos,
                    };
                    self.voices.push(v.clone());
                    self.started.push(v);
                }
                SoundCmd::Stop { id } => {
                    self.voices.retain(|v| v.id != id);
                    self.started.retain(|v| v.id != id);
                    self.stopped.push(id);
                }
            }
        }
    }

    /// Sounds started since the last call.
    pub fn take_started(&mut self) -> Vec<Voice> {
        std::mem::take(&mut self.started)
    }

    /// Sounds stopped since the last call.
    pub fn take_stopped(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.stopped)
    }

    /// Left and right gains of a voice now; `None` for one heard unpositioned.
    pub fn gains(&self, v: &Voice) -> Option<[f32; 2]> {
        v.pos
            .map(|p| crate::audio::positional(self.listener(), p, v.scaler))
    }

    pub fn listener(&self) -> Mat4 {
        self.game.world.listener
    }

    /// A sound's resource bytes.
    pub fn sound(&self, name: &str) -> Option<&[u8]> {
        self.res.bundles.get_named(kind::wav(), name)
    }
}
