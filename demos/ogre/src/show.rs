//! Time, cameras, the light and input, as `bin/Spellcraft.exe` runs them.
//! Function names are the program's (Ghidra), the program was never run.
use glam::{Quat, Vec2, Vec3};

use crate::menu::{Hit, Menu};

/// Seconds the show waits before it hides or shows each creep, after the
/// animations (re)start (`FUN_004087e8`, constants at `0x63f1b8..0x63f1f8`).
/// A creep is drawn while `low <= t <= high` (or `low < t` for the second of a
/// pair, which takes over from the first).
pub struct Cast {
    pub creep_a: bool,
    pub creep_b: bool,
    pub creep_bx: bool,
    pub creep_c: bool,
    pub creep_cx: bool,
    pub string: bool,
}

impl Cast {
    /// `t` is the show's time less its start, less 0.02 s.
    pub fn at(t: f64) -> Self {
        Self {
            creep_a: (8.0..=39.48).contains(&t),
            creep_b: (8.0..=28.22).contains(&t),
            creep_bx: t > 28.22 && t <= 30.56,
            creep_c: (14.0..=16.62).contains(&t),
            creep_cx: t > 16.62 && t <= 19.62,
            string: t >= 38.8,
        }
    }
}

/// The mouse as the program keeps it (`FUN_00412510`, `FUN_00412294`):
/// fractions of the window from its top left.
#[derive(Default, Clone, Copy)]
pub struct Mouse {
    pub left: bool,
    pub middle: bool,
    pub right: bool,
    pub middle_at: Vec2,
    pub right_at: Vec2,
    pub before: Vec2,
    pub now: Vec2,
    /// A press the menu took: the navigators leave it alone.
    pub taken: bool,
}

/// `NVOrbitNavigator` (vtable `0x643b74`): turns a camera about a centre.
#[derive(Clone, Copy)]
pub struct Orbit {
    pub center: Vec3,
    pub pitch: f32,
    pub yaw: f32,
    pub distance: f32,
    nearest: f32,
    farthest: f32,
    highest: f32,
    /// Keeps the camera at or above the centre.
    above: bool,
    pans: bool,
    /// Zoom and pan speed, twice the farthest distance (`FUN_0044b550`).
    speed: f32,
    spin: Vec2,
    last: f64,
}

impl Orbit {
    /// `FUN_0044b4d0`'s defaults.
    fn new(center: Vec3, distance: f32) -> Self {
        let mut o = Self {
            center,
            pitch: 0.0,
            yaw: 0.0,
            distance,
            nearest: 0.1,
            farthest: 1e9,
            highest: std::f32::consts::FRAC_PI_2,
            above: true,
            pans: true,
            speed: 1000.0,
            spin: Vec2::ZERO,
            last: 0.0,
        };
        o.settle();
        o
    }

    /// `FUN_0044a9e0`: angles wrap at a turn, then clamp.
    fn settle(&mut self) {
        let wrap = |a: f32| {
            let turn = std::f32::consts::TAU;
            if (-turn..turn).contains(&a) {
                a
            } else {
                a - turn * (a / turn).trunc()
            }
        };
        self.yaw = wrap(self.yaw);
        let pitch = wrap(self.pitch)
            .max(-std::f32::consts::FRAC_PI_2)
            .min(self.highest);
        self.pitch = if self.above && pitch > 0.0 {
            0.0
        } else {
            pitch
        };
        self.distance = self.distance.max(self.nearest).min(self.farthest);
    }

