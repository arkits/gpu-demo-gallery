//! The demo's behaviour per frame, without the GPU: timing (0x41d620),
//! autopilot (0x411c00, 0x41c5f0, 0x415530), the NVSphericalNavigator mouse
//! controls (0x546970, 0x546bf0, 0x547030) and the keys (0x40ff00).
use glam::Vec3;

use crate::camera::Camera;
use crate::rng::Rand;

/// Navigator settings the demo gives it (0x409b50's tail).
const ROT_SPEED: f32 = -0.6;
const MOVE_SPEED: f32 = 25.0;
const PITCH_MIN: f32 = -std::f32::consts::FRAC_PI_2;
const PITCH_MAX: f32 = std::f32::consts::FRAC_PI_2;
const DIST_MIN: f32 = 0.1;
const DIST_MAX: f32 = 100.0;
/// 0x40270a3d.
pub const START_DISTANCE: f32 = 2.61;
pub const FOV: f32 = 0.85;

/// Requests for the parts with files or the GPU.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    NewGeometry,
    NewTextures,
    NewLights {
        vivid: bool,
    },
    /// A random preset (`None`) or `presets/%08d.roc`.
    Preset(Option<i32>),
    ClearWaterfalls,
    BugCam(bool),
    LightAnimation,
    Sound(&'static str),
}

#[derive(Default, Clone, Debug)]
struct Mouse {
    buttons: u8,
    pos: [f32; 2],
    prev: [f32; 2],
    /// Where the right and middle buttons went down.
    press_r: [f32; 2],
    press_m: [f32; 2],
    seen: bool,
}

pub struct State {
    pub rand: Rand,
    pub frame: u32,
    pub camera: Camera,
    mouse: Mouse,
    nav_clock: f64,
    nav_dirty: bool,
    // Timing (doubles at demo+0x10..0x90).
    pub real: f64,
    pub dt_raw: f64,
    pub dt: f64,
    pub adt: f64,
    pub anim: f64,
    pub shader_time: f64,
    pub idle: f64,
    pub last_input: f64,
    /// When the pointer last moved (demo+0x78/0x88), for the logo.
    pub last_pointer: f64,
    pub freeze: bool,
    pub slow: bool,
    // Autopilot.
    pub auto: bool,
    pub auto_water: bool,
    blend: bool,
    blend_rate: f32,
    fov_target: f32,
    dist_target: f32,
    pitch_target: f32,
    yawspin_target: f32,
    vspeed_target: f32,
    pub vspeed: f32,
    pub look_target: Vec3,
    dist_timer: f32,
    dist_choice: f32,
    drift: f32,
    drift_to: f32,
    drift_from: f32,
    drift_t: f32,
    drift_timer: f32,
    pub brightness: f32,
    switched: bool,
    pub emitter_timer: f32,
    pub help: f32,
    pub about: f32,
    pub bug_cam: bool,
    /// The look-at when the bug camera took over (demo+0x158).
    pub bug_look: Vec3,
    /// Frames until a preset's bug camera starts (demo+0x2b30); -1 none.
    pub bug_cam_in: i32,
    pub bugs_on: bool,
    pub planes: bool,
    pub wireframe: bool,
    /// The slider panel ('s').
    pub sliders: bool,
    /// The flock starts over at its next update (demo+0x2b29).
    pub flock_reset: bool,
    pub events: Vec<Event>,
    /// Never start the autopilot (tests).
    pub manual: bool,
}

impl State {
    pub fn new() -> Self {
        let camera = Camera {
            distance: START_DISTANCE,
            fov: FOV,
            ..Default::default()
        };
        Self {
            // The C library's generator starts at 1.
            rand: Rand(1),
            frame: 0,
            camera,
            mouse: Mouse::default(),
            nav_clock: 0.0,
            nav_dirty: false,
            real: 0.0,
            dt_raw: 0.0,
            dt: 0.0,
            adt: 0.0,
            anim: 0.0,
            shader_time: 0.0,
            idle: 0.0,
            last_input: 0.0,
            last_pointer: 0.0,
            freeze: false,
            slow: false,
            auto: false,
            auto_water: false,
            blend: false,
            blend_rate: 0.0,
            fov_target: FOV,
            dist_target: START_DISTANCE,
            pitch_target: 0.0,
            yawspin_target: 0.0,
            vspeed_target: 0.0,
            vspeed: 0.0,
            look_target: Vec3::ZERO,
            dist_timer: 0.0,
            dist_choice: 2.15,
            drift: 0.0,
            drift_to: 0.0,
            drift_from: 0.0,
            drift_t: 0.0,
            drift_timer: 0.0,
            brightness: 1.0,
            switched: false,
            emitter_timer: 5.0,
            help: 0.0,
            about: 0.0,
            bug_cam: false,
            bug_look: Vec3::ZERO,
            bug_cam_in: -1,
            bugs_on: true,
            planes: false,
            wireframe: false,
            sliders: false,
            flock_reset: true,
            events: Vec::new(),
            manual: false,
        }
    }

