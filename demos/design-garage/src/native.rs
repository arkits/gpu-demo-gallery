//! Native front end: windowed player and headless screenshots.

use std::path::PathBuf;
use std::time::Instant;

use crate::Error;
use crate::content::{self, Dir, Files};
use crate::model::GpuModel;
use crate::render::{Entry, Tracer};
use crate::sbf::Sbf;
use crate::session::Session;
use crate::shader::Sources;

pub fn sources(files: &dyn Files) -> Result<Sources, Error> {
    let exe = files.read("DesignGarage.exe")?;
    let r = content::resources(&exe)?;
    Sources::parse(
        &r.raygen,
        &[&r.uber, &r.phong, &r.metal, &r.glass, &r.carpaint],
    )
}

pub fn load_model(files: &dyn Files, path: &str) -> Result<GpuModel, Error> {
    let t = Instant::now();
    let bytes = files.read(path)?;
    let model = Sbf::new(&bytes)?.model()?;
    let g = GpuModel::from_sbf(model);
    eprintln!(
        "{path}: {} triangles, {} textures, {:.1}s",
        g.tris.len(),
        g.textures.len(),
        t.elapsed().as_secs_f32()
    );
    Ok(g)
}

pub fn device(
    compatible: Option<&wgpu::Surface>,
) -> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue), Error> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    device_with(instance, compatible)
}

pub fn device_with(
    instance: wgpu::Instance,
    compatible: Option<&wgpu::Surface>,
) -> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue), Error> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: compatible,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))?;
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits {
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffers_per_shader_stage:
                limits.max_storage_buffers_per_shader_stage.min(16),
            ..wgpu::Limits::default()
        },
        ..Default::default()
    }))?;
    Ok((instance, adapter, device, queue))
}

fn data_dir(args: &[String]) -> PathBuf {
    if let Some(i) = args.iter().position(|a| a == "--data") {
        return PathBuf::from(&args[i + 1]);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()));
    for c in [
        PathBuf::from("data"),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data"),
    ]
    .into_iter()
    .chain(exe_dir.map(|d| d.join("data")))
    {
        if c.join("DesignGarage.exe").exists() {
            return c;
        }
    }
    PathBuf::from("data")
}

pub fn run() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().collect();
    let files = Dir::open(&data_dir(&args))?;
    if let Some(i) = args.iter().position(|a| a == "--bake") {
        return bake(
            &files,
            std::path::Path::new(args.get(i + 1).map(String::as_str).unwrap_or("target/bake")),
        );
    }
    if let Some(i) = args.iter().position(|a| a == "--shot") {
        let out = args.get(i + 1).cloned().unwrap_or("shot.png".into());
        let opt = |k: &str| {
            args.iter()
                .position(|a| a == k)
                .and_then(|i| args.get(i + 1))
                .cloned()
        };
        let scene = opt("--scene").unwrap_or("Default.sf".into());
        let iters: u32 = opt("--iterations")
            .and_then(|v| v.parse().ok())
            .unwrap_or(64);
        let entry = if opt("--entry").as_deref() == Some("whitted") {
            Entry::Whitted
        } else {
            Entry::MonteCarlo
        };
        let w: u32 = opt("--width").and_then(|v| v.parse().ok()).unwrap_or(1024);
        let h: u32 = opt("--height").and_then(|v| v.parse().ok()).unwrap_or(768);
        let cam: usize = opt("--camera").and_then(|v| v.parse().ok()).unwrap_or(0);
        return shot(&files, &scene, entry, iters, w, h, cam, &out);
    }
    window::run(files)
}

