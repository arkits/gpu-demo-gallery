use std::collections::BTreeSet;

use glam::{IVec2, Mat4, Vec3, Vec4};

use crate::city::BLOCK_SIZE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Navigation {
    Orbit,
    Flight,
    Autopilot,
}

// NVFlightNavigatorParams from basesliders_demo_params.txt, which the
// original loads over the defaults in its NVFlightNavigator slider block.
const TURN_SPEED: f32 = 1.0;
const TURN_DECAY: f32 = 1.0;
const ROLL_TURN_AMT: f32 = -0.25;
const ROLL_STRAFE_AMT: f32 = 0.0;
const FORWARD_ACCEL: f32 = 20.0;
const SIDE_ACCEL: f32 = 5.0;
const FORWARD_MAX_SPEED: f32 = 30.0;
const SIDE_MAX_SPEED: f32 = 30.0;
const FORWARD_DECAY: f32 = 1.0;
const SIDE_DECAY: f32 = 1.0;
const MIN_HEIGHT: f32 = 10.0;
const MAX_HEIGHT: f32 = 250.0;
const REST_HEIGHT: f32 = 60.0;
const REST_HEIGHT_RETURN_SPEED: f32 = 0.001;
const LOW_PITCH: f32 = 0.1;
const HIGH_PITCH: f32 = -0.1;
const LOOK_SPRING: f32 = 1.61355;
const WIND_BOB_AMT_XZ: f32 = 0.005;
const WIND_BOB_AMT_Y: f32 = 0.01;
const WIND_BOB_SPEED_XZ: f32 = 1.0;
const WIND_BOB_SPEED_Y: f32 = 2.0;
const WIND_ROLL_AMT: f32 = 0.01;
const WIND_ROLL_SPEED: f32 = 1.0;
// The camera looks this far below the flight pitch (0x14054c014).
const LOOK_PITCH_OFFSET: f32 = 0.1;
// The navigation fader's speed, set in the viewer constructor (0x1403a14b0).
const FADE_SPEED: f32 = 2.0;
// The logo and flight-hint faders run at 3 per second (0x1403a14b0).
const GUI_FADER_SPEED: f32 = 3.0;
// NVFlightNavigator's constructor clamps both pitches to +/-63 degrees.
const PITCH_LIMIT: f32 = f32::from_bits(0x3f8c_be4c);

/// NVFlightNavigator state (x64 0x1401f4ad0 update, 0x1401f66a0 transform).
/// Angles use the original convention: yaw 0 looks down -Z, positive pitch
/// looks up.
#[derive(Clone, Copy)]
struct Flight {
    position: Vec3,
    forward_speed: f32,
    side_speed: f32,
    rise_speed: f32,
    input: Vec3,
    yaw_rate: f32,
    pitch_rate: f32,
    move_pitch: f32,
    yaw: f32,
    roll: f32,
    look_pitch: f32,
    clock: f64,
    average_dt: f64,
}

impl Flight {
    fn new(position: Vec3, yaw: f32, pitch: f32) -> Self {
        Self {
            position,
            forward_speed: 0.0,
            side_speed: 0.0,
            rise_speed: 0.0,
            input: Vec3::ZERO,
            yaw_rate: 0.0,
            pitch_rate: 0.0,
            move_pitch: pitch,
            yaw,
            roll: 0.0,
            look_pitch: pitch,
            clock: 0.0,
            average_dt: f64::from_bits(0x3fa1_1111_1111_1111),
        }
    }