    fn unit(&mut self) -> f64 {
        self.rand.unit()
    }

    /// 0x411ed0.
    fn reset_idle(&mut self) {
        self.idle = 0.0;
        self.switched = false;
    }

    /// 0x411c00(true, _): autopilot on.
    pub fn autopilot_on(&mut self) {
        if self.manual {
            return;
        }
        self.set_bug_cam(false, false);
        if self.auto {
            return;
        }
        let k = (-0.08 / self.vspeed_target).max(1.0);
        let r = self.unit();
        self.emitter_timer = ((r as f32 * 7.0 + 3.0) as f64 * f64::from(k)) as f32;
        self.auto = true;
        self.auto_water = true;
        self.blend = true;
        self.blend_rate = 0.4;
        self.dist_target = 2.15;
        self.pitch_target = -0.3;
        self.fov_target = FOV;
        self.look_target = Vec3::new(0.0, self.camera.look_at.y, 0.0);
        let r = self.unit();
        self.vspeed_target = -0.055 - (r as f32) * 0.03;
        if self.freeze {
            self.freeze = false;
        }
        self.slow = false;
    }

    /// 0x411c00(false, immediate): autopilot off.
    /// After a preset loads under the autopilot (0x427e10's tail).
    pub fn resume_blend(&mut self) {
        self.blend = true;
        self.pitch_target = -0.3;
    }

    pub fn autopilot_off(&mut self, immediate: bool) {
        if !self.auto {
            return;
        }
        self.reset_idle();
        self.auto = false;
        self.auto_water = false;
        self.vspeed_target = 0.0;
        self.yawspin_target = 0.0;
        self.fov_target = FOV;
        self.pitch_target = self.camera.pitch;
        self.look_target = self.camera.look_at;
        if !immediate {
            self.blend = true;
            self.blend_rate = 1.75;
        } else {
            self.blend = false;
            self.vspeed = 0.0;
            self.camera.spin = [0.0; 2];
        }
    }

    /// 0x429ef0: the bug-tracking camera.
    pub fn set_bug_cam(&mut self, on: bool, immediate: bool) {
        if !self.bugs_on || on == self.bug_cam {
            return;
        }
        self.bug_cam = on;
        if on {
            self.bug_look = self.camera.look_at;
        }
        self.autopilot_off(true);
        if !on {
            self.fov_target = FOV;
            self.dist_target = START_DISTANCE;
            if self.auto {
                self.dist_target = 2.15;
                self.pitch_target = -0.3;
            }
        } else {
            self.fov_target = 1.2;
            self.dist_target = 0.08;
            self.pitch_target = 0.0;
        }
        if !immediate {
            self.blend_rate = 3.0;
            self.blend = true;
        } else {
            self.camera.fov = self.fov_target;
        }
        self.events.push(Event::BugCam(on));
    }

