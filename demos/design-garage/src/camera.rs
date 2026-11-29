//! Navigation of CustomCameraManipulator (DesignGarage.exe 0x405800-0x407180) on top of
//! nvsg::Camera semantics: the camera looks down -Z with +Y up, `orbit` turns the position
//! about the target point at the target distance, `rotate` turns the orientation.

use glam::{Quat, Vec3};

use crate::session::View;

/// nvui::CameraManipulator defaults (scenix8 0x10229400): speed 0.001, speed factor 2.
pub const SPEED: f32 = 0.001;
pub const SPEED_FACTOR: f32 = 2.0;
/// Qt reports 120 units per wheel notch (WHEEL_DELTA).
pub const WHEEL_TICKS: f32 = 120.0;

impl View {
    pub fn right(&self) -> Vec3 {
        self.dir.cross(self.up).normalize()
    }

    fn axis(&self, a: Vec3, camera_relative: bool) -> Vec3 {
        if camera_relative {
            (self.right() * a.x + self.up * a.y - self.dir * a.z).normalize()
        } else {
            a
        }
    }

    /// nvsg::Camera::rotate.
    pub fn rotate(&mut self, axis: Vec3, angle: f32, camera_relative: bool) {
        let q = Quat::from_axis_angle(self.axis(axis, camera_relative), angle);
        self.dir = (q * self.dir).normalize();
        self.up = (q * self.up).normalize();
    }

    /// nvsg::Camera::orbit: rotate about the point `target_dist` ahead.
    pub fn orbit(&mut self, axis: Vec3, target_dist: f32, angle: f32, camera_relative: bool) {
        let q = Quat::from_axis_angle(self.axis(axis, camera_relative), angle);
        let target = self.eye + self.dir * target_dist;
        self.eye = target + q * (self.eye - target);
        self.dir = (q * self.dir).normalize();
        self.up = (q * self.up).normalize();
    }

    /// 0x405800: dolly by `delta` along the view direction; focus follows (clamped to 2f).
    pub fn dolly(&mut self, delta: f32) {
        self.eye += self.dir * delta;
        let f = self.lens.focal_length;
        self.lens.focus = (self.lens.focus - delta).max(f + f);
        self.target_dist -= delta;
    }

    pub fn target(&self) -> Vec3 {
        self.eye + self.dir * self.target_dist
    }
}

/// Normalized window coordinates as the manipulator computes them: x in [-1, 1] left to right,
/// y in [-1, 1] bottom to top.
pub fn ndc(x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
    let (hw, hh) = (w * 0.5, h * 0.5);
    ((x - hw) / hw, (hh - y) / hh)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Drag {
    Orbit,
    Pan,
    Truck,
    Roll,
    Dolly,
}

pub struct Manipulator {
    pub speed: f32,
    pub drag: Option<Drag>,
    pub last: (f32, f32),
}

impl Default for Manipulator {
    fn default() -> Self {
        Manipulator {
            speed: SPEED,
            drag: None,
            last: (0.0, 0.0),
        }
    }
}

impl Manipulator {
    /// Apply a mouse move during a drag; returns true when the camera changed.
    pub fn motion(&mut self, v: &mut View, x: f32, y: f32, w: f32, h: f32) -> bool {
        let Some(drag) = self.drag else {
            self.last = (x, y);
            return false;
        };
        let (x0, y0) = ndc(self.last.0, self.last.1, w, h);
        let (x1, y1) = ndc(x, y, w, h);
        let dy_px = self.last.1 - y;
        self.last = (x, y);
        if (x1 - x0).abs() < f32::EPSILON && (y1 - y0).abs() < f32::EPSILON {
            return false;
        }
        match drag {
            // 0x4061f0: orbit about world Y, then camera X, 90 degrees per half window.
            Drag::Orbit => {
                let (dx, dy) = (x1 - x0, y1 - y0);
                v.orbit(
                    Vec3::Y,
                    v.target_dist,
                    -dx * std::f32::consts::FRAC_PI_2,
                    false,
                );
                v.orbit(
                    Vec3::X,
                    v.target_dist,
                    dy * std::f32::consts::FRAC_PI_2,
                    true,
                );
            }
            // 0x405da0: turn in place (moves the pivot with the view).
            Drag::Pan => {
                v.rotate(Vec3::Y, -(x1 - x0), false);
                v.rotate(Vec3::X, y1 - y0, true);
            }
            // 0x405fa0: roll by the change of the pointer's angle about the window centre.
            Drag::Roll => {
                let a0 = y0.atan2(x0);
                let a1 = y1.atan2(x1);
                let mut d = a1 - a0;
                if d > std::f32::consts::PI {
                    d -= 2.0 * std::f32::consts::PI;
                } else if d < -std::f32::consts::PI {
                    d += 2.0 * std::f32::consts::PI;
                }
                v.rotate(Vec3::Z, -d, true);
            }
            // 0x4066b0: move camera and pivot in the view plane so the grabbed point follows
            // the pointer at the target distance.
            Drag::Truck => {
                let half_h = (v.lens.fov(w / h) * 0.5).tan() * v.target_dist;
                let half_w = half_h * w / h;
                let r = v.right();
                v.eye -= r * (x1 - x0) * half_w + v.up * (y1 - y0) * half_h;
            }
            Drag::Dolly => {
                let delta = self.speed * v.target_dist * dy_px;
                v.dolly(delta);
            }
        }
        true
    }

    /// 0x405800: wheel dolly; shift = x4, ctrl = x0.25.
    pub fn wheel(&mut self, v: &mut View, notches: f32, shift: bool, ctrl: bool) {
        let mult = if shift {
            4.0
        } else if ctrl {
            0.25
        } else {
            1.0
        };
        let delta = self.speed * mult * v.target_dist * notches * WHEEL_TICKS;
        v.dolly(delta);
    }
}