/// Web content: `base.pack` (scene, style and list files plus the RTFx programs), one baked
/// model per .sbf (`models/<path>.dgm`) and the thumbnails.
pub fn bake(files: &Dir, out: &std::path::Path) -> Result<(), Error> {
    std::fs::create_dir_all(out.join("models"))?;
    let exe = files.read("DesignGarage.exe")?;
    let r = content::resources(&exe)?;
    let mut base: Vec<(String, Vec<u8>)> = vec![
        ("programs/raygen.ptx".into(), r.raygen.into_bytes()),
        ("programs/uber.ptx".into(), r.uber.into_bytes()),
        ("programs/phong.ptx".into(), r.phong.into_bytes()),
        ("programs/metal.ptx".into(), r.metal.into_bytes()),
        ("programs/glass.ptx".into(), r.glass.into_bytes()),
        ("programs/carpaint.ptx".into(), r.carpaint.into_bytes()),
    ];
    let mut paths = files.paths();
    paths.sort();
    for p in &paths {
        let l = p.to_ascii_lowercase();
        if l.ends_with(".sf") || l.ends_with(".mf") || l.ends_with(".xml") {
            base.push((p.clone(), files.read(p)?));
        }
        if l.ends_with(".png") {
            let dst = out.join("thumbs").join(p);
            std::fs::create_dir_all(dst.parent().unwrap())?;
            std::fs::write(dst, files.read(p)?)?;
        }
    }
    std::fs::write(out.join("base.pack"), content::Memory::pack(&base))?;
    // Interface images of the QML UI (Qt resources), numbered in file order.
    std::fs::create_dir_all(out.join("ui"))?;
    let sig = b"\x89PNG\r\n\x1a\n";
    let mut n = 0;
    let mut i = 0;
    while let Some(k) = exe[i..].windows(8).position(|w| w == sig) {
        let s = i + k;
        let Some(e) = exe[s..].windows(4).position(|w| w == b"IEND") else {
            break;
        };
        std::fs::write(
            out.join("ui").join(format!("ui-{n:02}.png")),
            &exe[s..s + e + 8],
        )?;
        n += 1;
        i = s + e + 8;
    }
    for p in &paths {
        if p.to_ascii_lowercase().ends_with(".sbf") && !p.contains("SunSky") {
            let m = load_model(files, p)?;
            let dst = out
                .join("models")
                .join(format!("{}.dgm", p.replace('/', "~")));
            std::fs::write(&dst, m.write())?;
        }
    }
    Ok(())
}

pub fn shot(
    files: &Dir,
    scene: &str,
    entry: Entry,
    iters: u32,
    w: u32,
    h: u32,
    cam: usize,
    out: &str,
) -> Result<(), Error> {
    let src = sources(files)?;
    let (_i, _a, device, queue) = device(None)?;
    let t = Instant::now();
    let tracer = Tracer::new(device, queue, &src, wgpu::TextureFormat::Rgba8Unorm)?;
    eprintln!("pipelines {:.1}s", t.elapsed().as_secs_f32());
    let session = Session::new(&src);
    let files = Dir::open(files.root())?;
    let mut app = crate::app::App::new(
        tracer,
        session,
        Box::new(files),
        Box::new(|f: &dyn Files, p: &str| load_model(f, p).map(std::rc::Rc::new)),
    );
    let idx = app
        .catalog
        .scenes
        .iter()
        .position(|s| s.path.eq_ignore_ascii_case(scene) || s.name.eq_ignore_ascii_case(scene))
        .ok_or("unknown scene")?;
    app.load_scene(idx)?;
    if cam > 0 {
        app.camera_preset(cam, false);
    }
    app.hq = entry == Entry::MonteCarlo;
    let target = app.tracer.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let t = Instant::now();
    for i in 0..iters {
        app.frame(1.0 + i as f64, &view, w, h);
        if i % 8 == 7 {
            let _ = app.tracer.device.poll(wgpu::PollType::wait_indefinitely());
        }
    }
    let tracer = &app.tracer;
    let mut enc = tracer.device.create_command_encoder(&Default::default());
    let bpr = (w * 4).div_ceil(256) * 256;
    let buf = tracer.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (bpr * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    tracer.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = tracer.device.poll(wgpu::PollType::wait_indefinitely());
    eprintln!("{iters} iterations {:.2}s", t.elapsed().as_secs_f32());
    let data = buf.slice(..).get_mapped_range()?;
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        px.extend_from_slice(&data[(y * bpr) as usize..(y * bpr + w * 4) as usize]);
    }
    let f = std::fs::File::create(out)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header()?.write_image_data(&px)?;
    eprintln!("wrote {out}");
    Ok(())
}

mod window {
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Instant;

