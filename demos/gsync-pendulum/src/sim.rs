use glam::{Mat4, Vec3, camera::rh};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sync {
    #[default]
    Off,
    Fixed,
    Variable,
}

#[derive(Clone, Copy)]
pub struct Sample {
    pub time: f64,
    pub tear: f32,
}

pub struct Simulation {
    pub sync: Sync,
    pub min_fps: f32,
    pub max_fps: f32,
    pub spin: f32,
    pub zoom_enabled: bool,
    pub pattern: bool,
    pub signs: bool,
    pub supersample: bool,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    origin: Option<f64>,
    last: Option<f64>,
    sample: f64,
    next: f64,
    pub fps: f32,
    pub frame: u32,
    pub reset_at: f64,
}

impl Default for Simulation {
    fn default() -> Self {
        Self {
            sync: Sync::Off,
            min_fps: 35.0,
            max_fps: 50.0,
            spin: 0.0,
            zoom_enabled: false,
            pattern: false,
            signs: false,
            supersample: true,
            yaw: 0.0,
            pitch: 0.0,
            distance: 13.28,
            origin: None,
            last: None,
            sample: 0.0,
            next: 0.0,
            fps: 0.0,
            frame: 0,
            reset_at: 0.0,
        }
    }
}

impl Simulation {
    pub fn advance(&mut self, now: f64, refresh: f64) -> Option<Sample> {
        let now = (now - *self.origin.get_or_insert(now)).max(0.0);
        let dt = self
            .last
            .replace(now)
            .map_or(0.0, |last| (now - last).clamp(0.0, 0.1));
        self.yaw = (self.yaw + self.spin * dt as f32).rem_euclid(std::f32::consts::TAU);
        if now + 0.000_001 < self.next {
            return None;
        }
        let first = self.frame == 0;
        let mut sample = now;
        if !first && now - self.next < 0.15 {
            sample = self.next;
            while now >= sample + self.pacing_interval(sample, refresh) {
                sample += self.pacing_interval(sample, refresh);
            }
        }
        let interval = self.interval(sample);
        self.fps = (1.0 / interval) as f32;
        self.sample = sample;
        self.next = sample + self.pacing_interval(sample, refresh);
        self.frame = self.frame.wrapping_add(1);
        let tear = if self.sync == Sync::Off && !first && dt > 0.0 {
            (1.0 - (now - sample) / refresh).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        Some(Sample { time: sample, tear })
    }

    fn interval(&self, time: f64) -> f64 {
        let t = (1.0 + time.sin()) * 0.5;
        t / f64::from(self.min_fps) + (1.0 - t) / f64::from(self.max_fps)
    }

    fn pacing_interval(&self, time: f64, refresh: f64) -> f64 {
        let interval = self.interval(time);
        // The fixed-refresh comparison uses a double-buffered display.
        if self.sync == Sync::Fixed {
            (interval / refresh).ceil().max(1.0) * refresh
        } else {
            interval
        }
    }

    pub fn set_sync(&mut self, sync: Sync) {
        self.sync = sync;
        self.next = self.sample;
    }

    pub fn current_sample(&self) -> Sample {
        Sample {
            time: self.sample,
            tear: 0.0,
        }
    }

    pub fn pose(&self, aspect: f32) -> (Mat4, Vec3) {
        let (s, c) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let center = Vec3::new(0.0, 5.0, 0.0);
        let eye = center + Vec3::new(s * cp, -sp, c * cp) * self.distance;
        let view = rh::view::look_at_mat4(eye, center, Vec3::Y);
        (
            rh::proj::directx::perspective(0.8, aspect, 1.0, 1000.0) * view,
            eye,
        )
    }

    pub fn angle(&self, time: f64) -> f32 {
        (((time - self.reset_at).max(0.0) * 0.9).cos() * 0.5) as f32
    }

    pub fn bar(&self, time: f64) -> f32 {
        ((time - self.reset_at).max(0.0) * 0.9 / std::f64::consts::PI).fract() as f32
    }

    pub fn rates(&mut self, low: f32, high: f32) {
        if low.is_finite() && high.is_finite() {
            self.min_fps = low.clamp(20.0, 240.0);
            self.max_fps = high.clamp(self.min_fps, 240.0);
        }
    }

    pub fn look(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.004;
        self.pitch = (self.pitch - dy * 0.004).clamp(-1.4, 1.4);
    }

    pub fn zoom(&mut self, delta: f32) {
        if self.zoom_enabled {
            self.distance = (self.distance * (delta * 0.0015).exp()).clamp(4.0, 80.0);
        }
    }

    pub fn command(&mut self, command: &str) {
        match command {
            "off" => self.set_sync(Sync::Off),
            "fixed" => self.set_sync(Sync::Fixed),
            "variable" => self.set_sync(Sync::Variable),
            "40" => self.rates(40.0, 40.0),
            "50" => self.rates(50.0, 50.0),
            "60" => self.rates(60.5, 60.5),
            "40–60" => self.rates(40.0, 60.5),
            "35–50" => self.rates(35.0, 50.0),
            "focus" => {
                self.spin = 0.0;
                self.yaw = 0.0;
                self.pitch = 0.0;
                self.distance = 13.28;
            }
            "orbit" => {
                self.spin = 0.5;
                self.pitch = -0.13;
                self.distance = 24.0;
                self.zoom_enabled = true;
            }
            "sign" => self.signs = !self.signs,
            "reset" => self.reset_at = self.sample,
            "pattern" => self.pattern = !self.pattern,
            "zoom" => self.zoom_enabled = !self.zoom_enabled,
            "samples" => self.supersample = !self.supersample,
            "spin-down" => self.spin = (self.spin - 0.1).max(0.0),
            "spin-up" => self.spin = (self.spin + 0.1).min(1.5),
            _ => {}
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn key(&mut self, key: &str) {
        self.command(match key {
            "1" => "off",
            "2" => "fixed",
            "3" => "variable",
            "4" => "40",
            "5" => "50",
            "6" => "60",
            "7" => "40–60",
            "8" => "35–50",
            "0" => "sign",
            "[" => "spin-down",
            "]" => "spin-up",
            " " => "reset",
            "f" | "F" => "focus",
            "o" | "O" => "orbit",
            "t" | "T" => "pattern",
            "m" | "M" => "zoom",
            "s" | "S" => "samples",
            _ => return,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_period_moves_between_frame_rate_limits() {
        let sim = Simulation::default();
        assert!((1.0 / sim.interval(std::f64::consts::FRAC_PI_2) - 35.0).abs() < 1e-6);
        assert!((1.0 / sim.interval(3.0 * std::f64::consts::FRAC_PI_2) - 50.0).abs() < 1e-6);
    }

    #[test]
    fn comparison_modes_differ_in_pacing_and_tearing() {
        let refresh = 1.0 / 60.0;
        for (mode, period) in [
            (Sync::Off, 1.0 / 40.0),
            (Sync::Variable, 1.0 / 40.0),
            (Sync::Fixed, 2.0 * refresh),
        ] {
            let mut sim = Simulation::default();
            sim.rates(40.0, 40.0);
            sim.set_sync(mode);
            assert_eq!(sim.advance(0.0, refresh).unwrap().time, 0.0);
            assert!(sim.advance(refresh, refresh).is_none());
            let frame = sim.advance(2.0 * refresh, refresh).unwrap();
            assert!((frame.time - period).abs() < 1e-6);
            assert_eq!(frame.tear > 0.0, mode == Sync::Off);
        }
    }

    #[test]
    fn reset_restores_swing_and_test_bar_phase() {
        let mut sim = Simulation::default();
        sim.advance(0.0, 1.0 / 60.0);
        sim.advance(1.0, 1.0 / 60.0);
        sim.command("reset");
        assert_eq!(sim.angle(sim.reset_at), 0.5);
        assert_eq!(sim.bar(sim.reset_at), 0.0);
    }
}
