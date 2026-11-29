use std::collections::HashMap;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cascades::data::Files;
use cascades::{Error, Player};
use rodio::buffer::SamplesBuffer;
use rodio::{MixerDeviceSink, Source};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

#[derive(Default)]
struct Options {
    path: Option<PathBuf>,
    /// Run this many seconds in a hidden window, report, and quit.
    smoke: Option<f64>,
}

fn options() -> Result<Options, Error> {
    let mut o = Options::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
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

/// Remembers the chosen folder so the dialog appears at most once.
fn remembered() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        var("APPDATA")?
    } else {
        var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?
    };
    Some(base.join("cascades").join("data-path.txt"))
}

/// Finds the demo: argument, `CASCADES_DATA`, `data` beside or above the program, the
/// last choice, then a dialog.
fn find(o: &Options) -> Result<Option<Files>, Error> {
    let given = o
        .path
        .clone()
        .or_else(|| std::env::var_os("CASCADES_DATA").map(Into::into));
    if let Some(p) = given {
        return Files::from_path(&p).map(Some);
    }
    let exe = std::env::current_exe().ok();
    let above = exe.iter().flat_map(|e| e.ancestors().skip(1).take(6));
    let mut near = std::iter::once(Path::new(".")).chain(above);
    if let Some(files) = near.find_map(|d| Files::from_path(&d.join("data")).ok()) {
        return Ok(Some(files));
    }
    let saved = remembered();
    let last = saved.as_ref().and_then(|s| std::fs::read_to_string(s).ok());
    if let Some(files) = last.and_then(|p| Files::from_path(Path::new(&p)).ok()) {
        return Ok(Some(files));
    }
    if o.smoke.is_some() {
        return Ok(None);
    }
    let dialog = rfd::FileDialog::new().set_title("Choose the unpacked Cascades folder");
    let Some(picked) = dialog.pick_folder() else {
        return Ok(None);
    };
    let files = Files::from_path(&picked)?;
    if let Some(s) = saved {
        let _ = s.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(s, picked.to_string_lossy().as_bytes());
    }
    Ok(Some(files))
}

pub fn run() -> Result<(), Error> {
    let options = options()?;
    let Some(files) = find(&options)? else {
        return match options.smoke {
            Some(_) => Err("demo data not found".into()),
            None => Ok(()),
        };
    };
    let mut app = Shell {
        // Tests are silent.
        sound: match options.smoke {
            None => Sound::new(),
            Some(_) => None,
        },
        files: Some(files),
        options,
        frames: (0, 0),
        window: None,
        player: None,
        start: Instant::now(),
        cursor: PhysicalPosition::default(),
        buttons: 0,
        modifiers: Default::default(),
        left_as: 1,
        error: None,
        quit: false,
    };
    EventLoop::new()?.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

/// PCM in a WAV file.
fn wav(d: &[u8]) -> Option<SamplesBuffer> {
    let int = |o: usize| Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?));
    let (mut at, mut format) = (12, None);
    loop {
        let (name, size) = (d.get(at..at + 4)?, int(at + 4)? as usize);
        let body = at + 8;
        match name {
            b"fmt " => format = Some((int(body)?, int(body + 4)?, int(body + 12)? >> 16)),
            b"data" => {
                let (kind, rate, bits) = format?;
                let end = body.checked_add(size)?.min(d.len());
                let samples: Vec<f32> = match (kind & 0xffff, bits) {
                    (1, 16) => d[body..end]
                        .chunks_exact(2)
                        .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
                        .collect(),
                    (1, 8) => d[body..end]
                        .iter()
                        .map(|b| (f32::from(*b) - 128.0) / 128.0)
                        .collect(),
                    _ => return None,
                };
                let channels = NonZero::new((kind >> 16) as u16)?;
                return Some(SamplesBuffer::new(channels, NonZero::new(rate)?, samples));
            }
            _ => {}
        }
        at = body.checked_add(size)? + size % 2;
    }
}

/// A compressed sound (Ogg Vorbis), decoded whole.
fn decode(d: &[u8]) -> Option<SamplesBuffer> {
    let source = rodio::Decoder::new(std::io::Cursor::new(d.to_vec())).ok()?;
    let (channels, rate) = (source.channels(), source.sample_rate());
    Some(SamplesBuffer::new(
        channels,
        rate,
        source.collect::<Vec<f32>>(),
    ))
}

struct Sound {
    device: MixerDeviceSink,
    playing: HashMap<String, (rodio::Player, f32)>,
    muted: bool,
}

impl Sound {
    fn new() -> Option<Self> {
        // rodio's preferred buffer size is too big for some devices, such as AirPods.
        let mut device = rodio::DeviceSinkBuilder::from_default_device()
            .ok()?
            .with_buffer_size(rodio::cpal::BufferSize::Default)
            .open_sink_or_fallback()
            .ok()?;
        device.log_on_drop(false);
        Some(Self {
            device,
            playing: HashMap::new(),
            muted: false,
        })
    }

    /// Starts a one-shot sound.
    fn once(&mut self, files: &Files, name: &str) {
        let Some(buffer) = files
            .get(name)
            .ok()
            .and_then(|d| wav(d).or_else(|| decode(d)))
        else {
            return eprintln!("cannot play {name}");
        };
        let player = rodio::Player::connect_new(self.device.mixer());
        // addEmitter.wav, the only one-shot, plays at half volume (0x45afa0).
        player.set_volume(if self.muted { 0.0 } else { 0.5 });
        player.append(buffer);
        player.detach();
    }