    fn step(&mut self, real_dt: f64, boost: bool) {
        self.clock += real_dt;
        self.average_dt = self.average_dt * f64::from(0.99_f32) + real_dt * f64::from(0.01_f32);
        let dt = real_dt.clamp(0.005, (self.average_dt * 1.5).max(0.005)) as f32;
        let boost = if boost { 8.0 } else { 1.0 };
        // Hover mode is never enabled by the demo, so its blend stays at zero.
        let fly = 1.0;
        let (forward_dir, side_dir) = self.move_axes();

        self.side_speed = (self.side_speed + SIDE_ACCEL * self.input.y * dt * boost)
            .clamp(-SIDE_MAX_SPEED * boost, SIDE_MAX_SPEED * boost);
        self.position += side_dir * self.side_speed * dt;
        self.side_speed *= 1.0 - SIDE_DECAY * dt;
        self.rise_speed = (self.rise_speed + SIDE_ACCEL * self.input.z * dt * boost)
            .clamp(-SIDE_MAX_SPEED * boost, SIDE_MAX_SPEED * boost);
        self.position.y += self.rise_speed * dt;
        self.rise_speed *= 1.0 - SIDE_DECAY * dt;

        self.yaw -= self.yaw_rate * TURN_SPEED * dt;
        let strafe = self.side_speed.abs() / (SIDE_MAX_SPEED * boost);
        let strafe = strafe * 3.0 * strafe - strafe * 2.0 * strafe * strafe;
        let sign = if self.side_speed <= 0.0 { -1.0 } else { 1.0 };
        let bank = self.yaw_rate * ROLL_TURN_AMT + SIDE_DECAY * ROLL_STRAFE_AMT * strafe * sign;
        self.roll = bank.clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        self.yaw_rate *= 1.0 - TURN_DECAY * dt;
        self.look_pitch =
            (self.look_pitch - self.pitch_rate * TURN_SPEED * dt).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.move_pitch =
            (self.move_pitch - self.pitch_rate * TURN_SPEED * dt).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        self.pitch_rate *= 1.0 - TURN_DECAY * dt;

        let thrust = self.input.x;
        self.forward_speed = (self.forward_speed + FORWARD_ACCEL * thrust * dt * boost)
            .clamp(-FORWARD_MAX_SPEED * boost, FORWARD_MAX_SPEED * boost);
        self.position += forward_dir * fly * self.forward_speed * dt;
        if thrust == 0.0 {
            self.forward_speed *= 1.0 - FORWARD_DECAY * dt;
        }
        if self.position.y < MIN_HEIGHT || self.position.y > MAX_HEIGHT {
            self.position.y = self.position.y.clamp(MIN_HEIGHT, MAX_HEIGHT);
            self.pitch_rate *= 1.0 - dt * 2.0;
            self.rise_speed = 0.0;
        }

        // Flight pitch eases from highPitch at maxHeight to level at restHeight.
        let target = (HIGH_PITCH
            + (0.0 - HIGH_PITCH) * (self.position.y - MAX_HEIGHT) / (REST_HEIGHT - MAX_HEIGHT))
            .clamp(HIGH_PITCH, 0.0);
        let k = LOOK_SPRING * 0.15 * dt * (target - self.move_pitch).abs();
        self.move_pitch = (1.0 - k) * self.move_pitch + k * target;
        // Look pitch eases from highPitch at maxHeight to lowPitch at minHeight.
        let target = (HIGH_PITCH
            + (LOW_PITCH - HIGH_PITCH) * (self.position.y - MAX_HEIGHT)
                / (MIN_HEIGHT - MAX_HEIGHT))
            .clamp(HIGH_PITCH, LOW_PITCH);
        let k = LOOK_SPRING * dt * (target - self.look_pitch).abs() * (fly + 0.05).clamp(0.0, 1.0);
        self.look_pitch = (1.0 - k) * self.look_pitch + k * target;
        let k = fly * REST_HEIGHT_RETURN_SPEED * dt;
        self.position.y = (1.0 - k) * self.position.y + k * REST_HEIGHT;
        self.wrap_angles();
    }