    /// 0x41d620's timing, with `now` the wall clock in seconds.
    pub fn time(&mut self, now: f64) {
        if self.frame == 0 {
            let r = self.rand.next() % 0x3039;
            self.shader_time = f64::from(r);
            self.real = 0.0;
            self.anim = 0.0;
            self.last_input = now - 0.03333333;
        }
        let slow = if self.slow { 1.0 / 7.0 } else { 1.0 };
        let raw = (now - self.last_input).clamp(0.009999999776482582, 0.5);
        self.dt_raw = raw;
        let mut dt = raw;
        if self.frame > 4 {
            dt = if raw <= 0.5 {
                self.dt * 0.8999999761581421 + raw * 0.10000000149011612
            } else {
                self.dt
            };
        }
        self.dt = if dt > 1.0 { 0.0333333 } else { dt };
        self.adt = if self.freeze { 0.0 } else { self.dt * slow };
        self.last_input = now;
        self.real += self.dt;
        self.idle += self.adt;
        self.anim += self.adt;
        self.shader_time += self.adt;
        // Autopilot scene changes, fading out and in.
        self.brightness = 1.0;
        if !self.auto {
            if self.idle > 45.0 {
                self.autopilot_on();
                self.reset_idle();
            }
        } else if self.idle <= 122.6500015258789 {
            if self.idle <= 119.75 {
                if self.idle <= 118.0 {
                    if self.idle > 110.0 {
                        self.brightness = (1.0 - (self.idle - 110.0) / 8.0) as f32;
                    }
                } else {
                    self.brightness = 0.0;
                    if !self.switched {
                        self.switched = true;
                        if self.unit() >= 0.6000000238418579 {
                            self.events.push(Event::Preset(None));
                        } else {
                            self.events.push(Event::NewGeometry);
                            self.events.push(Event::NewTextures);
                            self.events.push(Event::NewLights { vivid: false });
                            let y = (self.unit() * 100.0 - 50.0) as f32;
                            self.look_target = Vec3::new(0.0, y, 0.0);
                            self.camera.look_at = self.look_target;
                        }
                    }
                }
            } else {
                self.brightness = ((self.idle - 119.75) / 2.9000000953674316) as f32;
            }
        } else {
            self.reset_idle();
        }
    }

    /// 0x41c5f0's camera part, then the navigator's own update.
    pub fn camera(&mut self) {
        let dt = self.dt as f32;
        if self.auto_water {
            self.drift_update();
        }
        if self.auto {
            self.dist_timer -= self.adt as f32;
            if self.dist_timer <= 0.0 {
                let r = self.unit();
                self.dist_choice = (r as f32 - 0.5) * 1.5 + 2.15;
                self.dist_timer = 30.0;
            }
            if self.dist_target > self.dist_choice + 0.075 {
                self.dist_target -= 0.075 * dt;
                self.blend = true;
            } else if self.dist_target < self.dist_choice - 0.075 {
                self.dist_target += 0.075 * dt;
                self.blend = true;
            }
        }
        if self.blend {
            let t = ((dt + 0.01) * self.blend_rate).clamp(0.0, 1.0);
            let c = &mut self.camera;
            let fov0 = c.fov;
            c.fov = (self.fov_target - fov0) * t + fov0;
            let d0 = c.distance;
            c.distance = (self.dist_target - d0) * t + d0;
            let p0 = c.pitch;
            c.pitch = (self.pitch_target - p0) * t + p0;
            self.vspeed = (self.vspeed_target - self.vspeed) * t + self.vspeed;
            let ys0 = c.spin[1];
            c.spin[1] = (self.yawspin_target - ys0) * t + ys0;
            let d = (self.look_target - c.look_at) * t;
            c.look_at += d;
            self.nav_dirty = true;
            if (self.pitch_target - p0).abs() < 0.003
                && (self.fov_target / fov0 - 1.0).abs() < 0.003
                && (self.dist_target / d0 - 1.0).abs() < 0.003
                && (self.yawspin_target - ys0).abs() < 0.003
                && (self.vspeed_target - self.vspeed).abs() < 0.003
            {
                self.blend = false;
                if self.yawspin_target == 0.0 {
                    self.camera.spin[1] = 0.0;
                }
            }
        }
        // Pitch spin dies away: 0.7^15 a second.
        let decay = (0.7f32.powf(15.0) as f64).powf(self.dt) as f32;
        self.camera.spin[0] *= decay;
        let up = self.vspeed * dt;
        self.camera.look_at.y += up;
        self.look_target.y += up;
        self.navigate();
        self.clamp_camera();
    }

    /// 0x415530: the autopilot's slowly changing yaw spin.
    fn drift_update(&mut self) {
        self.drift_timer -= self.adt as f32;
        if self.drift_t < 1.0 {
            self.drift_t = (self.adt * 0.10000000149011612 + f64::from(self.drift_t)) as f32;
            self.drift = self.drift_to * self.drift_t + (1.0 - self.drift_t) * self.drift_from;
        }
        if self.drift_timer <= 0.0 && self.drift_t >= 1.0 {
            self.drift_from = self.drift_to;
            let mut sign: f32 = if self.drift_to <= 0.0 { 1.0 } else { -1.0 };
            if self.unit() < 0.11999999731779099 {
                sign = -sign;
            }
            let a = self.unit() * 0.699999988079071;
            let b = self.unit() * 0.30000001192092896 + a;
            let p = f64::from(b as f32).powf(f64::from(2.1f32)) as f32;
            self.drift_to = (f64::from(p) * 1.25 * f64::from(sign)) as f32;
            self.drift_t = 0.0;
            if self.drift_to > 0.0 && self.drift_to < 0.3 {
                self.drift_to = 0.3;
            } else if self.drift_to <= 0.0 && self.drift_to > -0.3 {
                self.drift_to = -0.3;
            }
            let r = self.unit();
            self.drift_timer = (r as f32 - 0.5) * 20.0 + 60.0;
        }
        self.yawspin_target = self.drift * 0.18;
        if !self.blend {
            self.camera.spin = [0.0, self.drift * 0.18];
        }
    }

