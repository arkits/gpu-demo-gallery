//! The ship's rigid body (`DAT_005c33f8`, constructor `FUN_00426ec0`): eight points on
//! the hull feel the water, ten small steps a frame.
use glam::Vec3;

use crate::ocean::Ocean;

#[derive(Clone, Debug)]
pub struct Ship {
    /// +0: position; z is set by the program from the distance sailed.
    pub pos: Vec3,
    /// +0xc: pitch, yaw, roll (radians), turned in Maya's yxz order about `com`.
    pub angle: Vec3,
    /// +0x18
    pub spin: Vec3,
    /// +0x24: center of mass in ship space.
    pub com: Vec3,
    /// +0x30: the hull's middle in ship space.
    pub hull: Vec3,
    /// +0x3c
    pub depth: f32,
    /// +0x44, +0x48: length and width the samples spread over.
    pub length: f32,
    pub width: f32,
    /// +0x50
    pub mass: f32,
    /// +0x54
    pub drag: f32,
    /// +0x58
    pub spin_drag: Vec3,
    /// +0x64
    pub bow_lift: f32,
    /// +0x68
    pub scale: f32,
    /// +0x6c
    pub water_drag: f32,
    /// +0x70
    pub vel: Vec3,
    // Derived by FUN_00426dd0.
    gravity: f32,
    inertia: f32,
    buoyancy: f32,
    pitch_inertia: f32,
    roll_inertia: f32,
    damping: f32,
}

impl Default for Ship {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            angle: Vec3::ZERO,
            spin: Vec3::ZERO,
            com: Vec3::new(0.0, -40.0, -300.0),
            hull: Vec3::new(0.0, -40.0, -250.0),
            depth: 70.0,
            length: 240.0,
            width: 50.0,
            mass: 1.0,
            drag: 0.1,
            spin_drag: Vec3::new(0.1, 1.0, 0.5),
            bow_lift: 20.0,
            scale: 1.0,
            water_drag: 1.0,
            vel: Vec3::ZERO,
            gravity: 0.107_692_31,
            inertia: 1_710_000.0,
            buoyancy: 0.0,
            pitch_inertia: 0.0,
            roll_inertia: 0.0,
            damping: 0.0,
        }
    }
}

/// The sliders that drive the body (`FUN_0041a1a0`), each 0 to 1.
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    pub universe_scale: f32,
    pub water_dampening: f32,
    pub com_y: f32,
    pub com_z: f32,
    pub depth: f32,
    pub mass: f32,
    pub rot_damp: f32,
}

impl Ship {
    pub fn tune(&mut self, t: &Tuning) {
        self.water_drag = t.water_dampening * 5.0;
        self.scale = t.universe_scale + t.universe_scale + 0.001;
        self.com.y = (t.com_y - 0.5) * 100.0 - 40.0;
        self.com.z = (t.com_z - 0.5) * 600.0 - 300.0;
        self.depth = (t.depth - 0.5) * 100.0 + 70.0;
        self.mass = (t.mass - 0.5) * 1.99 + 1.0;
        self.spin_drag.z = t.rot_damp * 5.0;
    }

    /// `FUN_00426dd0`
    fn prepare(&mut self) {
        let s = self.scale;
        self.gravity = s * 0.107_692_31;
        self.inertia = s * self.mass * s * s * 1.71e6;
        self.buoyancy = self.gravity * self.gravity * 8.232e8;
        let rest = self.inertia - self.inertia * 0.03;
        let tip = self.inertia * 0.03 * 1199.988;
        self.pitch_inertia = rest * 28764.584 + tip;
        self.roll_inertia = rest * 5262.5 + tip;
        self.damping = self.water_drag * s * s * s * 200000.0;
    }