    fn wrap_angles(&mut self) {
        for angle in [
            &mut self.look_pitch,
            &mut self.move_pitch,
            &mut self.yaw,
            &mut self.roll,
        ] {
            if !(-std::f32::consts::TAU..std::f32::consts::TAU).contains(angle) {
                *angle -= (*angle * 0.159_154_94).trunc() * std::f32::consts::TAU;
            }
        }
    }

    fn move_axes(&self) -> (Vec3, Vec3) {
        let forward = original_direction(self.yaw, self.move_pitch);
        (forward, Vec3::new(forward.z, 0.0, -forward.x))
    }

    fn bob(&self) -> Vec3 {
        let t = self.clock as f32 * WIND_BOB_SPEED_XZ;
        let y = self.clock as f32 * WIND_BOB_SPEED_Y;
        Vec3::new(
            ((t * 2.5 + 1.0).sin() + (t * 1.1).sin()) * WIND_BOB_AMT_XZ,
            wind(y) * WIND_BOB_AMT_Y,
            ((t * 0.7 + 2.0).sin() + (t * 1.9).sin()) * WIND_BOB_AMT_XZ,
        )
    }

    fn camera_roll(&self) -> f32 {
        self.roll + wind(self.clock as f32 * WIND_ROLL_SPEED) * WIND_ROLL_AMT
    }
}

fn wind(t: f32) -> f32 {
    (t * 0.48).sin() + (t * 0.73).sin() * 0.75 + (t * 1.12).sin() * 0.5 + (t * 1.56).sin() * 0.25
}

fn original_direction(yaw: f32, pitch: f32) -> Vec3 {
    direction(yaw + std::f32::consts::PI, pitch)
}

pub struct Simulation {
    pub eye: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub dt: f32,
    /// Black overlay from the navigation fader (`_fadeAmt` in loading.psh).
    pub fade: f32,
    /// Pose the autocam spline restarts from when the autopilot engages.
    pub autocam_reset: Option<(Vec3, Vec3)>,
    fade_target: Option<Navigation>,
    /// GUI faders (speed 3): the logo slides in once the city is ready and
    /// the flight hint shows while flying.
    pub logo_slide: f32,
    pub message_slide: f32,
    pub time: f32,
    pub daylight: f32,
    pub mode: u32,
    pub tessellate: bool,
    pub wire: bool,
    pub show_metrics: bool,
    pub headlight: bool,
    pub navigation: Navigation,
    keys: BTreeSet<String>,
    target_day: bool,
    last_time: Option<f64>,
    orbit_target: Vec3,
    orbit_radius: f32,
    flight: Flight,
}

impl Default for Simulation {
    fn default() -> Self {
        // The orbit reset in 0x6f0900 runs before the startup flight navigator.
        let target = Vec3::new(-76.0, 96.0, 253.0);
        let radius = 105.0;
        let yaw = std::f32::consts::PI + f32::from_bits(0xbfaae87d);
        let pitch = f32::from_bits(0xbdde353f);
        let eye = target - direction(yaw, pitch) * radius;
        Self {
            eye,
            yaw,
            pitch,
            roll: 0.0,
            fade: 0.0,
            autocam_reset: None,
            fade_target: None,
            logo_slide: 0.0,
            message_slide: 0.0,
            time: 0.0,
            dt: 0.0,
            daylight: 0.0,
            mode: 0,
            tessellate: true,
            wire: false,
            show_metrics: true,
            headlight: false,
            navigation: Navigation::Flight,
            keys: BTreeSet::new(),
            target_day: false,
            last_time: None,
            orbit_target: target,
            orbit_radius: radius,
            // post_startup.txt switches to the flight navigator after the reset.
            flight: Flight::new(eye, yaw - std::f32::consts::PI, pitch + LOOK_PITCH_OFFSET),
        }
    }
}

