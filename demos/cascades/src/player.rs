//! The demo in a window or canvas.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use wgpu::CurrentSurfaceTexture as Acquired;

use crate::Error;
use crate::data::Files;
use crate::demo::Demo;
use crate::gpu::Gpu;

pub struct Player {
    gpu: Gpu,
    pub demo: Demo,
    pub files: Files,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    ready: Arc<AtomicBool>,
    pub error: Option<String>,
}

impl Player {
    pub async fn new(
        instance: &wgpu::Instance,
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        (width, height): (u32, u32),
        files: Files,
    ) -> Result<Self, Error> {
        let surface = instance.create_surface(target)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await?;
        let gpu = Gpu::from_adapter(&adapter).await?;
        let mut config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or("surface not supported by this adapter")?;
        let caps = surface.get_capabilities(&adapter);
        let plain = caps.formats.iter().copied().find(|f| !f.is_srgb());
        config.format = plain.unwrap_or(config.format);
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);
        let mut demo = Demo::new(&gpu, &files, config.format)?;
        demo.seed_clock(clock_ms());
        let mut player = Self {
            gpu,
            demo,
            files,
            surface,
            config,
            ready: Arc::new(AtomicBool::new(false)),
            error: None,
        };
        player.warm_up();
        Ok(player)
    }

    /// Draws once unseen: pipelines may be compiled on first use.
    fn warm_up(&mut self) {
        let t = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.draw(&t.create_view(&Default::default()), (64, 64));
        let done = self.ready.clone();
        self.gpu
            .queue
            .on_submitted_work_done(move || done.store(true, Ordering::Release));
    }

    /// True once the GPU has compiled everything. Poll before starting.
    pub fn ready(&self) -> bool {
        let _ = self.gpu.device.poll(wgpu::PollType::Poll);
        self.ready.load(Ordering::Acquire)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let max = self.gpu.device.limits().max_texture_dimension_2d;
        let (width, height) = (width.clamp(1, max), height.clamp(1, max));
        if (width, height) != (self.config.width, self.config.height) {
            (self.config.width, self.config.height) = (width, height);
            self.surface.configure(&self.gpu.device, &self.config);
        }
    }

    /// Advances to wall-clock `now` seconds and draws. False if the surface was
    /// unavailable.
    pub fn frame(&mut self, now: f64) -> bool {
        if let Err(e) = self.demo.step(&self.files, now) {
            self.error = Some(e.to_string());
        }
        let frame = match self.surface.get_current_texture() {
            Acquired::Success(t) | Acquired::Suboptimal(t) => t,
            Acquired::Outdated | Acquired::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                return false;
            }
            _ => return false,
        };
        let view = frame.texture.create_view(&Default::default());
        self.draw(&view, (self.config.width, self.config.height));
        self.gpu.queue.present(frame);
        true
    }

    /// Like `frame` but drawn offscreen, for tests in a hidden window.
    pub fn frame_offscreen(&mut self, now: f64) {
        if let Err(e) = self.demo.step(&self.files, now) {
            self.error = Some(e.to_string());
        }
        let (w, h) = (self.config.width, self.config.height);
        let t = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        self.draw(&t.create_view(&Default::default()), (w, h));
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    }

    fn draw(&mut self, view: &wgpu::TextureView, size: (u32, u32)) {
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        if let Err(e) = self.demo.draw(&self.gpu, &self.files, &mut enc, view, size) {
            self.error = Some(e.to_string());
        }
        self.gpu.queue.submit([enc.finish()]);
    }
}

/// Milliseconds of the wall clock, for seeding.
fn clock_ms() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() as u64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        t.map_or(0, |d| d.as_millis() as u64)
    }
}
