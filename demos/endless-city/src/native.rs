use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{DeviceEvent, ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{Key, NamedKey},
    window::{CursorGrabMode, Fullscreen, Window, WindowId},
};

use crate::{
    Error,
    assets::{AUDIO, Assets},
    render::{Player, Renderer},
    simulation::Navigation,
};

struct Sound {
    _output: OutputStream,
    tracks: Vec<Sink>,
}

impl Sound {
    fn open(path: &Path) -> Result<Self, Error> {
        let output = OutputStreamBuilder::open_default_stream()?;
        let mut tracks = Vec::new();
        for name in AUDIO {
            let sound = Sink::connect_new(output.mixer());
            sound.set_volume(0.0);
            sound.append(
                Decoder::try_from(std::fs::File::open(path.join(name))?)?.repeat_infinite(),
            );
            tracks.push(sound);
        }
        Ok(Self {
            _output: output,
            tracks,
        })
    }

    fn levels(&self, levels: [f32; 5]) {
        for (track, level) in self.tracks.iter().zip(levels) {
            track.set_volume(level);
        }
    }

    fn toggle(&self) {
        let pause = self.tracks.iter().any(|track| !track.is_paused());
        for track in &self.tracks {
            if pause {
                track.pause();
            } else {
                track.play();
            }
        }
    }
}

struct App {
    window: Option<Arc<Window>>,
    player: Option<Player>,
    sound: Option<Sound>,
    assets: Option<Assets>,
    data: PathBuf,
    start: Instant,
    pointer_grab: bool,
    sound_enabled: bool,
    failure: Option<Error>,
}

impl App {
    fn start(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Error> {
        let window = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title("Endless City")
                    .with_inner_size(LogicalSize::new(1280, 720)),
            )?,
        );
        let size = window.inner_size();
        let instance = wgpu::Instance::default();
        let assets = self.assets.take().ok_or("City content already consumed")?;
        self.player = Some(pollster::block_on(Player::new(
            &instance,
            window.clone(),
            (size.width.max(1), size.height.max(1)),
            assets,
        ))?);
        if let Some(player) = &mut self.player {
            player.renderer.ui_scale = window.scale_factor() as f32;
        }
        if self.sound_enabled {
            self.sound = match Sound::open(&self.data) {
                Ok(sound) => Some(sound),
                Err(e) => {
                    eprintln!("Audio unavailable: {e}");
                    None
                }
            };
        }
        window.request_redraw();
        self.window = Some(window);
        self.start = Instant::now();
        Ok(())
    }

    fn capture(&mut self, capture: bool) {
        let Some(window) = &self.window else { return };
        let lock = if capture {
            window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            window.set_cursor_grab(CursorGrabMode::None)
        };
        self.pointer_grab = capture && lock.is_ok();
        window.set_cursor_visible(!self.pointer_grab);
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            if let Err(e) = self.start(event_loop) {
                self.failure = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let (Some(window), Some(player)) = (&self.window, &mut self.player) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                player.renderer.ui_scale = window.scale_factor() as f32;
                player.resize(size.width, size.height);
            }
            WindowEvent::Focused(false) => {
                player.renderer.sim.release_all();
                self.capture(false);
            }
            WindowEvent::RedrawRequested => {
                player.frame(self.start.elapsed().as_secs_f64());
                if let Some(sound) = &self.sound {
                    sound.levels(player.renderer.audio_levels());
                }
                window.request_redraw();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                let navigation = player.renderer.sim.navigation;
                if navigation == Navigation::Orbit {
                    self.capture(state == ElementState::Pressed);
                } else if navigation == Navigation::Flight && state == ElementState::Pressed {
                    self.capture(true);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * 60.0,
                    MouseScrollDelta::PixelDelta(position) => -position.y as f32,
                };
                player.renderer.sim.zoom(scroll);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                let key = match event.logical_key.as_ref() {
                    Key::Character(key) => key,
                    Key::Named(NamedKey::F1) => "F1",
                    Key::Named(NamedKey::F2) => "F2",
                    Key::Named(NamedKey::F3) => "F3",
                    Key::Named(NamedKey::F11) if down && !event.repeat => {
                        window.set_fullscreen(if window.fullscreen().is_none() {
                            Some(Fullscreen::Borderless(None))
                        } else {
                            None
                        });
                        return;
                    }
                    Key::Named(NamedKey::Escape) => {
                        self.capture(false);
                        return;
                    }
                    Key::Named(NamedKey::Space) => " ",
                    Key::Named(NamedKey::Shift) => "Shift",
                    Key::Named(NamedKey::ArrowUp) => "ArrowUp",
                    Key::Named(NamedKey::ArrowDown) => "ArrowDown",
                    Key::Named(NamedKey::ArrowLeft) => "ArrowLeft",
                    Key::Named(NamedKey::ArrowRight) => "ArrowRight",
                    _ => return,
                };
                player.renderer.sim.key(key, down);
                if down && !event.repeat {
                    if key.eq_ignore_ascii_case("m") {
                        if let Some(sound) = &self.sound {
                            sound.toggle();
                        }
                    } else if key == "F1" || key == "F3" {
                        self.capture(false);
                    }
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: winit::event::DeviceId, event: DeviceEvent) {
        if self.pointer_grab
            && let DeviceEvent::MouseMotion { delta: (x, y) } = event
            && let Some(player) = &mut self.player
        {
            let size = self.window.as_ref().map(|w| w.inner_size());
            let (w, h) = size.map_or((1280.0, 720.0), |s| {
                (s.width.max(1) as f32, s.height.max(1) as f32)
            });
            player.renderer.sim.look(x as f32 / w, y as f32 / h);
        }
    }
}

fn capture(assets: Assets, out: &Path, seconds: f32, keys: &str) -> Result<(), Error> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let (device, queue) = pollster::block_on(crate::render::device(&adapter))?;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (w, h) = (1280u32, 720u32);
    let mut renderer = Renderer::new(device, queue, assets, format, (w, h))?;
    for key in keys.split(',').filter(|key| !key.is_empty()) {
        renderer.sim.key(key, true);
        renderer.sim.key(key, false);
    }
    let frames = (seconds * 60.0).round() as u32;
    for frame in 0..frames {
        renderer.sim.step(f64::from(frame) / 60.0);
        if frame + 1 < frames {
            renderer.advance();
        }
    }
    let extent = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    let target = renderer.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Gallery frame"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    // Draw the frame before the captured one so motion blur sees the last pose.
    if frames > 0 {
        renderer.render(&view, None);
    }
    renderer.sim.step(f64::from(frames) / 60.0);
    renderer.render(&view, None);
    let row = (w * 4).next_multiple_of(256);
    let readback = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Image readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut commands = renderer.device.create_command_encoder(&Default::default());
    commands.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        extent,
    );
    renderer.queue.submit([commands.finish()]);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    readback
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |status| {
            let _ = tx.send(status);
        });
    renderer.device.poll(wgpu::PollType::wait_indefinitely())?;
    rx.recv()??;
    let data = readback.slice(..).get_mapped_range()?;
    let image: Vec<u8> = data
        .chunks_exact(row as usize)
        .flat_map(|row| row[..w as usize * 4].iter().copied())
        .collect();
    let file = std::fs::File::create(out)?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(&image)?;
    Ok(())
}