impl Simulation {
    pub fn forward(&self) -> Vec3 {
        direction(self.yaw, self.pitch)
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        let scale = (0.660595_f32 * 0.5).tan().recip();
        let near = 1.0;
        let far = 10_000.0;
        let z = far / (near - far);
        let projection = Mat4::from_cols(
            Vec4::new(scale / aspect, 0.0, 0.0, 0.0),
            Vec4::new(0.0, scale, 0.0, 0.0),
            Vec4::new(0.0, 0.0, z, -1.0),
            Vec4::new(0.0, 0.0, near * z, 0.0),
        );
        projection * view(self.eye, self.forward(), self.roll)
    }

    pub fn center_block(&self) -> IVec2 {
        IVec2::new(
            (self.eye.x / BLOCK_SIZE).round() as i32,
            (self.eye.z / BLOCK_SIZE).round() as i32,
        )
    }

    pub fn key(&mut self, raw: &str, down: bool) {
        let key = raw.to_ascii_lowercase();
        if !down {
            self.keys.remove(&key);
            // NVFlightNavigator key-up (0x1401f71e0) clears the matching axis.
            match key.as_str() {
                "w" | "s" | "arrowup" | "arrowdown" => self.flight.input.x = 0.0,
                "a" | "d" | "arrowleft" | "arrowright" => self.flight.input.y = 0.0,
                " " | "space" | "x" | "c" => self.flight.input.z = 0.0,
                _ => {}
            }
            return;
        }
        // Key-down (0x1401f7080) sets the axis; the last key pressed wins.
        match key.as_str() {
            "w" | "arrowup" => self.flight.input.x = 1.0,
            "s" | "arrowdown" => self.flight.input.x = -1.0,
            "a" | "arrowleft" => self.flight.input.y = 1.0,
            "d" | "arrowright" => self.flight.input.y = -1.0,
            " " | "space" => self.flight.input.z = 1.0,
            "x" | "c" => self.flight.input.z = -1.0,
            _ => {}
        }
        if !self.keys.insert(key.clone()) {
            return;
        }
        match key.as_str() {
            "f1" => self.request(Navigation::Orbit),
            "f2" => self.request(Navigation::Flight),
            "f3" => self.request(Navigation::Autopilot),
            "0" => {
                self.mode = 0;
                self.wire = false;
                self.tessellate = true;
            }
            "1" => self.mode = 0,
            "2" => self.mode = 1,
            "3" => self.mode = 2,
            "6" => self.wire = !self.wire,
            "p" => self.show_metrics = !self.show_metrics,
            "7" => self.tessellate = false,
            "9" => self.tessellate = true,
            "j" => self.target_day = !self.target_day,
            "h" => self.headlight = !self.headlight,
            _ => {}
        }
    }

    pub fn release_all(&mut self) {
        self.keys.clear();
        self.flight.input = Vec3::ZERO;
    }

    /// Pointer motion as a fraction of the window size.
    pub fn look(&mut self, dx: f32, dy: f32) {
        match self.navigation {
            Navigation::Autopilot => return,
            Navigation::Flight => {
                // 0x1401f6f90: the original recentres the cursor and adds the
                // normalized offset to the turn rates.
                self.flight.yaw_rate += dx;
                self.flight.pitch_rate += dy * 2.0;
                return;
            }
            Navigation::Orbit => {}
        }
        self.yaw -= dx * 1280.0 * 0.003;
        self.pitch = (self.pitch - dy * 720.0 * 0.003).clamp(-1.48, 1.48);
        if self.navigation == Navigation::Orbit {
            self.eye = self.orbit_target - self.forward() * self.orbit_radius;
        }
    }

    pub fn zoom(&mut self, amount: f32) {
        if self.navigation == Navigation::Orbit {
            self.orbit_radius = (self.orbit_radius * (amount * 0.001).exp()).clamp(4.0, 800.0);
            self.eye = self.orbit_target - self.forward() * self.orbit_radius;
        }
    }