    /// 0x547030's limits.
    fn clamp_camera(&mut self) {
        let wrap = |a: f32| {
            if !(-6.2831855..6.2831855).contains(&a) {
                a - ((a * 0.15915494) as i32) as f32 * 6.2831855
            } else {
                a
            }
        };
        let c = &mut self.camera;
        c.pitch = wrap(c.pitch);
        c.yaw = wrap(c.yaw);
        c.pitch = c.pitch.clamp(PITCH_MIN, PITCH_MAX);
        c.distance = c.distance.min(DIST_MAX);
        if self.nav_dirty {
            if c.distance < DIST_MIN {
                let fwd = c.rotation().transform_vector3(Vec3::Z);
                c.look_at -= fwd * (DIST_MIN - c.distance);
                c.distance = DIST_MIN;
            }
            self.nav_dirty = false;
        }
    }

    /// 0x546bf0: spin while not dragging; zoom (right) and pan (middle) at a
    /// rate set by how far the pointer has moved since the press.
    fn navigate(&mut self) {
        let now = self.real;
        let dt = ((now - self.nav_clock).max(0.01)) as f32;
        self.nav_clock = now;
        let m = &self.mouse;
        let c = &mut self.camera;
        if m.buttons & 1 == 0 && (c.spin[0] != 0.0 || c.spin[1] != 0.0) {
            c.pitch += c.spin[0] * dt;
            c.yaw += c.spin[1] * dt;
            self.nav_dirty = true;
        }
        if m.buttons & 2 != 0 {
            c.distance += (m.pos[1] - m.press_r[1]) * dt * MOVE_SPEED;
        }
        if m.buttons & 4 != 0 {
            let lx = (m.pos[0] - m.press_m[0]) * dt * MOVE_SPEED;
            let ly = (m.pos[1] - m.press_m[1]) * dt * MOVE_SPEED;
            let r = c.rotation();
            c.look_at += r.transform_vector3(Vec3::new(-lx, 0.0, 0.0));
            c.look_at.y += r.transform_vector3(Vec3::new(0.0, ly, 0.0)).y;
            self.nav_dirty = true;
        }
    }

    /// Pointer at (x, y), fractions of the window from its top left; buttons
    /// 1 left, 2 right, 4 middle.
    pub fn pointer(&mut self, x: f32, y: f32, buttons: u8) {
        let m = &mut self.mouse;
        let moved = m.seen && (x != m.pos[0] || y != m.pos[1]);
        let pressed = buttons & !m.buttons;
        m.prev = m.pos;
        m.pos = [x, y];
        if !m.seen {
            m.prev = m.pos;
        }
        m.seen = true;
        if pressed & 2 != 0 {
            m.press_r = m.pos;
        }
        if pressed & 4 != 0 {
            m.press_m = m.pos;
        }
        let was = m.buttons;
        m.buttons = buttons;
        if was & 1 != 0 && buttons & 1 != 0 && moved {
            // 0x546970: drag to turn, leaving a spin behind.
            let dx = m.pos[0] - m.prev[0];
            let dy = m.pos[1] - m.prev[1];
            let since = ((self.real - self.nav_clock).max(0.01)) as f32;
            let dp = dy * std::f32::consts::PI * ROT_SPEED;
            let dyaw = dx * std::f32::consts::PI * ROT_SPEED;
            let c = &mut self.camera;
            c.spin = [dp / 0.04, dyaw / 0.04];
            let lim = since.min(0.04) * 5.0 / 0.04;
            c.spin[0] = c.spin[0].clamp(-lim, lim);
            c.spin[1] = c.spin[1].clamp(-lim, lim);
            c.pitch += dp;
            c.yaw += dyaw;
            self.nav_dirty = true;
            self.nav_clock = self.real;
        }
        if moved || pressed != 0 {
            // 0x40f280: any pointer movement takes over from the autopilot.
            self.autopilot_off(true);
            self.reset_idle();
            self.last_pointer = self.real;
        }
    }

