use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Fullscreen, Window, WindowId},
};

use crate::{
    Error,
    render::{Player, Renderer},
    sim::{Sample, Sync},
};

struct App {
    assets: Option<(Vec<u8>, Vec<u8>)>,
    window: Option<Arc<Window>>,
    player: Option<Player>,
    start: Instant,
    next_redraw: Instant,
    refresh: Duration,
    last_title: f64,
    rates: Option<(f32, f32)>,
    cursor: Option<(f64, f64)>,
    dragged: bool,
    error: Option<Error>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let result = (|| -> Result<_, Error> {
            let window = Arc::new(
                event_loop.create_window(
                    Window::default_attributes()
                        .with_title("G-SYNC Pendulum")
                        .with_inner_size(LogicalSize::new(1280.0, 720.0)),
                )?,
            );
            let size = window.inner_size();
            let interval = window
                .current_monitor()
                .and_then(|m| m.refresh_rate_millihertz())
                .filter(|rate| *rate > 0)
                .map_or(1.0 / 60.0, |rate| 1000.0 / f64::from(rate));
            let instance =
                wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let (meshes, textures) = self.assets.take().ok_or("Missing scene assets")?;
            let mut player = pollster::block_on(Player::new(
                &instance,
                window.clone(),
                (size.width.clamp(1, 3840), size.height.clamp(1, 2400)),
                &meshes,
                &textures,
                interval,
            ))?;
            if let Some((low, high)) = self.rates {
                player.renderer.sim.rates(low, high);
            }
            Ok((window, player, Duration::from_secs_f64(interval)))
        })();
        match result {
            Ok((window, player, refresh)) => {
                self.refresh = refresh;
                self.next_redraw = Instant::now();
                self.player = Some(player);
                self.window = Some(window);
                self.start = Instant::now();
            }
            Err(error) => {
                self.error = Some(error);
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
            WindowEvent::Resized(size) if size.width != 0 && size.height != 0 => {
                player.resize(size.width, size.height)
            }
            WindowEvent::RedrawRequested => {
                let now = self.start.elapsed().as_secs_f64();
                player.frame(now);
                if now - self.last_title > 0.35 {
                    let sim = &player.renderer.sim;
                    let mode = match sim.sync {
                        Sync::Off => "No VSync",
                        Sync::Fixed => "VSync",
                        Sync::Variable => "Variable refresh",
                    };
                    window.set_title(&format!(
                        "G-SYNC Pendulum  ·  {mode} simulation  ·  {:.1} fps",
                        sim.fps
                    ));
                    self.last_title = now;
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                match event.logical_key.as_ref() {
                    Key::Named(NamedKey::Escape) if window.fullscreen().is_some() => {
                        window.set_fullscreen(None)
                    }
                    Key::Named(NamedKey::Escape) => event_loop.exit(),
                    Key::Named(NamedKey::F11) => window.set_fullscreen(
                        window
                            .fullscreen()
                            .is_none()
                            .then(|| Fullscreen::Borderless(None)),
                    ),
                    Key::Named(NamedKey::Space) => player.renderer.sim.command("reset"),
                    Key::Character(key) => player.renderer.sim.key(key),
                    _ => {}
                }
                player.renderer.invalidate();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.dragged = state == ElementState::Pressed;
            }
            WindowEvent::Focused(false) => self.dragged = false,
            WindowEvent::CursorMoved { position, .. } => {
                if let Some((x, y)) = self.cursor.replace((position.x, position.y))
                    && self.dragged
                {
                    let scale = window.scale_factor();
                    player.renderer.sim.look(
                        ((position.x - x) / scale) as f32,
                        ((position.y - y) / scale) as f32,
                    );
                    player.renderer.invalidate();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let delta = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y * -45.0,
                    MouseScrollDelta::PixelDelta(pixel) => -pixel.y as f32,
                };
                player.renderer.sim.zoom(delta);
                player.renderer.invalidate();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            let now = Instant::now();
            if now >= self.next_redraw {
                window.request_redraw();
                self.next_redraw += self.refresh;
                if self.next_redraw <= now {
                    self.next_redraw = now + self.refresh;
                }
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_redraw));
        }
    }
}

fn shot(
    out: &Path,
    time: f64,
    keys: &str,
    assets: (Vec<u8>, Vec<u8>),
    size: (u32, u32),
) -> Result<(), Error> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))?;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (width, height) = size;
    let extent = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let mut renderer = Renderer::new(device, queue, format, size, &assets.0, &assets.1)?;
    for key in keys.split(',') {
        renderer.sim.command(key);
    }
    let target = renderer.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Pendulum screenshot"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    renderer.draw(
        &target.create_view(&Default::default()),
        Sample { time, tear: 0.0 },
        true,
    );
    let row = (width * 4).next_multiple_of(256);
    let readback = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Screenshot readback"),
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(height),
            },
        },
        extent,
    );
    renderer.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    readback
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |status| {
            let _ = tx.send(status);
        });
    renderer.device.poll(wgpu::PollType::wait_indefinitely())?;
    rx.recv()??;
    let pixels: Vec<_> = readback
        .slice(..)
        .get_mapped_range()?
        .chunks_exact(row as usize)
        .flat_map(|row| row[..width as usize * 4].iter().copied())
        .collect();
    let mut png = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(out)?),
        width,
        height,
    );
    png.set_color(png::ColorType::Rgba);
    png.write_header()?.write_image_data(&pixels)?;
    Ok(())
}

pub fn run() -> Result<(), Error> {
    let mut args = std::env::args().skip(1);
    let mut data = PathBuf::from("data");
    let mut output = None;
    let mut rates = None;
    let mut time: f64 = 0.0;
    let mut commands = String::new();
    let mut size = (1280, 720);
    while let Some(arg) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| format!("Missing argument after {arg}"))?;
        match arg.as_str() {
            "--data" => data = value.into(),
            "--shot" => output = Some(value),
            "--fps" => {
                let (low, high) = value.split_once(':').ok_or("Use MIN:MAX for --fps")?;
                let range: (f32, f32) = (low.parse()?, high.parse()?);
                if !(20.0..=240.0).contains(&range.0) || !(range.0..=240.0).contains(&range.1) {
                    return Err("--fps needs 20 <= MIN <= MAX <= 240".into());
                }
                rates = Some(range);
            }
            "--seconds" => time = value.parse()?,
            "--commands" => commands = value,
            "--size" => {
                let (w, h) = value.split_once('x').ok_or("Use WIDTHxHEIGHT")?;
                size = (w.parse()?, h.parse()?);
                if !(1..=3840).contains(&size.0) || !(1..=2400).contains(&size.1) {
                    return Err("Screenshot size out of range".into());
                }
            }
            _ => return Err(format!("Unknown argument {arg}").into()),
        }
    }
    if !time.is_finite() || time < 0.0 {
        return Err("Expected nonnegative seconds".into());
    }
    let read = |name: &str| {
        std::fs::read(data.join(name)).map_err(|error| {
            format!(
                "{}: {error}. Run scripts/content.py first.",
                data.join(name).display()
            )
        })
    };
    let assets = (read("meshes.bin")?, read("textures.bin")?);
    if let Some(path) = output {
        return shot(Path::new(&path), time, &commands, assets, size);
    }
    let mut app = App {
        assets: Some(assets),
        window: None,
        player: None,
        start: Instant::now(),
        next_redraw: Instant::now(),
        refresh: Duration::from_secs_f64(1.0 / 60.0),
        last_title: 0.0,
        rates,
        cursor: None,
        dragged: false,
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}