    /// Entering or leaving the autopilot fades the screen to black and back
    /// (fader at 0x3f0, speed 2, callback 0x1403886e0). Orbit and flight
    /// switch to each other at once (0x140385ae0, 0x140385e40).
    fn request(&mut self, target: Navigation) {
        if target == self.navigation && self.fade_target.is_none() {
            return;
        }
        if target == Navigation::Autopilot || self.navigation == Navigation::Autopilot {
            self.fade_target = Some(target);
        } else {
            self.switch_to(target);
        }
    }

    fn switch_to(&mut self, target: Navigation) {
        match target {
            Navigation::Orbit => {
                self.orbit_target = self.eye + self.forward() * self.orbit_radius;
                self.roll = 0.0;
            }
            Navigation::Flight => {
                // 0x14037ec20 copies the current pose into the flight navigator
                // and clears its turn rates and speeds (0x1401f7420). Leaving
                // the autopilot levels the flight pitch.
                let mut pitch = self.pitch + LOOK_PITCH_OFFSET;
                if self.navigation == Navigation::Autopilot {
                    pitch = LOOK_PITCH_OFFSET;
                }
                let flight = &mut self.flight;
                flight.position = self.eye;
                flight.yaw = self.yaw - std::f32::consts::PI;
                flight.move_pitch = pitch;
                flight.look_pitch = pitch;
                flight.yaw_rate = 0.0;
                flight.pitch_rate = 0.0;
                flight.forward_speed = 0.0;
                flight.side_speed = 0.0;
            }
            Navigation::Autopilot => {
                // 0x140386960 restarts the autocam spline at the camera pose.
                self.autocam_reset = Some((self.eye, self.forward()));
                self.roll = 0.0;
            }
        }
        self.navigation = target;
    }

    fn step_fade(&mut self, dt: f32) {
        let Some(target) = self.fade_target else {
            if self.fade > 0.0 {
                self.fade = (self.fade - FADE_SPEED * dt).max(0.0);
            }
            return;
        };
        self.fade += FADE_SPEED * dt;
        if self.fade >= 1.0 {
            self.fade = 1.0;
            self.fade_target = None;
            if target != self.navigation {
                self.switch_to(target);
            }
        }
    }

    /// The autopilot camera rides the autocam spline's car (the spline at
    /// the head of the traffic flock), looking along its path.
    pub fn ride(&mut self, position: Vec3, heading: Vec3) {
        if self.navigation != Navigation::Autopilot || heading.length_squared() < 1e-8 {
            return;
        }
        let heading = heading.normalize();
        self.eye = position;
        self.yaw = heading.x.atan2(heading.z);
        self.pitch = heading.y.clamp(-1.0, 1.0).asin();
        self.roll = 0.0;
    }

    pub fn step(&mut self, now: f64) {
        let real_dt = self
            .last_time
            .replace(now)
            .map_or(0.0, |last| (now - last).max(0.0));
        let dt = real_dt.min(0.1) as f32;
        self.dt = dt;
        self.time += dt;
        self.step_fade(dt);
        self.logo_slide = (self.logo_slide + GUI_FADER_SPEED * dt).min(1.0);
        let hint = self.navigation == Navigation::Flight && self.fade_target.is_none();
        let step = if hint {
            GUI_FADER_SPEED
        } else {
            -GUI_FADER_SPEED
        } * dt;
        self.message_slide = (self.message_slide + step).clamp(0.0, 1.0);
        let delta = if self.target_day { 1.0 } else { -1.0 };
        self.daylight = (self.daylight + dt * delta * 0.45).clamp(0.0, 1.0);
        if self.navigation == Navigation::Flight {
            if real_dt > 0.0 {
                self.flight.step(real_dt, self.keys.contains("shift"));
            }
            let flight = &self.flight;
            self.eye = flight.position + flight.bob();
            self.yaw = flight.yaw + std::f32::consts::PI;
            self.pitch = flight.look_pitch - LOOK_PITCH_OFFSET;
            self.roll = flight.camera_roll();
        }
    }
}

