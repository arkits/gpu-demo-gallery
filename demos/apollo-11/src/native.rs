//! Native window: winit + wgpu surface.

use crate::app::Demo;
use crate::gpu::Gpu;
use crate::ue::{Assets, PakFile};
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key as WKey, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

/// The level's sounds playing on the default output (rodio).
struct Audio {
    _stream: rodio::OutputStream,
    sinks: Vec<rodio::Sink>,
}

impl Audio {
    fn start(sounds: &[Vec<u8>]) -> Option<Audio> {
        let stream = rodio::OutputStreamBuilder::open_default_stream().ok()?;
        let mut sinks = Vec::new();
        for s in sounds {
            let Ok(d) = rodio::Decoder::new(std::io::Cursor::new(s.clone())) else { continue };
            let sink = rodio::Sink::connect_new(stream.mixer());
            sink.append(d);
            sinks.push(sink);
        }
        Some(Audio { _stream: stream, sinks })
    }
    fn pause(&self, paused: bool) {
        for s in &self.sinks {
            if paused { s.pause() } else { s.play() }
        }
    }
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    demo: Demo,
    audio: Option<Audio>,
}

struct App {
    data: std::path::PathBuf,
    gfx: Option<Gfx>,
    last: Instant,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let window = Arc::new(el.create_window(Window::default_attributes().with_title("Apollo 11").with_inner_size(LogicalSize::new(1280, 720))).expect("window"));
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window.clone()).expect("surface");
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .expect("adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_features: Gpu::wanted_features(&adapter),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("device");
        let caps = surface.get_capabilities(&adapter);
        let size = window.inner_size();
        let mut config = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)).expect("surface config");
        // UE4's back buffer is B8G8R8A8 (not sRGB): the tonemapper writes gamma.
        config.format = caps.formats.iter().copied().find(|f| !f.is_srgb()).unwrap_or(config.format);
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&device, &config);
        let pak = PakFile::open(&self.data.join("Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).expect("pak");
        let shadow_res = std::env::var("APOLLO_SHADOW_RES").ok().and_then(|s| s.parse().ok()).unwrap_or(9000u32.min(device.limits().max_texture_dimension_2d));
        let demo = Demo::new(Assets::new(Box::new(pak)), Gpu::from_device(device, queue), (config.width, config.height), shadow_res).expect("demo");
        window.request_redraw();
        let audio = if std::env::args().any(|a| a == "--mute") { None } else { Audio::start(&demo.sounds) };
        self.gfx = Some(Gfx { window, surface, config, demo, audio });
        self.last = Instant::now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        let Some(g) = self.gfx.as_mut() else { return };
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                g.config.width = s.width.max(1);
                g.config.height = s.height.max(1);
                g.surface.configure(&g.demo.frame.r.gpu.device, &g.config);
                g.demo.resize(g.config.width, g.config.height);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => match &event.logical_key {
                WKey::Named(NamedKey::F11) => {
                    let fs = if g.window.fullscreen().is_some() { None } else { Some(Fullscreen::Borderless(None)) };
                    g.window.set_fullscreen(fs);
                }
                WKey::Named(NamedKey::Space) => {
                    g.demo.paused = !g.demo.paused;
                    if let Some(a) = &g.audio {
                        a.pause(g.demo.paused);
                    }
                }
                WKey::Character(c) if c == "q" => el.exit(),
                _ => {}
            },
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last).as_secs_f32().min(0.1);
                self.last = now;
                g.demo.tick(dt);
                let frame = match g.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    _ => {
                        g.surface.configure(&g.demo.frame.r.gpu.device, &g.config);
                        g.window.request_redraw();
                        return;
                    }
                };
                let view = frame.texture.create_view(&Default::default());
                g.demo.render(&view, g.config.format);
                g.demo.frame.r.gpu.queue.present(frame);
                g.window.request_redraw();
            }
            _ => {}
        }
    }
}

pub fn run(data: std::path::PathBuf) {
    let el = EventLoop::new().expect("event loop");
    let mut app = App { data, gfx: None, last: Instant::now() };
    el.run_app(&mut app).expect("run");
}
