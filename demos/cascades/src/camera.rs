//! The NVSphericalNavigator camera: a look-at point, distance, yaw and pitch
//! (0x547030). The camera sits at look-at + R * (0, 0, distance) with
//! R = Ry(yaw) * Rx(pitch), looking down its -z.
use glam::{Mat4, Vec3};

use crate::scene::maya;

#[derive(Clone, Debug)]
pub struct Camera {
    pub look_at: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    /// +0x40, +0x44: angular velocity (yaw, pitch) left after a drag.
    pub spin: [f32; 2],
    pub fov: f32,
    pub near: f32,
    pub far: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            look_at: Vec3::ZERO,
            distance: 2.61,
            yaw: 0.0,
            pitch: 0.0,
            spin: [0.0; 2],
            fov: 0.85,
            near: 0.01,
            far: 400.0,
        }
    }
}

impl Camera {
    pub fn rotation(&self) -> Mat4 {
        maya([self.pitch, self.yaw, 0.0], [1.0; 3], [0.0; 3])
    }

    pub fn eye(&self) -> Vec3 {
        self.look_at
            + self
                .rotation()
                .transform_vector3(Vec3::new(0.0, 0.0, self.distance))
    }

    /// World to eye.
    pub fn view(&self) -> Mat4 {
        (Mat4::from_translation(self.eye()) * self.rotation()).inverse()
    }

    /// D3D clip space: depth 0 at near, 1 at far; the field of view is vertical.
    pub fn proj(&self, aspect: f32) -> Mat4 {
        let f = 1.0 / (self.fov * 0.5).tan();
        let (n, fa) = (self.near, self.far);
        Mat4::from_cols(
            glam::Vec4::new(f / aspect, 0.0, 0.0, 0.0),
            glam::Vec4::new(0.0, f, 0.0, 0.0),
            glam::Vec4::new(0.0, 0.0, fa / (n - fa), -1.0),
            glam::Vec4::new(0.0, 0.0, n * fa / (n - fa), 0.0),
        )
    }
}