fn direction(yaw: f32, pitch: f32) -> Vec3 {
    let (s, c) = yaw.sin_cos();
    let (p, q) = pitch.sin_cos();
    Vec3::new(s * q, p, c * q)
}

pub fn view(eye: Vec3, direction: Vec3, roll: f32) -> Mat4 {
    let level = direction.cross(Vec3::Y).normalize();
    let level_up = level.cross(direction);
    let (s, c) = roll.sin_cos();
    let right = level * c + level_up * s;
    let up = level_up * c - level * s;
    Mat4::from_rows(
        right.extend(-right.dot(eye)),
        up.extend(-up.dot(eye)),
        (-direction).extend(direction.dot(eye)),
        Vec4::W,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(sim: &mut Simulation, seconds: f64, start: f64) -> f64 {
        let mut t = start;
        while t < start + seconds {
            t += 1.0 / 60.0;
            sim.step(t);
        }
        t
    }

    #[test]
    fn flight_keeps_startup_view_and_accelerates_to_cap() {
        let mut sim = Simulation::default();
        let (eye, yaw, pitch) = (sim.eye, sim.yaw, sim.pitch);
        let t = run(&mut sim, 0.05, 0.0);
        assert!((sim.yaw - yaw).abs() < 1e-4);
        assert!((sim.pitch - pitch).abs() < 1e-3);
        assert!(sim.eye.distance(eye) < 0.05);

        sim.key("w", true);
        run(&mut sim, 20.0, t);
        // forwardMaxSpeed 30 is reached and kept while W is held.
        assert!((sim.flight.forward_speed - FORWARD_MAX_SPEED).abs() < 1e-3);
        let travelled = Vec3::new(sim.eye.x - eye.x, 0.0, sim.eye.z - eye.z);
        assert!(
            travelled
                .normalize()
                .dot(Vec3::new(sim.forward().x, 0.0, sim.forward().z).normalize())
                > 0.99
        );
        sim.key("w", false);
        assert_eq!(sim.flight.input, Vec3::ZERO);
    }

    #[test]
    fn mouse_right_turns_right_and_banks() {
        let mut sim = Simulation::default();
        let before = sim.forward();
        sim.look(0.5, 0.0);
        run(&mut sim, 0.5, 0.0);
        let right = before.cross(Vec3::Y);
        assert!(sim.forward().dot(right) > 0.0);
        assert!(sim.flight.roll < 0.0);
        let up = view(Vec3::ZERO, sim.forward(), sim.roll).row(1).truncate();
        assert!(
            up.dot(right) > 0.0,
            "a right turn tips the view's up vector to the right"
        );
    }

    #[test]
    fn autopilot_fades_out_switches_and_fades_back() {
        let mut sim = Simulation::default();
        sim.key("f3", true);
        let t = run(&mut sim, 0.3, 0.0);
        assert_eq!(sim.navigation, Navigation::Flight);
        assert!(sim.fade > 0.4 && sim.fade < 0.7);
        let t = run(&mut sim, 0.25, t);
        assert_eq!(sim.navigation, Navigation::Autopilot);
        assert!(sim.autocam_reset.is_some());
        run(&mut sim, 0.6, t);
        assert_eq!(sim.fade, 0.0);
        // Orbit and flight switch without a fade.
        let mut sim = Simulation::default();
        sim.key("f1", true);
        assert_eq!(sim.navigation, Navigation::Orbit);
    }

    #[test]
    fn height_is_clamped_to_flight_band() {
        let mut sim = Simulation::default();
        sim.key("c", true);
        run(&mut sim, 60.0, 0.0);
        assert!(sim.flight.position.y >= MIN_HEIGHT - 1e-3);
        sim.key("c", false);
        sim.key(" ", true);
        run(&mut sim, 120.0, 60.0);
        assert!(sim.flight.position.y <= MAX_HEIGHT + 1e-3);
    }
}