    pub fn turn(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch)
    }

    /// The camera's orientation and position.
    pub fn place(&self) -> (Quat, Vec3) {
        let q = self.turn();
        (q, self.center + q * Vec3::new(0.0, 0.0, self.distance))
    }

    /// Vtable slot 2 (`0x44b590`), every frame: coasting turns, zoom and pan
    /// while the right or middle button is held, faster the farther the
    /// mouse is from where it was pressed.
    fn update(&mut self, now: f64, m: &Mouse) {
        if now == self.last {
            return;
        }
        let step = ((now - self.last) as f32).max(0.01);
        if !m.left || m.taken {
            self.pitch += self.spin.y * step;
            self.yaw += self.spin.x * step;
        }
        if !m.taken {
            if m.right {
                self.distance += (m.now.y - m.right_at.y) * step * self.speed;
            }
            if m.middle && self.pans {
                let d = (m.now - m.middle_at) * step * self.speed;
                self.center += self.turn() * Vec3::new(-d.x, d.y, 0.0);
            }
        }
        self.last = now;
        self.settle();
    }

    /// Slot 3 (`0x44b7e0`): the left button turns half a turn per window;
    /// the last movement keeps turning after release.
    fn drag(&mut self, now: f64, m: &Mouse) {
        if !m.left {
            return;
        }
        let step = ((now - self.last) as f32).max(0.01);
        let d = -(m.now - m.before) * std::f32::consts::PI;
        self.spin = Vec2::new(d.x, d.y) / step;
        self.pitch += d.y;
        self.yaw += d.x;
        self.settle();
        self.last = now;
    }

    /// Slot 4 (`0x44b8b0`): a left press stops the coasting.
    fn press(&mut self, now: f64) {
        self.last = now;
        self.spin = Vec2::ZERO;
    }
}

/// `NVFlyNavigator` (vtable `0x643bdc`, `FUN_0044bb70`): the `C` key's
/// camera; dragging turns it or slides its (turned) position.
#[derive(Clone, Copy)]
pub struct Fly {
    pitch: f32,
    yaw: f32,
    at: Vec3,
}

impl Fly {
    /// `FUN_0044b260`.
    pub fn place(&self) -> (Quat, Vec3) {
        let q = Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch);
        (q, q * self.at)
    }

    /// Slot 3 (`0x44bbd0`): speeds 4, 100 and 300 per window.
    fn drag(&mut self, m: &Mouse) {
        let d = m.now - m.before;
        match (m.left, m.middle) {
            (false, true) => self.at += Vec3::new(-d.x * 100.0, d.y * 100.0, 0.0),
            (true, false) => {
                self.yaw += -d.x * 4.0;
                self.pitch += -d.y * 4.0;
            }
            (true, true) => self.at.z += -d.x * 300.0,
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Steer {
    Orbit,
    Fly,
    /// The shadow camera, which is also the light.
    Light,
}

/// The program's start-up values (`FUN_00409880`, 0x613548 + 0xd8..0xf8).
const CENTER: Vec3 = Vec3::new(-8.28, 65.6, 0.0);
const DISTANCE: f32 = 372.3;
const LIGHT_CENTER: Vec3 = Vec3::new(40.0, 35.0, -45.0);
const LIGHT_DISTANCE: f32 = 500.0;
const LIGHT_PITCH: f32 = -std::f32::consts::FRAC_PI_6;
const LIGHT_YAW: f32 = std::f32::consts::FRAC_PI_4;

fn camera_orbit() -> Orbit {
    let mut o = Orbit::new(CENTER, DISTANCE);
    // FUN_0044b550(1, 0.1, 700, pi/2).
    o.farthest = 700.0;
    o.speed = 1400.0;
    o.settle();
    o
}

fn light_orbit() -> Orbit {
    let mut o = Orbit::new(LIGHT_CENTER, LIGHT_DISTANCE);
    o.pitch = LIGHT_PITCH;
    o.yaw = LIGHT_YAW;
    o.settle();
    o
}

/// How shapes are drawn (the display menu, the `W` key).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Shaded,
    Wireframe,
    Points,
}

/// How the picture meets the window (`V`). Not the program's: it always
/// stretches its square view to the window, the way `Stretch` does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fit {
    /// True proportions, the view widened or heightened to fill the
    /// window, never showing less than the program's square.
    Fill,
    /// The program's square view, true proportions, bars beside or
    /// above it.
    Box,
    /// The program's view stretched to the window [V].
    Stretch,
}

impl Fit {
    pub fn next(self) -> Self {
        match self {
            Fit::Fill => Fit::Box,
            Fit::Box => Fit::Stretch,
            Fit::Stretch => Fit::Fill,
        }
    }
}