pub fn run() -> Result<(), Error> {
    let mut args = std::env::args_os().skip(1);
    let mut data = PathBuf::from("data");
    let mut shot = None;
    let mut seconds = 0.0f32;
    let mut keys = String::new();
    let mut sound_enabled = true;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--data") => data = args.next().ok_or("--data requires a directory")?.into(),
            Some("--shot") => {
                shot = Some(PathBuf::from(
                    args.next().ok_or("--shot requires an output PNG")?,
                ))
            }
            Some("--seconds") => {
                seconds = args
                    .next()
                    .ok_or("--seconds requires a time")?
                    .to_string_lossy()
                    .parse()?
            }
            Some("--keys") => {
                keys = args
                    .next()
                    .ok_or("--keys requires comma-separated keys")?
                    .to_string_lossy()
                    .into_owned()
            }
            Some("--mute") => sound_enabled = false,
            Some("--help") => {
                println!(
                    "endless-city [--data DIR] [--mute] [--shot OUT.png --seconds SECONDS --keys 2,6]"
                );
                return Ok(());
            }
            _ => return Err(format!("Unknown argument {}", arg.to_string_lossy()).into()),
        }
    }
    if !(0.0..=3600.0).contains(&seconds) {
        return Err("--seconds must be between 0 and 3600".into());
    }
    let assets = Assets::from_dir(&data)?;
    if let Some(out) = shot {
        return capture(assets, &out, seconds, &keys);
    }
    let event_loop = EventLoop::new()?;
    let mut app = App {
        window: None,
        player: None,
        sound: None,
        assets: Some(assets),
        data,
        start: Instant::now(),
        pointer_grab: false,
        sound_enabled,
        failure: None,
    };
    event_loop.run_app(&mut app)?;
    app.failure.map_or(Ok(()), Err)
}
