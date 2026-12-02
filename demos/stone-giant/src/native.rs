//! The native window: winit, wgpu and rodio.

use std::collections::HashMap;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use rodio::{MixerDeviceSink, Source};
use stone_giant::game::Key;
use stone_giant::player::Player;
use stone_giant::res::bundle::Bundles;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

type Error = Box<dyn std::error::Error>;

#[derive(Default)]
struct Options {
    debug: bool,
    path: Option<PathBuf>,
    /// Run this many seconds in a hidden window, report, and quit.
    smoke: Option<f64>,
}

fn options() -> Result<Options, Error> {
    let mut o = Options::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("-debug" | "--debug") => o.debug = true,
            Some("--smoke") => {
                let v = args.next().and_then(|v| v.to_str()?.parse().ok());
                o.smoke = Some(v.ok_or("--smoke needs a number")?);
            }
            Some(f) if f.starts_with("--") => return Err(format!("unknown option {f}").into()),
            _ => o.path = Some(a.into()),
        }
    }
    Ok(o)
}

fn remembered() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        var("APPDATA")?
    } else {
        var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?
    };
    Some(base.join("stone-giant").join("data-path.txt"))
}

/// The installed demo: the folder holding `bundle/`, found up to three levels down.
fn root(p: &Path, depth: usize) -> Option<PathBuf> {
    if p.join("bundle").is_dir() {
        return Some(p.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(p)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|d| d.is_dir())
        .collect();
    dirs.sort();
    dirs.iter().find_map(|d| root(d, depth - 1))
}

fn load(p: &Path) -> Result<Bundles, Error> {
    if p.is_file() {
        // A pack made by scripts/pack.sh, or one part of it.
        return Ok(stone_giant::app::bundles_from_packs(&[std::fs::read(p)?])?);
    }
    let r =
        root(p, 3).ok_or_else(|| format!("{}: no Stone Giant bundle folder there", p.display()))?;
    Ok(stone_giant::app::bundles_from_dir(&r)?)
}

/// Finds the demo: argument, `STONE_GIANT_DATA`, `data` beside or above the
/// program, the last choice, then a dialog.
fn find(o: &Options) -> Result<Option<Bundles>, Error> {
    let given = o
        .path
        .clone()
        .or_else(|| std::env::var_os("STONE_GIANT_DATA").map(Into::into));
    if let Some(p) = given {
        return load(&p).map(Some);
    }
    let exe = std::env::current_exe().ok();
    let above = exe.iter().flat_map(|e| e.ancestors().skip(1).take(6));
    let mut near = std::iter::once(Path::new(".")).chain(above);
    if let Some(b) = near.find_map(|d| load(&d.join("data")).ok()) {
        return Ok(Some(b));
    }
    let saved = remembered();
    let last = saved.as_ref().and_then(|s| std::fs::read_to_string(s).ok());
    if let Some(b) = last.and_then(|p| load(Path::new(&p)).ok()) {
        return Ok(Some(b));
    }
    if o.smoke.is_some() {
        return Ok(None);
    }
    let dialog = rfd::FileDialog::new().set_title("Choose the installed Stone Giant folder");
    let Some(picked) = dialog.pick_folder() else {
        return Ok(None);
    };
    let b = load(&picked)?;
    if let Some(s) = saved {
        let _ = s.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(s, picked.to_string_lossy().as_bytes());
    }
    Ok(Some(b))
}

pub fn run() -> Result<(), Error> {
    let options = options()?;
    let Some(bundles) = find(&options)? else {
        return match options.smoke {
            Some(_) => Err("demo data not found".into()),
            None => Ok(()),
        };
    };
    let mut app = Shell {
        sound: if options.smoke.is_none() {
            Sound::new()
        } else {
            None
        },
        bundles: Some(bundles),
        options,
        frames: 0,
        window: None,
        player: None,
        start: Instant::now(),
        focused: true,
        grabbed: false,
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

/// A voice's samples with live left/right gains, as stereo.
struct Voice {
    pcm: Arc<Vec<f32>>,
    channels: u16,
    rate: u32,
    at: usize,
    looping: bool,
    gains: Arc<[AtomicU32; 2]>,
    /// Right channel of the frame being written, for mono sources.
    pending: Option<f32>,
}

impl Iterator for Voice {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.pending.take() {
            return Some(r);
        }
        if self.at >= self.pcm.len() {
            if !self.looping || self.pcm.is_empty() {
                return None;
            }
            self.at = 0;
        }
        let g = |i: usize| f32::from_bits(self.gains[i].load(Ordering::Relaxed));
        if self.channels == 1 {
            let s = self.pcm[self.at];
            self.at += 1;
            self.pending = Some(s * g(1));
            Some(s * g(0))
        } else {
            let c = self.at % self.channels as usize;
            let s = self.pcm[self.at];
            self.at += 1;
            Some(s * g(c.min(1)))
        }
    }
}

impl Source for Voice {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> NonZero<u16> {
        NonZero::new(if self.channels == 1 { 2 } else { self.channels }).unwrap()
    }
    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(self.rate).unwrap()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Samples, channels and rate.
type Decoded = (Arc<Vec<f32>>, u16, u32);

struct Sound {
    device: MixerDeviceSink,
    decoded: HashMap<String, Option<Decoded>>,
    playing: HashMap<u32, (rodio::Player, Arc<[AtomicU32; 2]>)>,
    muted: bool,
}

impl Sound {
    fn new() -> Option<Self> {
        let mut device = rodio::DeviceSinkBuilder::from_default_device()
            .ok()?
            .with_buffer_size(rodio::cpal::BufferSize::Default)
            .open_sink_or_fallback()
            .ok()?;
        device.log_on_drop(false);
        Some(Sound {
            device,
            decoded: HashMap::new(),
            playing: HashMap::new(),
            muted: false,
        })
    }

    fn update(&mut self, p: &mut Player) {
        for id in p.take_stopped() {
            if let Some((pl, _)) = self.playing.remove(&id) {
                pl.stop();
            }
        }
        for v in p.take_started() {
            let d = self.decoded.entry(v.name.clone()).or_insert_with(|| {
                let pcm = p.sound(&v.name).and_then(stone_giant::audio::decode)?;
                Some((Arc::new(pcm.samples), pcm.channels, pcm.rate))
            });
            let Some((pcm, channels, rate)) = d.clone() else {
                eprintln!("cannot play {}", v.name);
                continue;
            };
            let gains = Arc::new([
                AtomicU32::new(1f32.to_bits()),
                AtomicU32::new(1f32.to_bits()),
            ]);
            let player = rodio::Player::connect_new(self.device.mixer());
            player.set_volume(if self.muted { 0.0 } else { 1.0 });
            player.append(Voice {
                pcm,
                channels,
                rate,
                at: 0,
                looping: v.looping,
                gains: gains.clone(),
                pending: None,
            });
            self.playing.insert(v.id, (player, gains));
        }
        for v in &p.voices {
            if let (Some(g), Some((_, gains))) = (p.gains(v), self.playing.get(&v.id)) {
                gains[0].store(g[0].to_bits(), Ordering::Relaxed);
                gains[1].store(g[1].to_bits(), Ordering::Relaxed);
            }
        }
    }

    fn mute(&mut self) {
        self.muted = !self.muted;
        for (p, _) in self.playing.values() {
            p.set_volume(if self.muted { 0.0 } else { 1.0 });
        }
    }
}

struct Shell {
    bundles: Option<Bundles>,
    sound: Option<Sound>,
    options: Options,
    frames: u32,
    window: Option<Arc<Window>>,
    player: Option<Player>,
    start: Instant,
    focused: bool,
    grabbed: bool,
    error: Option<Error>,
}

fn key(code: KeyCode) -> Option<Key> {
    Some(match code {
        KeyCode::KeyW => Key::W,
        KeyCode::KeyA => Key::A,
        KeyCode::KeyS => Key::S,
        KeyCode::KeyD => Key::D,
        KeyCode::KeyQ => Key::Q,
        KeyCode::KeyE => Key::E,
        KeyCode::Space => Key::Space,
        KeyCode::Enter | KeyCode::NumpadEnter => Key::Enter,
        KeyCode::F1 => Key::F1,
        KeyCode::F2 => Key::F2,
        KeyCode::F3 => Key::F3,
        KeyCode::F4 => Key::F4,
        KeyCode::KeyP => Key::P,
        KeyCode::KeyO => Key::O,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        _ => return None,
    })
}

impl Shell {
    fn open(&mut self, el: &ActiveEventLoop) -> Result<(), Error> {
        let shown = self.options.smoke.is_none();
        let attrs = Window::default_attributes()
            .with_title("Stone Giant")
            .with_visible(shown)
            .with_active(shown)
            .with_inner_size(LogicalSize::new(1280, 720));
        let window = Arc::new(el.create_window(attrs)?);
        let size = window.inner_size();
        let instance = wgpu::Instance::default();
        let bundles = self.bundles.take().ok_or("no data")?;
        let target = if shown {
            Some(wgpu::SurfaceTarget::from(window.clone()))
        } else {
            None
        };
        let mut player = pollster::block_on(Player::create(
            &instance,
            target,
            (size.width, size.height),
            bundles,
        ))?;
        player.game.debug = self.options.debug;
        if !shown {
            // A hidden window cannot present: draw into a texture of its size.
            player.resize(size.width, size.height);
        }
        self.player = Some(player);
        if shown {
            window.focus_window();
        }
        self.start = Instant::now();
        window.request_redraw();
        self.window = Some(window);
        Ok(())
    }

    fn redraw(&mut self) {
        let Some(player) = &mut self.player else {
            return;
        };
        let now = self.start.elapsed().as_secs_f64();
        if self.options.smoke.is_some() {
            let [w, h] = player.size();
            let tex = player.gpu.device.create_texture(&wgpu::TextureDescriptor {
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
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            player.step(1.0 / 60.0, &tex.create_view(&Default::default()));
            player.take_started();
            player.take_stopped();
        } else {
            player.frame(now);
        }
        self.frames += 1;
        if let Some(s) = &mut self.sound {
            s.update(player);
        }
        // Keep the pointer in the window while the camera follows the mouse.
        let want = self.focused && player.game.mouse_focus && self.options.smoke.is_none();
        if want != self.grabbed
            && let Some(w) = &self.window
        {
            self.grabbed = want;
            if want {
                let _ = w
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined));
            } else {
                let _ = w.set_cursor_grab(CursorGrabMode::None);
            }
            w.set_cursor_visible(!want);
        }
    }
}

impl ApplicationHandler for Shell {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_none()
            && let Err(e) = self.open(el)
        {
            self.error = Some(e);
            el.exit();
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (DeviceEvent::MouseMotion { delta }, Some(p)) = (event, &mut self.player)
            && self.focused
        {
            p.input.mouse += glam::Vec2::new(delta.0 as f32, delta.1 as f32);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Focused(f) => {
                self.focused = f;
                if let Some(p) = &mut self.player
                    && !f
                {
                    p.input.held.clear();
                }
            }
            WindowEvent::Resized(s) => {
                if let Some(p) = &mut self.player {
                    p.resize(s.width, s.height);
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                let elapsed = self.start.elapsed().as_secs_f64();
                if self.options.smoke.is_some_and(|s| elapsed >= s) {
                    let state = self
                        .player
                        .as_ref()
                        .map(|p| format!("{:?}", p.game.state))
                        .unwrap_or_default();
                    println!("frames {} state {state}", self.frames);
                    return el.exit();
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(p) = &mut self.player {
                    p.input.wheel += match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(d) => d.y as f32 / 120.0,
                    };
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state,
                        repeat,
                        ..
                    },
                ..
            } => {
                let down = state == ElementState::Pressed;
                match code {
                    KeyCode::Escape => return el.exit(),
                    KeyCode::F11 if down && !repeat => {
                        if let Some(w) = &self.window {
                            let full = w.fullscreen().is_none();
                            w.set_fullscreen(full.then_some(Fullscreen::Borderless(None)));
                        }
                        return;
                    }
                    KeyCode::KeyM if down && !repeat => {
                        if let Some(s) = &mut self.sound {
                            s.mute();
                        }
                        return;
                    }
                    _ => {}
                }
                let (Some(k), Some(p)) = (key(code), &mut self.player) else {
                    return;
                };
                if down {
                    if !repeat {
                        p.input.pressed.insert(k);
                    }
                    p.input.held.insert(k);
                } else {
                    p.input.held.remove(&k);
                }
            }
            _ => {}
        }
    }
}