/// What the music does, for the native and web shells.
#[derive(Clone, Copy, PartialEq)]
pub struct Music {
    /// Changes each time the soundtrack starts again from the top.
    pub start: u32,
    pub on: bool,
    pub paused: bool,
    /// Slow motion plays it at a quarter of its rate (`FUN_004080cc`).
    pub rate: f32,
}

/// A still moment, everything a frame needs.
pub struct Frame {
    /// Seconds into the animations.
    pub local: f64,
    /// The animations have run through before.
    pub again: bool,
    pub cast: Cast,
    /// Camera orientation and position: the viewer's, then the shadow
    /// camera's, which also points the light.
    pub eye: (Quat, Vec3),
    pub light: (Quat, Vec3),
    pub style: Style,
    pub fit: Fit,
    pub bump: [f32; 2],
    pub specular: f32,
    pub menu: Menu,
}

pub struct Show {
    /// The show's clock (`0x613548 + 0`).
    pub time: f64,
    /// When the animations last started.
    start: f64,
    last_wall: Option<f64>,
    first: bool,
    pub paused: bool,
    fast: bool,
    slow: bool,
    music: Music,
    orbit: Orbit,
    fly: Fly,
    light: Orbit,
    steer: Steer,
    /// Looking through the shadow camera (`s`).
    from_light: bool,
    style: Style,
    pub fit: Fit,
    mouse: Mouse,
    menu: Menu,
    /// The boss's bump scale and specular colour, from the sliders.
    bump: [f32; 2],
    specular: f32,
    /// The animations' length, after which they all start again.
    length: f64,
    /// How often they have started again.
    loops: u32,
}

impl Show {
    pub fn new(length: f64, menu: Menu) -> Self {
        Self {
            time: 0.0,
            start: 0.0,
            last_wall: None,
            first: true,
            paused: false,
            fast: false,
            slow: false,
            music: Music {
                start: 0,
                on: menu.music(),
                paused: false,
                rate: 1.0,
            },
            orbit: camera_orbit(),
            fly: Fly {
                pitch: 0.0,
                yaw: 0.0,
                at: CENTER + Vec3::new(0.0, 0.0, DISTANCE),
            },
            light: light_orbit(),
            steer: Steer::Orbit,
            from_light: false,
            style: Style::Shaded,
            fit: Fit::Fill,
            mouse: Mouse::default(),
            menu,
            bump: [1.0, 1.0],
            specular: 0.5,
            length,
            loops: 0,
        }
    }

    /// `FUN_0040819c`: one step of the program's idle loop, at wall-clock
    /// `wall` seconds.
    pub fn advance(&mut self, wall: f64) {
        let dt = self
            .last_wall
            .replace(wall)
            .map_or(0.0, |w| (wall - w).max(0.0));
        if !self.paused {
            // F held runs four times faster, slow motion a quarter.
            self.time += dt
                * if self.fast {
                    4.0
                } else if self.slow {
                    0.25
                } else {
                    1.0
                };
        }
        if self.first {
            self.restart();
            self.first = false;
        } else if !self.paused && self.time - self.start > self.length {
            // Every animation has passed its last key: all start again.
            self.restart();
        }
        let now = self.time_for_input();
        match self.steer {
            Steer::Orbit => self.orbit.update(now, &self.mouse),
            Steer::Light => self.light.update(now, &self.mouse),
            Steer::Fly => {}
        }
    }

    fn first_start(&self) -> bool {
        self.first
    }

    /// The navigators run on the wall clock (`FUN_0053c880`).
    fn time_for_input(&self) -> f64 {
        self.last_wall.unwrap_or(0.0)
    }

    fn restart(&mut self) {
        if !self.first_start() {
            self.loops += 1;
        }
        self.start = self.time;
        if self.music.on {
            self.music.start += 1;
        }
    }

    pub fn music(&self) -> Music {
        Music {
            paused: self.paused,
            rate: if self.slow { 0.25 } else { 1.0 },
            ..self.music
        }
    }

