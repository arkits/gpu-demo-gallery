//! The main function's loops (FUN_004027d0): the seabed intro with the
//! clouds over its end, then clouds, globe, logo, stars and "Powered by",
//! over and over with the music restarted each time.

use crate::data::Files;
use crate::globe::Globe;
use crate::gpu::{Device, Gpu};
use crate::heaven::Heaven;
use crate::logo::Logo;
use crate::parts::{Powered, Space};
use crate::render::{Caps, Cmd, Renderer};
use crate::seabed::Seabed;
use crate::{Ctx, Error};

/// Frames a second the logic runs at. Many of the demo's ramps advance per
/// frame; the original ran with the screen's 60 Hz flips.
pub const RATE: f64 = 60.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Intro,
    Main,
}

pub struct Demo {
    pub c: Ctx,
    r: Renderer,
    seabed: Seabed,
    heaven: Heaven,
    globe: Globe,
    logo: Logo,
    space: Space,
    powered: Powered,
    phase: Phase,
    logo_cue: bool,
    powered_cue: bool,
    /// Milliseconds of logic not yet run, and the clock fed to the parts.
    pending: f64,
    now_ms: f64,
    last_ms: i64,
    pub paused: bool,
    still: bool,
    cmds: Vec<Cmd>,
    cues: Vec<String>,
    /// Seconds since the current pass of the demo began.
    pub pass_time: f64,
}

impl Demo {
    pub fn new(files: Files) -> Result<Demo, Error> {
        let mut c = Ctx::new(files);
        let seabed = Seabed::new(&mut c)?;
        let mut heaven = Heaven::new(&mut c)?;
        heaven.reset(&mut c);
        let mut globe = Globe::new(&mut c)?;
        globe.reset(&mut c);
        let mut logo = Logo::new(&mut c)?;
        logo.reset(&mut c);
        let space = Space::new(&mut c)?;
        let mut powered = Powered::new(&mut c)?;
        powered.reset();
        let mut d = Demo {
            c,
            r: Renderer::new(Caps::default()),
            seabed,
            heaven,
            globe,
            logo,
            space,
            powered,
            phase: Phase::Intro,
            logo_cue: false,
            powered_cue: false,
            pending: 0.0,
            now_ms: 0.0,
            last_ms: 0,
            paused: false,
            still: false,
            cmds: vec![],
            cues: vec![],
            pass_time: 0.0,
        };
        d.restart();
        Ok(d)
    }

    /// The top of the outer loop: music from the start, the intro again.
    fn restart(&mut self) {
        self.seabed.init(&mut self.c);
        self.phase = Phase::Intro;
        self.pass_time = 0.0;
        self.cues.push("-matrox".into());
        self.cues.push("matrox".into());
    }

    /// After the second loop: every part back to its start (0x406c20,
    /// 0x406590, 0x407980, 0x407570, 0x4076c0, 0x409480).
    fn rewind(&mut self) {
        self.heaven.reset(&mut self.c);
        self.logo.reset(&mut self.c);
        self.globe.reset(&mut self.c);
        self.space.on = false;
        self.powered.reset();
        self.logo_cue = false;
        self.powered_cue = false;
        self.restart();
    }

    /// Advances by `dt` seconds of wall time.
    pub fn step(&mut self, dt: f64) {
        if self.still {
            return;
        }
        self.pending += dt * 1000.0;
        let tick = 1000.0 / RATE;
        let mut n = 0;
        while self.pending >= tick && n < 8 {
            self.pending -= tick;
            self.tick();
            n += 1;
        }
        if n == 8 {
            self.pending = 0.0;
        }
    }

    /// One frame of the original's loops.
    fn tick(&mut self) {
        self.now_ms += 1000.0 / RATE;
        let now = self.now_ms as i64;
        let dt = if self.paused { 0 } else { (now - self.last_ms) as i32 };
        self.last_ms = now;
        if !self.paused {
            self.pass_time += 1.0 / RATE;
        }
        let r = &mut self.r;
        r.cmds.clear();
        r.tex_flags = self.c.tex.list.iter().map(|t| t.flags).collect();
        r.begin();
        match self.phase {
            Phase::Intro => {
                self.seabed.frame(&mut self.c, r, dt as f32, self.paused);
                if 10000 < self.seabed.clock() {
                    self.heaven.started = true;
                    self.heaven.frame(&mut self.c, r, dt);
                }
                r.end();
                if 0x3138 < self.seabed.clock() {
                    self.phase = Phase::Main;
                }
            }
            Phase::Main => {
                if self.heaven.globe_cue {
                    self.globe.started = true;
                }
                if !self.globe.additive {
                    self.space.on = true;
                }
                let gt = self.globe.t;
                if 9000.0 < gt && gt < 20000.0 && !self.logo_cue {
                    self.logo_cue = true;
                    self.logo.on = true;
                }
                if 10500.0 < gt && gt < 20000.0 && !self.powered_cue {
                    self.powered_cue = true;
                    self.powered.on = true;
                }
                if 22999.0 < gt {
                    self.rewind();
                    self.cmds = std::mem::take(&mut self.r.cmds);
                    return;
                }
                if 3000.0 < gt {
                    r.state(1, true);
                }
                r.clear([0.0; 3]);
                self.space.frame(r);
                self.heaven.frame(&mut self.c, r, dt);
                self.globe.frame(&mut self.c, r, dt, self.paused);
                self.logo.frame(&mut self.c, r, dt, self.paused);
                self.powered.frame(r, dt);
                if 20000.0 < self.globe.t {
                    let f = ((22999.0 - self.globe.t) * 0.000_333_444_48).max(0.0);
                    crate::parts::fade(r, f, 0.0001, 10000.0);
                }
                r.end();
            }
        }
        self.cmds = std::mem::take(&mut self.r.cmds);
    }

    /// Runs exactly `seconds` of logic, for tests.
    pub fn run_for(&mut self, seconds: f64) {
        let ticks = (seconds * RATE).round() as usize;
        for _ in 0..ticks {
            self.tick();
        }
    }

    /// Runs from the start to `seconds` and stays there.
    pub fn freeze(&mut self, seconds: f64, keys: &str) {
        for k in keys.chars() {
            self.key(&k.to_string(), true);
        }
        let ticks = (seconds * RATE).round() as usize;
        for _ in 0..ticks {
            self.tick();
        }
        self.still = true;
    }

    pub fn key(&mut self, key: &str, down: bool) -> bool {
        if !down {
            return false;
        }
        match key {
            " " => {
                self.paused = !self.paused;
                self.cues.push(if self.paused { "!pause" } else { "!resume" }.into());
                true
            }
            _ => false,
        }
    }
    pub fn pointer(&mut self, _x: f64, _y: f64, _buttons: u8) {}
    pub fn wheel(&mut self, _amount: f64) {}
    pub fn cues(&mut self) -> Vec<String> {
        std::mem::take(&mut self.cues)
    }
    pub fn slider(&self, _i: usize) -> f32 {
        0.0
    }
    pub fn set_slider(&mut self, _i: usize, _v: f32) {}
    pub fn report(&self) -> String {
        format!(
            "{:?} seabed {} globe {:.0} pass {:.1}s",
            self.phase,
            self.seabed.clock(),
            self.globe.t,
            self.pass_time
        )
    }

    pub fn draw(&mut self, gpu: &Gpu, dev: &mut Device) {
        let _ = gpu;
        dev.push(self.cmds.clone());
    }
}