    /// `FUN_004278f0`: `z` is where the program has sailed to, `dt` the real (unscaled)
    /// frame time.
    pub fn step(&mut self, ocean: &Ocean, z: f32, dt: f32) {
        self.prepare();
        let dt = dt.clamp(1e-7, 0.1);
        for _ in 0..10 {
            self.pos.z = z;
            let (lin, ang) = self.forces(ocean, z);
            let h = dt * 0.1;
            // FUN_004270b0
            self.pos += self.vel * h + lin * 0.5 * h * h;
            self.vel += lin * h;
            self.angle += self.spin * h + ang * 0.5 * h * h;
            self.spin += ang * h;
        }
    }

    /// `FUN_00427690`: gravity, the eight samples' average, drag.
    fn forces(&self, ocean: &Ocean, z: f32) -> (Vec3, Vec3) {
        let mut lin = Vec3::new(0.0, -(9.8 / self.gravity), 0.0);
        let mut sum = [0.0f32; 6];
        for i in 0..2 {
            for j in 0..4 {
                let a = (i as f32 + 0.5) * self.length * 0.5;
                let b = (j as f32 + 0.5) * self.width * 0.25;
                let f = self.sample(ocean, a, b, z);
                for k in 0..6 {
                    sum[k] += f[k];
                }
            }
        }
        let mut ang = Vec3::new(sum[3], sum[4], sum[5]) * 0.125;
        lin += Vec3::new(sum[0], sum[1], sum[2]) * 0.125;
        lin -= self.vel * self.drag;
        ang -= self.spin_drag * self.spin;
        (lin, ang)
    }

    /// `FUN_00427270`: four points at `a` fore and aft of the center of mass and `b`
    /// to each side, turned by pitch (x) and roll (z); their depth in the water lifts
    /// and turns the hull.
    fn sample(&self, ocean: &Ocean, a: f32, b: f32, z: f32) -> [f32; 6] {
        let (s0, c0) = self.angle.x.sin_cos();
        let (s2, c2) = self.angle.z.sin_cos();
        let f8 = (self.hull.z - self.com.z) + a;
        let cb = c2 * b;
        let p1 = Vec3::new(-cb, -(f8 * s0 + b * s2 * c0), f8 * c0 - b * s2 * s0);
        let p2 = Vec3::new(cb, b * s2 * c0 - f8 * s0, b * s2 * s0 + f8 * c0);
        let p3 = Vec3::new(-cb, f8 * s0 - b * s2 * c0, -(b * s2 * s0 + f8 * c0));
        let p4 = Vec3::new(cb, f8 * s0 + b * s2 * c0, b * s2 * s0 - f8 * c0);
        let water = |p: Vec3| ocean.height_at(p.x + self.hull.x, p.z + self.com.z + z);
        let (h1, h2, h3, h4) = (water(p1), water(p2), water(p3), water(p4));
        let lift = (self.hull.z - self.com.z) * 0.0666 + (a / self.length) * self.bow_lift;
        let sub =
            |h: f32, y: f32, l: f32| (h - self.pos.y + self.depth + l - y).clamp(0.0, self.depth);
        let w1 = sub(h1, p1.y, lift);
        let w2 = sub(h2, p2.y, lift);
        let w3 = sub(h3, p3.y, -lift);
        let w4 = sub(h4, p4.y, -lift);
        let front = (w2 + w1) * 0.5;
        let back = (w3 + w4) * 0.5;
        let left = (w3 + w1) * 0.5;
        let right = (w4 + w2) * 0.5;
        let turn = f8 * self.spin.x * c0;
        // FUN_00426d70: water resists the hull moving down into it.
        let damp = |sub: f32, v: f32| {
            if v >= 0.0 {
                0.0
            } else {
                -(sub.min(30.0) * self.damping * v)
            }
        };
        let df = damp(front, self.vel.y - turn);
        let db = damp(back, turn + self.vel.y);
        [
            0.0,
            ((db + df) * 0.5 + (right + left + back + front) * 0.25 * self.buoyancy) / self.inertia,
            0.0,
            (((db - df) * 0.5 + (back - front) * self.buoyancy * 0.25) / self.pitch_inertia) * f8,
            0.0,
            (((right - left) * self.buoyancy * 0.25) / self.roll_inertia) * b,
        ]
    }
}