    pub fn frame(&self) -> Frame {
        let eye = match (self.from_light, self.steer) {
            (true, _) => self.light.place(),
            (false, Steer::Fly) => self.fly.place(),
            _ => self.orbit.place(),
        };
        Frame {
            local: self.time - self.start,
            again: self.loops > 0,
            cast: Cast::at(self.time - 0.02 - self.start),
            eye,
            light: self.light.place(),
            style: self.style,
            fit: self.fit,
            bump: self.bump,
            specular: self.specular,
            menu: self.menu.clone(),
        }
    }

    /// `FUN_00407d0c` (`r` and the reset button): the animations, the
    /// sliders' targets and both orbits start over.
    fn reset(&mut self) {
        self.bump = [1.0, 1.0];
        self.specular = 0.5;
        self.menu.set_slider(0, 1.0);
        // The program writes the specular knob's value to the bump knob [V].
        if self.menu.sliders() > 1 {
            self.menu.set_slider(0, 0.25);
        }
        self.restart();
        let (center, distance) = (CENTER, DISTANCE);
        self.orbit.center = center;
        self.orbit.distance = distance;
        self.orbit.yaw = 0.0;
        self.orbit.pitch = 0.0;
        self.orbit.settle();
        let spin = self.light.spin;
        self.light = light_orbit();
        self.light.spin = spin;
    }

    fn act(&mut self, action: &str, on: bool) {
        match action {
            "pause" => self.paused = on,
            "slowmo" => self.slow = on,
            "music" => self.music.on = on,
            "sliders" => self.menu.show_sliders(on),
            "reset" => {
                self.reset();
                self.menu.set_button("reset", false);
            }
            "shaded" => self.style = Style::Shaded,
            "wireframe" => self.style = Style::Wireframe,
            "points" => self.style = Style::Points,
            "camera" => {
                self.steer = Steer::Orbit;
                self.from_light = false;
            }
            "light" => self.steer = Steer::Light,
            _ => {}
        }
    }

    /// A key, as `FUN_004076fc` reads it. Returns whether it did anything.
    pub fn key(&mut self, key: &str) -> bool {
        match key {
            " " | "p" | "P" => {
                self.paused = !self.paused;
                self.menu.set_button("pause", self.paused);
            }
            "a" | "A" => {
                self.music.on = !self.music.on;
                self.menu.set_button("music", self.music.on);
            }
            "c" => {
                self.steer = Steer::Orbit;
                self.from_light = false;
            }
            "C" => {
                self.steer = Steer::Fly;
                self.from_light = false;
            }
            "f" | "F" => self.fast = true,
            "l" | "L" | "S" => self.steer = Steer::Light,
            "s" => {
                self.from_light = true;
                self.steer = Steer::Light;
            }
            "m" | "M" => {
                let on = !self.menu.sliders_shown();
                self.menu.show_sliders(on);
                self.menu.set_button("sliders", on);
            }
            "o" | "O" => {
                self.slow = !self.slow;
                self.menu.set_button("slowmo", self.slow);
            }
            "w" | "W" => {
                self.style = match self.style {
                    Style::Wireframe => Style::Shaded,
                    _ => Style::Wireframe,
                };
                self.menu
                    .set_radio("display", (self.style == Style::Wireframe) as usize);
            }
            "r" => self.reset(),
            "v" | "V" => self.fit = self.fit.next(),
            _ => return false,
        }
        true
    }

    /// Only `f` coming up matters (`FUN_004076ac`).
    pub fn key_up(&mut self, key: &str) {
        if key == "f" || key == "F" {
            self.fast = false;
        }
    }

    /// A button going down or up: 0 left, 1 middle, 2 right. Positions are
    /// fractions of the window from its top left.
    pub fn button(&mut self, button: u8, down: bool, x: f64, y: f64) {
        let at = Vec2::new(x as f32, y as f32);
        let now = self.time_for_input();
        let m = &mut self.mouse;
        m.taken = false;
        m.before = m.now;
        m.now = at;
        match (button, down) {
            (0, true) => {
                m.left = true;
                if let Some(hit) = self.menu.press(at) {
                    self.mouse.taken = true;
                    self.hit(hit);
                    return;
                }
                match self.steer {
                    Steer::Orbit => self.orbit.press(now),
                    Steer::Light => self.light.press(now),
                    Steer::Fly => {}
                }
            }
            (0, false) => {
                m.left = false;
                self.menu.release();
            }
            (1, d) => {
                m.middle = d;
                m.middle_at = at;
            }
            (2, d) => {
                m.right = d;
                m.right_at = at;
            }
            _ => {}
        }
    }

