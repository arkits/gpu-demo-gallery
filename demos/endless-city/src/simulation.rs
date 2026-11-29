use std::collections::BTreeSet;

use glam::{IVec2, Mat4, Vec3, Vec4};

use crate::city::BLOCK_SIZE;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    Orbit,
    Flight,
    Autopilot,
}

pub struct Simulation {
    pub eye: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub time: f32,
    pub dt: f32,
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
    auto_distance: f32,
    auto_origin: Vec3,
    auto_axis: Vec3,
    orbit_target: Vec3,
    orbit_radius: f32,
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
            auto_distance: 0.0,
            auto_origin: eye,
            auto_axis: direction(yaw, 0.0),
            orbit_target: target,
            orbit_radius: radius,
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
        projection * view(self.eye, self.forward())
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
            return;
        }
        if !self.keys.insert(key.clone()) {
            return;
        }
        match key.as_str() {
            "f1" => {
                self.orbit_target = self.eye + self.forward() * self.orbit_radius;
                self.navigation = Navigation::Orbit;
            }
            "f2" => self.navigation = Navigation::Flight,
            "f3" => {
                self.auto_distance = 0.0;
                self.auto_origin = self.eye;
                self.auto_axis = direction(self.yaw, 0.0);
                self.navigation = Navigation::Autopilot;
            }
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
    }

    pub fn look(&mut self, dx: f32, dy: f32) {
        if self.navigation == Navigation::Autopilot {
            return;
        }
        self.yaw -= dx * 0.003;
        self.pitch = (self.pitch - dy * 0.003).clamp(-1.48, 1.48);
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

    fn update_auto(&mut self, blend: f32) {
        let d = self.auto_distance;
        let right = self.auto_axis.cross(Vec3::Y);
        let path = |d: f32| {
            let turn = 38.0 * (d * 0.011).sin() + 26.0 * (d * 0.004).sin();
            let lift = 27.0 * (d * 0.009).sin() + 16.0 * (d * 0.005).sin();
            self.auto_origin + self.auto_axis * d + right * turn + Vec3::Y * lift
        };
        let eye = path(d);
        self.eye = self.eye.lerp(eye, blend);
        let forward = (path(d + 50.0) - eye - Vec3::Y * 15.0).normalize();
        let desired = forward.x.atan2(forward.z);
        let turn = (desired - self.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        self.yaw += turn * blend;
        self.pitch += (forward.y.asin() - self.pitch) * blend;
    }

    pub fn step(&mut self, now: f64) {
        let dt = self
            .last_time
            .replace(now)
            .map_or(0.0, |last| (now - last).clamp(0.0, 0.1)) as f32;
        self.dt = dt;
        self.time += dt;
        let delta = if self.target_day { 1.0 } else { -1.0 };
        self.daylight = (self.daylight + dt * delta * 0.45).clamp(0.0, 1.0);
        if self.navigation == Navigation::Autopilot {
            self.auto_distance += dt * 40.0;
            self.update_auto(1.0 - (-dt * 2.6).exp());
        } else if self.navigation == Navigation::Flight {
            let pressed = |key: &str, alternate: &str| {
                f32::from(self.keys.contains(key) || self.keys.contains(alternate))
            };
            let forward = self.forward();
            let right = forward.cross(Vec3::Y).normalize();
            let velocity = forward * (pressed("w", "arrowup") - pressed("s", "arrowdown"))
                + right * (pressed("d", "arrowright") - pressed("a", "arrowleft"))
                + Vec3::Y * (pressed(" ", "space") - pressed("x", "c"));
            let speed = if self.keys.contains("shift") {
                95.0
            } else {
                40.0
            };
            self.eye += velocity.clamp_length_max(1.0) * dt * speed;
            self.eye.y = self.eye.y.clamp(-3.0, 640.0);
        }
    }
}

fn direction(yaw: f32, pitch: f32) -> Vec3 {
    let (s, c) = yaw.sin_cos();
    let (p, q) = pitch.sin_cos();
    Vec3::new(s * q, p, c * q)
}

pub fn view(eye: Vec3, direction: Vec3) -> Mat4 {
    let right = direction.cross(Vec3::Y).normalize();
    let up = right.cross(direction);
    Mat4::from_rows(
        right.extend(-right.dot(eye)),
        up.extend(-up.dot(eye)),
        (-direction).extend(direction.dot(eye)),
        Vec4::W,
    )
}
