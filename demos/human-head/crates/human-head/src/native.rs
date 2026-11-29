//! The native window (winit) and sound (rodio). The demo folder is the argument, the
//! HUMAN_HEAD_DATA variable, `data/` next to the program, or picked once and remembered.
//! `--smoke SECONDS` runs hidden for that long and prints the frame count.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use human_head::player::Player;
use human_head::{Error, Files};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

struct Options {
    path: Option<PathBuf>,
    smoke: Option<f64>,
}

fn options() -> Result<Options, Error> {
    let mut o = Options {
        path: None,
        smoke: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--smoke" {
            o.smoke = Some(it.next().ok_or("--smoke needs seconds")?.parse()?);
        } else {
            o.path = Some(a.into());
        }
    }
    Ok(o)
}

fn is_demo(p: &Path) -> bool {
    p.join("models/skin1.nmb").is_file() && p.join("asm/index.json").is_file()
}

fn load(p: &Path) -> Result<Files, Error> {
    if p.is_file() {
        return Files::open(&std::fs::read(p)?);
    }
    if !is_demo(p) {
        return Err(format!(
            "{} is not the Human Head folder (with asm/ from tools/hh_compile.py)",
            p.display()
        )
        .into());
    }
    Files::from_dir(p)
}

fn remembered() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("APPDATA"))?;
    Some(PathBuf::from(home).join(".config/human-head-port/folder"))
}

fn find(o: &Options) -> Result<Option<Files>, Error> {
    if let Some(p) = o
        .path
        .clone()
        .or_else(|| std::env::var_os("HUMAN_HEAD_DATA").map(Into::into))
    {
        return load(&p).map(Some);
    }
    let exe = std::env::current_exe().ok();
    let mut near = vec![PathBuf::from(".")];
    near.extend(
        exe.iter()
            .flat_map(|e| e.ancestors().skip(1).take(6))
            .map(Path::to_path_buf),
    );
    for d in near {
        for p in [d.join("data"), d] {
            if is_demo(&p) {
                return load(&p).map(Some);
            }
        }
    }
    let saved = remembered();
    if let Some(f) = saved
        .as_ref()
        .and_then(|s| std::fs::read_to_string(s).ok())
        .and_then(|p| load(Path::new(&p)).ok())
    {
        return Ok(Some(f));
    }
    if o.smoke.is_some() {
        return Ok(None);
    }
    let Some(picked) = rfd::FileDialog::new()
        .set_title("Choose the Human Head demo folder")
        .pick_folder()
    else {
        return Ok(None);
    };
    let files = load(&picked)?;
    if let Some(s) = saved {
        let _ = s.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(s, picked.to_string_lossy().as_bytes());
    }
    Ok(Some(files))
}

/// background.mp3, looped at full volume (`0x45a6b0(.., 1, 1.0)`).
struct Sound {
    _sink: rodio::MixerDeviceSink,
    player: rodio::Player,
    muted: bool,
}

impl Sound {
    fn new(mp3: Vec<u8>) -> Option<Sound> {
        let mut sink = rodio::DeviceSinkBuilder::from_default_device()
            .ok()?
            .open_sink_or_fallback()
            .ok()?;
        sink.log_on_drop(false);
        let player = rodio::Player::connect_new(sink.mixer());
        let src = rodio::Decoder::new_looped(std::io::Cursor::new(mp3)).ok()?;
        player.append(src);
        Some(Sound {
            _sink: sink,
            player,
            muted: false,
        })
    }

    fn mute(&mut self) {
        self.muted = !self.muted;
        self.player.set_volume(if self.muted { 0.0 } else { 1.0 });
    }
}

struct Shell {
    files: Files,
    options: Options,
    sound: Option<Sound>,
    window: Option<Arc<Window>>,
    player: Option<Player>,
    start: Instant,
    cursor: PhysicalPosition<f64>,
    frames: u32,
    error: Option<Error>,
}

pub fn run() -> Result<(), Error> {
    let options = options()?;
    let Some(files) = find(&options)? else {
        return match options.smoke {
            Some(_) => Err("demo data not found".into()),
            None => Ok(()),
        };
    };
    let sound = if options.smoke.is_none() {
        files.read("audio/background.mp3").and_then(Sound::new)
    } else {
        None
    };
    let mut shell = Shell {
        files,
        options,
        sound,
        window: None,
        player: None,
        start: Instant::now(),
        cursor: PhysicalPosition::default(),
        frames: 0,
        error: None,
    };
    EventLoop::new()?.run_app(&mut shell)?;
    shell.error.map_or(Ok(()), Err)
}

impl Shell {
    fn open(&mut self, el: &ActiveEventLoop) -> Result<(), Error> {
        let shown = self.options.smoke.is_none();
        let attrs = Window::default_attributes()
            .with_title(human_head::TITLE)
            .with_visible(shown)
            .with_active(shown)
            .with_inner_size(LogicalSize::new(1280, 800));
        let window = Arc::new(el.create_window(attrs)?);
        let size = window.inner_size();
        let instance = wgpu::Instance::default();
        let player = pollster::block_on(Player::new(
            &instance,
            window.clone(),
            (size.width, size.height),
            window.scale_factor() as f32,
            &self.files,
            &mut |_| {},
        ))?;
        self.player = Some(player);
        self.files = Files::default();
        self.start = Instant::now();
        window.request_redraw();
        self.window = Some(window);
        Ok(())
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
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
        let now = self.now();
        let (Some(window), Some(player)) = (self.window.clone(), self.player.as_mut()) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => {
                player.resize(s.width, s.height, window.scale_factor() as f32)
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let s = window.inner_size();
                player.resize(s.width, s.height, scale_factor as f32);
            }
            WindowEvent::RedrawRequested => {
                if !player.frame(now) {
                    let _ = player
                        .app
                        .renderer
                        .device
                        .poll(wgpu::PollType::wait_indefinitely());
                    std::thread::sleep(Duration::from_millis(1));
                }
                self.frames += 1;
                if player.quit {
                    return el.exit();
                }
                if let Some(s) = self.options.smoke
                    && now >= s
                {
                    println!("frames {}", self.frames);
                    return el.exit();
                }
                window.request_redraw();
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Pressed,
                        repeat,
                        ..
                    },
                ..
            } => match logical_key {
                Key::Named(NamedKey::Escape) => el.exit(),
                Key::Named(NamedKey::F1) if !repeat => player.help_key(),
                Key::Named(NamedKey::Enter | NamedKey::F11) if !repeat => {
                    let full = window.fullscreen().is_none();
                    window.set_fullscreen(full.then_some(Fullscreen::Borderless(None)));
                }
                Key::Character(c) if c.as_str() == "m" || c.as_str() == "M" => {
                    if !repeat && let Some(s) = &mut self.sound {
                        s.mute();
                    }
                }
                Key::Character(c) => {
                    for ch in c.chars() {
                        if player.key(ch) {
                            el.exit();
                        }
                    }
                }
                _ => {}
            },
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = position;
                player.mouse_move(position.x, position.y);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let b = match button {
                    MouseButton::Left => 0,
                    MouseButton::Middle => 1,
                    MouseButton::Right => 2,
                    _ => return,
                };
                player.mouse_button(
                    b,
                    state == ElementState::Pressed,
                    self.cursor.x,
                    self.cursor.y,
                );
                if player.quit {
                    el.exit();
                }
            }
            _ => {}
        }
    }
}