    /// Keeps each looping sound playing at its volume (FMOD's 0..255 as 0..1).
    fn levels(&mut self, files: &Files, levels: &[(&'static str, f32)]) {
        for (name, v) in levels {
            if !self.playing.contains_key(*name) {
                let Some(buffer) = files.get(name).ok().and_then(decode) else {
                    continue;
                };
                let player = rodio::Player::connect_new(self.device.mixer());
                player.append(buffer.repeat_infinite());
                self.playing.insert(name.to_string(), (player, *v));
            }
            if let Some((p, vol)) = self.playing.get_mut(*name) {
                *vol = *v;
                p.set_volume(if self.muted { 0.0 } else { *v });
            }
        }
    }

    fn mute(&mut self) {
        self.muted = !self.muted;
        for (p, v) in self.playing.values() {
            p.set_volume(if self.muted { 0.0 } else { *v });
        }
    }
}

struct Shell {
    files: Option<Files>,
    sound: Option<Sound>,
    options: Options,
    /// Shown, and drawn offscreen while hidden.
    frames: (u32, u32),
    window: Option<Arc<Window>>,
    player: Option<Player>,
    start: Instant,
    cursor: PhysicalPosition<f64>,
    buttons: u8,
    /// Shift or Alt held: a left press pans or zooms, for one-button pointers.
    modifiers: winit::keyboard::ModifiersState,
    /// The button a left press stands for until it is released.
    left_as: u8,
    error: Option<Error>,
    /// The menu's Quit was chosen.
    quit: bool,
}

impl Shell {
    fn open(&mut self, el: &ActiveEventLoop) -> Result<(), Error> {
        let shown = self.options.smoke.is_none();
        let attrs = Window::default_attributes()
            .with_title("Cascades")
            .with_visible(shown)
            .with_active(shown)
            .with_inner_size(LogicalSize::new(1024, 768));
        let window = Arc::new(el.create_window(attrs)?);
        let size = window.inner_size();
        let instance = wgpu::Instance::default();
        let size = (size.width, size.height);
        let files = self.files.take().ok_or("no files")?;
        let player = Player::new(&instance, window.clone(), size, files);
        let player = pollster::block_on(player)?;
        while !player.ready() {
            std::thread::sleep(Duration::from_millis(5));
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
        let drawn = player.frame(now);
        if let Some(s) = &mut self.sound {
            for name in player.demo.take_sounds() {
                s.once(&player.files, name);
            }
            s.levels(&player.files, &player.demo.sound_levels());
        }
        if let Some(e) = player.error.take() {
            eprintln!("{e}");
        }
        if drawn {
            self.frames.0 += 1;
            return;
        }
        // Hidden window: nothing paces us, so avoid spinning.
        std::thread::sleep(Duration::from_millis(16));
        if self.options.smoke.is_some() {
            player.frame_offscreen(now);
            self.frames.1 += 1;
        }
    }

    fn key(&mut self, el: &ActiveEventLoop, key: &Key, down: bool) {
        let (Some(window), Some(player)) = (&self.window, &mut self.player) else {
            return;
        };
        let name = match key {
            Key::Named(NamedKey::Escape) => return el.exit(),
            Key::Named(NamedKey::F11) => {
                if down {
                    let full = window.fullscreen().is_none();
                    window.set_fullscreen(full.then_some(Fullscreen::Borderless(None)));
                }
                return;
            }
            Key::Named(NamedKey::Space) => " ".to_string(),
            // The same names as in browsers.
            Key::Named(n) => format!("{n:?}"),
            Key::Character(c) => c.to_string(),
            _ => return,
        };
        if !down {
            return;
        }
        if name == "m" {
            if let Some(s) = &mut self.sound {
                s.mute();
            }
            return;
        }
        player.demo.key(&name);
    }

    fn pointer(&mut self) {
        let s = self.window.as_ref().map(|w| w.inner_size());
        let s = s.unwrap_or_default();
        let part = |v: f64, n: u32| v / f64::from(n.max(1));
        let (x, y) = (part(self.cursor.x, s.width), part(self.cursor.y, s.height));
        if let Some(p) = &mut self.player {
            p.demo.pointer(
                x as f32,
                y as f32,
                self.buttons,
                self.modifiers.control_key(),
            );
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

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                if let Some(p) = &mut self.player {
                    p.resize(s.width, s.height);
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                if self.quit {
                    return el.exit();
                }
                let elapsed = self.start.elapsed().as_secs_f64();
                if self.options.smoke.is_some_and(|s| elapsed >= s) {
                    let (shown, hidden) = self.frames;
                    let total = shown + hidden;
                    println!("frames {total} (shown {shown}, offscreen {hidden})");
                    return el.exit();
                }
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state,
                        repeat: false,
                        ..
                    },
                ..
            } => self.key(el, &logical_key, state == ElementState::Pressed),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Left && state == ElementState::Pressed {
                    self.left_as = if self.modifiers.shift_key() {
                        4
                    } else if self.modifiers.alt_key() {
                        2
                    } else {
                        1
                    };
                }
                let bit = match button {
                    MouseButton::Left => self.left_as,
                    MouseButton::Right => 2,
                    MouseButton::Middle => 4,
                    _ => 0,
                };
                match state {
                    ElementState::Pressed => self.buttons |= bit,
                    ElementState::Released => self.buttons &= !bit,
                }
                self.pointer();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = position;
                self.pointer();
            }
            _ => {}
        }
    }
}