    fn hit(&mut self, hit: Hit) {
        match hit {
            Hit::Action(name, on) => self.act(&name, on),
            Hit::Slider(index, value) => self.slide(index, value),
            Hit::None => {}
        }
    }

    /// `SetBumpScale`, `SetSpecular` (`0x40f7c4`, `0x40f814`).
    fn slide(&mut self, index: usize, value: f32) {
        match index {
            0 => self.bump = [(value - 0.5) * 6.0; 2],
            1 => self.specular = value * 2.0,
            _ => {}
        }
    }

    pub fn motion(&mut self, x: f64, y: f64) {
        let now = self.time_for_input();
        self.mouse.before = self.mouse.now;
        self.mouse.now = Vec2::new(x as f32, y as f32);
        if self.mouse.left
            && let Some(hit) = self.menu.drag(self.mouse.now)
        {
            self.mouse.taken = true;
            return self.hit(hit);
        }
        self.mouse.taken = false;
        match self.steer {
            Steer::Orbit => self.orbit.drag(now, &self.mouse),
            Steer::Light => self.light.drag(now, &self.mouse),
            Steer::Fly => self.fly.drag(&self.mouse),
        }
    }

    /// The wheel and pinching zoom the orbit (the program has no wheel).
    pub fn zoom(&mut self, amount: f32) {
        let o = match self.steer {
            Steer::Light => &mut self.light,
            _ => &mut self.orbit,
        };
        o.distance *= (-amount).exp();
        o.settle();
    }

    /// Stops at a moment, for checking frames: seconds into the animations,
    /// then the orbit's yaw and pitch, then keys.
    pub fn freeze(&mut self, seconds: f64, yaw: f64, pitch: f64, keys: &str) {
        self.first = false;
        self.start = 0.0;
        self.time = seconds;
        self.orbit.yaw += yaw as f32;
        self.orbit.pitch += pitch as f32;
        self.orbit.settle();
        for k in keys.chars() {
            self.key(&k.to_string());
        }
        self.paused = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_starts_in_front_of_the_boss() {
        let (q, at) = camera_orbit().place();
        assert!((at - Vec3::new(-8.28, 65.6, 372.3)).length() < 1e-3);
        assert!((q * Vec3::NEG_Z - Vec3::NEG_Z).length() < 1e-6);
    }

    #[test]
    fn the_light_comes_from_the_front_right_above() {
        // FUN_00408aac points the key light along the shadow camera's +z.
        let (q, _) = light_orbit().place();
        let d = q * Vec3::Z;
        assert!((d - Vec3::new(0.6124, 0.5, 0.6124)).length() < 1e-3, "{d}");
    }

    #[test]
    fn the_orbit_never_goes_below_its_centre() {
        let mut o = camera_orbit();
        o.pitch = 0.4;
        o.settle();
        assert_eq!(o.pitch, 0.0);
        o.pitch = -3.0;
        o.settle();
        assert_eq!(o.pitch, -std::f32::consts::FRAC_PI_2);
        o.distance = 5000.0;
        o.settle();
        assert_eq!(o.distance, 700.0);
    }

    #[test]
    fn creeps_take_turns() {
        let c = Cast::at(10.0);
        assert!(c.creep_a && c.creep_b && !c.creep_bx && !c.string);
        let c = Cast::at(29.0);
        assert!(c.creep_a && !c.creep_b && c.creep_bx);
        let c = Cast::at(15.0);
        assert!(c.creep_c && !c.creep_cx);
        let c = Cast::at(18.0);
        assert!(!c.creep_c && c.creep_cx);
        let c = Cast::at(39.0);
        assert!(c.creep_a && c.string);
    }
}
