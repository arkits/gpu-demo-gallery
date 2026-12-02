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

/// rodio playback of `Demo::audio`: a sink per loop, a fresh sink per one-shot.
struct Sound {
    _out: rodio::OutputStream,
    loops: Vec<Option<rodio::Sink>>,
    shots: Vec<rodio::Sink>,
}

impl Sound {
    fn open(demo: &Demo) -> Option<Sound> {
        use rodio::Source;
        let out = rodio::OutputStreamBuilder::open_default_stream().ok()?;
        let mut loops = Vec::new();
        for (i, d) in crate::audio::SOUNDS.iter().enumerate() {
            let sink = match (&demo.sounds[i], d.looped) {
                (Some(bytes), true) => {
                    let src = rodio::Decoder::new(std::io::Cursor::new(bytes.clone())).ok()?;
                    let sink = rodio::Sink::connect_new(out.mixer());
                    sink.set_volume(0.0);
                    sink.append(src.repeat_infinite());
                    Some(sink)
                }
                _ => None,
            };
            loops.push(sink);
        }
        Some(Sound {
            _out: out,
            loops,
            shots: Vec::new(),
        })
    }

    fn apply(&mut self, demo: &Demo) {
        let o = &demo.audio.out;
        for (i, s) in self.loops.iter().enumerate() {
            if let Some(s) = s {
                s.set_volume(o.gain[i]);
                s.set_speed(o.rate[i]);
            }
        }
        self.shots.retain(|s| !s.empty());
        for &(i, g) in &o.start {
            if let Some(bytes) = &demo.sounds[i] {
                if let Ok(src) = rodio::Decoder::new(std::io::Cursor::new(bytes.clone())) {
                    let sink = rodio::Sink::connect_new(self._out.mixer());
                    sink.set_volume(g);
                    sink.append(src);
                    self.shots.push(sink);
                }
            }
        }
    }
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    demo: Demo,
    sound: Option<Sound>,
    cursor: (f32, f32),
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
        let sound = Sound::open(&demo);
        self.gfx = Some(Gfx {
            window,
            surface,
            config,
            demo,
            sound,
            cursor: (0.0, 0.0),
        });
        self.last = Instant::now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        let Some(g) = self.gfx.as_mut() else { return };
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Focused(false) => g.demo.release_input(),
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
            WindowEvent::CursorMoved { position, .. } => {
                g.cursor = (position.x as f32, position.y as f32);
            }
            WindowEvent::MouseInput {
                state,
                button: winit::event::MouseButton::Left,
                ..
            } => {
                let size = (g.config.width, g.config.height);
                let p = glam::Vec3::new(g.cursor.0, g.cursor.1, 0.0);
                g.demo.click(p, state == ElementState::Pressed, size);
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
                        if let Some(s) = &mut g.sound {
                            s.apply(&g.demo);
                        }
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