    use winit::application::ApplicationHandler;
    use winit::dpi::LogicalSize;
    use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, EventLoop};
    use winit::keyboard::{Key, ModifiersState, NamedKey};
    use winit::window::{Fullscreen, Window, WindowId};

    use super::*;
    use crate::app::{App, Pick};
    use crate::camera::Drag;

    struct Win {
        files: Option<Dir>,
        window: Option<Arc<Window>>,
        surface: Option<wgpu::Surface<'static>>,
        config: Option<wgpu::SurfaceConfiguration>,
        app: Option<App>,
        mods: ModifiersState,
        cursor: (f32, f32),
        start: Instant,
        fps_t: Instant,
        frames: u32,
        error: Option<Error>,
    }

    impl Win {
        fn start(&mut self, el: &ActiveEventLoop) -> Result<(), Error> {
            let window = Arc::new(
                el.create_window(
                    Window::default_attributes()
                        .with_title("NVIDIA Design Garage")
                        .with_inner_size(LogicalSize::new(1024, 768)),
                )?,
            );
            let instance =
                wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let surface = instance.create_surface(window.clone())?;
            let (_i, adapter, device, queue) = device_with(instance, Some(&surface))?;
            let caps = surface.get_capabilities(&adapter);
            let format = caps
                .formats
                .iter()
                .copied()
                .find(|f| !f.is_srgb())
                .unwrap_or(caps.formats[0]);
            let size = window.inner_size();
            let mut config = surface
                .get_default_config(&adapter, size.width.max(1), size.height.max(1))
                .ok_or("surface unsupported")?;
            config.format = format;
            config.present_mode = wgpu::PresentMode::AutoVsync;
            surface.configure(&device, &config);
            let files = self.files.take().ok_or("files")?;
            let src = sources(&files)?;
            let tracer = Tracer::new(device, queue, &src, format)?;
            let session = Session::new(&src);
            let mut app = App::new(
                tracer,
                session,
                Box::new(files),
                Box::new(|f: &dyn Files, p: &str| load_model(f, p).map(Rc::new)),
            );
            let first = app
                .catalog
                .scenes
                .iter()
                .position(|s| s.name == "Default")
                .unwrap_or(0);
            app.load_scene(first)?;
            self.window = Some(window);
            self.surface = Some(surface);
            self.config = Some(config);
            self.app = Some(app);
            Ok(())
        }

        fn help() {
            eprintln!(
                "Design Garage controls:\n  left drag orbit, ctrl+left pan, middle/shift+left truck, ctrl+middle roll, wheel dolly (shift fast, ctrl slow)\n  right click set pivot, ctrl+right set focus, alt+right get material\n  1-4 camera presets (ctrl stores), A zoom all, W/S faster/slower, F full screen, space rendering on/off\n  H photorealism (HQ), F2 camera cycle, PageUp/PageDown scenes, V vehicles, E environments, T styles"
            );
        }
    }

    impl ApplicationHandler for Win {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            if self.window.is_none() {
                if let Err(e) = self.start(el) {
                    self.error = Some(e);
                    el.exit();
                }
            }
        }

        fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
            let (Some(window), Some(app), Some(surface), Some(config)) =
                (&self.window, &mut self.app, &self.surface, &mut self.config)
            else {
                return;
            };
            let (w, h) = (config.width as f32, config.height as f32);
            let report = |r: Result<(), Error>| {
                if let Err(e) = r {
                    eprintln!("{e}");
                }
            };
            match event {
                WindowEvent::CloseRequested => el.exit(),
                WindowEvent::Resized(s) => {
                    config.width = s.width.max(1);
                    config.height = s.height.max(1);
                    surface.configure(&app.tracer.device, config);
                    app.restart();
                }
                WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
                WindowEvent::CursorMoved { position, .. } => {
                    self.cursor = (position.x as f32, position.y as f32);
                    app.motion(self.cursor.0, self.cursor.1, w, h);
                }
                WindowEvent::MouseInput { state, button, .. } => {
                    let (x, y) = self.cursor;
                    let (ctrl, alt, shift) = (
                        self.mods.control_key() || self.mods.super_key(),
                        self.mods.alt_key(),
                        self.mods.shift_key(),
                    );
                    if state == ElementState::Released {
                        app.end_drag();
                        return;
                    }
                    if app.pick != Pick::None && button == MouseButton::Left {
                        let mode = app.pick;
                        app.click_pick(x, y, w, h, mode);
                        app.pick = Pick::None;
                        return;
                    }
                    match button {
                        MouseButton::Left if ctrl => app.begin_drag(Drag::Pan, x, y),
                        MouseButton::Left if shift => app.begin_drag(Drag::Truck, x, y),
                        MouseButton::Left => app.begin_drag(Drag::Orbit, x, y),
                        MouseButton::Middle if ctrl => app.begin_drag(Drag::Roll, x, y),
                        MouseButton::Middle => app.begin_drag(Drag::Truck, x, y),
                        MouseButton::Right => {
                            let mode = if ctrl {
                                Pick::Focus
                            } else if alt {
                                Pick::Material
                            } else {
                                Pick::Pivot
                            };
                            app.click_pick(x, y, w, h, mode);
                            if mode == Pick::Material {
                                if let Some(m) = app.selected_material() {
                                    eprintln!(
                                        "material {} ({})",
                                        m.name,
                                        crate::shader::PROGRAMS[m.program]
                                    );
                                }
                            }
                        }
                        _ => {}
                    }
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    let n = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                    };
                    app.wheel(
                        n,
                        self.mods.shift_key(),
                        self.mods.control_key() || self.mods.super_key(),
                    );
                }
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed && !event.repeat =>
                {
                    let ctrl = self.mods.control_key() || self.mods.super_key();
                    match event.logical_key.as_ref() {
                        Key::Character(c) => match c.to_ascii_lowercase().as_str() {
                            k @ ("1" | "2" | "3" | "4") => {
                                app.camera_preset(k.parse::<usize>().unwrap() - 1, ctrl)
                            }
                            "a" => app.zoom_all(w / h),
                            "w" => app.speed(true),
                            "s" => app.speed(false),
                            "h" => app.hq = !app.hq,
                            "f" => window.set_fullscreen(if window.fullscreen().is_none() {
                                Some(Fullscreen::Borderless(None))
                            } else {
                                None
                            }),
                            "v" => {
                                let n = app.catalog.vehicles.len();
                                let i = app.vehicle_index().map(|i| (i + 1) % n).unwrap_or(0);
                                report(app.set_vehicle(i));
                            }
                            "e" => {
                                let n = app.catalog.environments.len();
                                let i = app.environment_index().map(|i| (i + 1) % n).unwrap_or(0);
                                report(app.set_environment(i));
                            }
                            "t" => {
                                if let Some(vi) = app.vehicle_index() {
                                    let styles = app.catalog.vehicles[vi].styles.clone();
                                    if !styles.is_empty() {
                                        let cur = app
                                            .session
                                            .vehicle
                                            .as_ref()
                                            .map(|v| crate::content::norm(&v.mf))
                                            .unwrap_or_default();
                                        let i = styles
                                            .iter()
                                            .position(|s| crate::content::norm(&s.mf) == cur)
                                            .map(|i| (i + 1) % styles.len())
                                            .unwrap_or(0);
                                        report(app.set_style(&styles[i].mf));
                                    }
                                }
                            }
                            _ => {}
                        },
                        Key::Named(NamedKey::Space) => app.rendering = !app.rendering,
                        Key::Named(NamedKey::F1) => Self::help(),
                        Key::Named(NamedKey::F2) => app.start_cycle(!app.cycle),
                        Key::Named(NamedKey::PageDown) | Key::Named(NamedKey::PageUp) => {
                            let n = app.catalog.scenes.len();
                            let cur = app.scene_index.unwrap_or(0);
                            let i = if matches!(
                                event.logical_key.as_ref(),
                                Key::Named(NamedKey::PageDown)
                            ) {
                                (cur + 1) % n
                            } else {
                                (cur + n - 1) % n
                            };
                            report(app.load_scene(i));
                        }
                        _ => {}
                    }
                }
                WindowEvent::RedrawRequested => {
                    let frame = match surface.get_current_texture() {
                        wgpu::CurrentSurfaceTexture::Success(f)
                        | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                        _ => {
                            surface.configure(&app.tracer.device, config);
                            window.request_redraw();
                            return;
                        }
                    };
                    let view = frame.texture.create_view(&Default::default());
                    app.frame(
                        self.start.elapsed().as_secs_f64() * 1000.0,
                        &view,
                        config.width,
                        config.height,
                    );
                    app.tracer.queue.present(frame);
                    self.frames += 1;
                    let dt = self.fps_t.elapsed().as_secs_f32();
                    if dt > 0.5 {
                        let mode = if app.entry == Entry::MonteCarlo {
                            "photorealistic"
                        } else {
                            "interactive"
                        };
                        let scene = app
                            .scene_index
                            .and_then(|i| app.catalog.scenes.get(i))
                            .map(|s| s.name.clone())
                            .unwrap_or_default();
                        window.set_title(&format!(
                            "NVIDIA Design Garage — {scene} — {mode} — {:.1} fps — {} iterations",
                            self.frames as f32 / dt,
                            app.iteration
                        ));
                        self.frames = 0;
                        self.fps_t = Instant::now();
                    }
                    window.request_redraw();
                }
                _ => {}
            }
        }
    }

    pub fn run(files: Dir) -> Result<(), Error> {
        let el = EventLoop::new()?;
        let mut win = Win {
            files: Some(files),
            window: None,
            surface: None,
            config: None,
            app: None,
            mods: ModifiersState::empty(),
            cursor: (0.0, 0.0),
            start: Instant::now(),
            fps_t: Instant::now(),
            frames: 0,
            error: None,
        };
        Win::help();
        el.run_app(&mut win)?;
        if let Some(e) = win.error {
            return Err(e);
        }
        Ok(())
    }
}