    /// Keys as the demo's WM_CHAR handler sees them (case matters).
    pub fn key(&mut self, k: &str) {
        let c = match k {
            "ArrowUp" => {
                self.autopilot_off(true);
                self.vspeed += 0.03;
                return;
            }
            "ArrowDown" => {
                self.autopilot_off(true);
                self.vspeed -= 0.03;
                return;
            }
            "F1" => '?',
            "Enter" => '\r',
            "Space" | " " => ' ',
            _ => {
                let mut ch = k.chars();
                match (ch.next(), ch.next()) {
                    (Some(c), None) => c,
                    _ => return,
                }
            }
        };
        self.reset_idle();
        match c {
            '\r' => {
                if self.auto {
                    self.autopilot_off(false);
                } else {
                    self.autopilot_on();
                }
            }
            ' ' => {
                // Set the turning point near the camera.
                if self.camera.distance < 1.1 {
                    let fwd = self.camera.rotation().transform_vector3(Vec3::Z);
                    let d = self.camera.distance - 0.05;
                    self.camera.look_at += fwd * d;
                    self.camera.distance = 0.05;
                }
            }
            '0'..='9' => self.events.push(Event::Preset(Some(c as i32 - '0' as i32))),
            '?' | 'H' | 'h' => {
                self.help = if self.help <= 0.3 { 12.0 } else { 0.0 };
                self.about = 0.0;
            }
            'a' => {
                self.about = if self.about <= 0.3 { 24.0 } else { 0.0 };
                self.help = 0.0;
            }
            'F' | 'f' => {
                if !self.freeze {
                    if !self.slow {
                        self.freeze = true;
                        self.autopilot_off(true);
                    } else {
                        self.slow = false;
                    }
                } else {
                    self.freeze = false;
                    self.slow = true;
                }
            }
            'g' => self.events.push(Event::NewGeometry),
            'T' | 't' => self.events.push(Event::NewTextures),
            'l' => self.events.push(Event::NewLights { vivid: true }),
            'L' => self.events.push(Event::LightAnimation),
            'r' => self.events.push(Event::Preset(None)),
            'z' => self.events.push(Event::ClearWaterfalls),
            'c' => {
                let on = !self.bug_cam;
                self.set_bug_cam(on, false);
            }
            // The flock drawn as paper planes (0x4298a0 with demo+0x2b35).
            'P' => self.planes = !self.planes,
            'b' => self.bugs_on = !self.bugs_on,
            's' => self.sliders = !self.sliders,
            'W' | 'w' => self.wireframe = !self.wireframe,
            'p' => self.panic(),
            _ => {}
        }
    }

    /// 'p': back to the starting view at the current height.
    fn panic(&mut self) {
        self.autopilot_off(true);
        self.bugs_on = true;
        self.flock_reset = true;
        self.wireframe = false;
        self.sliders = false;
        let y = self.camera.look_at.y;
        let y = if (-30000.0..=30000.0).contains(&y) {
            y
        } else {
            0.0
        };
        let eye = self.camera.eye();
        self.camera.look_at = Vec3::new(0.0, y, 0.0);
        self.camera.distance = START_DISTANCE;
        self.camera.spin = [0.0; 2];
        self.camera.yaw = eye.x.atan2(eye.z);
        if !(-0.8..=0.8).contains(&self.camera.pitch) {
            self.camera.pitch = 0.0;
        }
        self.camera.fov = FOV;
        self.vspeed = 0.0;
        self.help = 0.0;
        self.about = 0.0;
        self.slow = false;
        self.freeze = false;
        if self.bug_cam {
            self.set_bug_cam(false, true);
        }
    }

    /// Help and about pictures (0x423420, 0x423700): opacity, fading in over
    /// the first fifth of a second.
    pub fn overlays(&mut self) -> (f32, f32) {
        self.help -= self.dt as f32;
        self.about -= self.dt as f32;
        let op = |t: f32, full: f32| {
            let mut o = t.clamp(0.0, 1.0);
            if t > full - 0.2 {
                o = (full - t) / 0.2;
            }
            o
        };
        (op(self.help, 12.0), op(self.about, 24.0))
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}
