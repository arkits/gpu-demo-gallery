//! Native window: winit + wgpu surface, keyboard input, optional `--shot`.

use crate::app::{Demo, Key};
use crate::scene::DirFs;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key as WKey, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

pub fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
    let want = wgpu::Features::TEXTURE_COMPRESSION_BC
        | wgpu::Features::FLOAT32_FILTERABLE
        | wgpu::Features::DEPTH_CLIP_CONTROL
        | wgpu::Features::DUAL_SOURCE_BLENDING
        | wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER
        | wgpu::Features::POLYGON_MODE_LINE;
    adapter.features() & want
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    demo: Demo,
}

struct App {
    data: std::path::PathBuf,
    gfx: Option<Gfx>,
    last: Instant,
}

fn map_key(k: &WKey) -> Option<Key> {
    Some(match k {
        WKey::Named(NamedKey::ArrowUp) => Key::Up,
        WKey::Named(NamedKey::ArrowDown) => Key::Down,
        WKey::Named(NamedKey::ArrowLeft) => Key::Left,
        WKey::Named(NamedKey::ArrowRight) => Key::Right,
        WKey::Named(NamedKey::Enter) => Key::Enter,
        WKey::Named(NamedKey::Space) => Key::Space,
        WKey::Character(c) => Key::Char(c.chars().next()?.to_ascii_lowercase()),
        _ => return None,
    })
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let window = Arc::new(
            el.create_window(
                Window::default_attributes()
                    .with_title("Supersonic Sled")
                    .with_inner_size(LogicalSize::new(1280, 720)),
            )
            .expect("window"),
        );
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
            required_features: features(&adapter),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("device");
        let caps = surface.get_capabilities(&adapter);
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("surface config");
        // The original presents an sRGB back buffer ("is sRGB" in displayArgs).
        config.format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(config.format);
        config.present_mode = wgpu::PresentMode::AutoVsync;
        let format = config.format;
        surface.configure(&device, &config);
        let fs = DirFs::new(&self.data);
        let demo = Demo::new(&fs, device, queue, format, (config.width, config.height));
        window.request_redraw();
        self.gfx = Some(Gfx {
            window,
            surface,
            config,
            demo,
        });
        self.last = Instant::now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        let Some(g) = self.gfx.as_mut() else { return };
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                g.config.width = s.width.max(1);
                g.config.height = s.height.max(1);
                g.surface.configure(&g.demo.r.device, &g.config);
                g.demo.resize(g.config.width, g.config.height);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.logical_key == WKey::Named(NamedKey::Escape) {
                    el.exit();
                    return;
                }
                if event.logical_key == WKey::Named(NamedKey::F11)
                    && event.state == ElementState::Pressed
                {
                    let fs = if g.window.fullscreen().is_some() {
                        None
                    } else {
                        Some(Fullscreen::Borderless(None))
                    };
                    g.window.set_fullscreen(fs);
                }
                if let Some(k) = map_key(&event.logical_key) {
                    if !event.repeat || event.state == ElementState::Released {
                        g.demo.key(k, event.state == ElementState::Pressed);
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - self.last).as_secs_f64();
                self.last = now;
                match g.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(frame)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                        let view = frame.texture.create_view(&Default::default());
                        g.demo.frame(dt, &view, (g.config.width, g.config.height));
                        g.demo.r.queue.present(frame);
                    }
                    _ => g.surface.configure(&g.demo.r.device, &g.config),
                }
                g.window.request_redraw();
            }
            _ => {}
        }
    }
}

pub fn run(data: std::path::PathBuf) {
    let el = EventLoop::new().expect("event loop");
    let mut app = App {
        data,
        gfx: None,
        last: Instant::now(),
    };
    el.run_app(&mut app).expect("run");
}
