//! What HumanHead.exe adds to the viewer: the camera's Maya navigator and the model and light
//! navigators, the six presets, the spin, the 60-second preset change, keys and the menu
//! callbacks. Addresses are of HumanHead.exe.
use crate::math::{Mat4, Vec3};
use crate::scene::Scene;

/// NVMayaNavigator (`0x41bb30`) as `0x413080` sets it up for `mainCam`.
#[derive(Debug, Clone)]
pub struct Orbit {
    pub look_at: Vec3,
    /// +0x18, +0x1c: turn per window width / height, in half turns.
    pub turn: [f32; 2],
    /// +0x20: the pan and dolly scale.
    pub scale: f32,
    pub min_dist: f32,
    pub max_dist: f32,
    pub min_pitch: f32,
    pub max_pitch: f32,
    pub pitch: f32,
    pub yaw: f32,
    pub dist: f32,
    /// +0x58, +0x5c.
    pub pan: f32,
    pub dolly: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Orbit {
            look_at: [0.0, 0.0, 50.0],
            turn: [-1.4, -1.4],
            scale: 50.0,
            min_dist: 0.0,
            max_dist: 1.0e9,
            min_pitch: -std::f32::consts::FRAC_PI_2,
            max_pitch: std::f32::consts::FRAC_PI_2,
            pitch: 0.0,
            yaw: 1.5,
            dist: 500.0,
            pan: 3.1,
            dolly: 3.3,
        }
    }
}

fn wrap(a: f32) -> f32 {
    // 0x4233f0: outside [-2π, 2π) take away whole turns (truncating).
    const T: f32 = 6.2831855;
    if !(-T..T).contains(&a) {
        a - ((a * 0.15915494) as i32) as f32 * T
    } else {
        a
    }
}

fn rot(pitch: f32, yaw: f32) -> Mat4 {
    Mat4::euler(0, [pitch, yaw, 0.0])
}

impl Orbit {
    /// UpdateTransform (`0x4233f0`): clamps, then sets the camera transform's rotation to
    /// (pitch, yaw, 0) and its translation to look-at + R·(0, 0, dist).
    pub fn apply(&mut self, scene: &mut Scene, t: usize) {
        self.pitch = wrap(self.pitch);
        self.yaw = wrap(self.yaw);
        self.pitch = self.pitch.max(self.min_pitch).min(self.max_pitch);
        self.dist = self.dist.max(self.min_dist).min(self.max_dist);
        let tr = &mut scene.transforms[t];
        tr.rotation = [self.pitch, self.yaw, 0.0];
        let off = Mat4::euler(tr.order, tr.rotation).vector([0.0, 0.0, self.dist]);
        tr.translation = [
            off[0] + self.look_at[0],
            off[1] + self.look_at[1],
            off[2] + self.look_at[2],
        ];
    }

    /// A drag (`0x424030`) by (dx, dy) window fractions with buttons left, middle, right.
    pub fn drag(&mut self, dx: f32, dy: f32, b: [bool; 3]) {
        let mode = match b {
            [true, true, _] => 1,
            [true, false, _] => 2,
            [false, true, _] => 3,
            [false, false, true] => 1,
            _ => 0,
        };
        let r = rot(self.pitch, self.yaw);
        match mode {
            1 => {
                let d = dy - dx;
                self.dist += d * self.dolly * self.scale;
                if self.dist < self.min_dist {
                    let v = r.vector([0.0, 0.0, self.pan * d * self.scale]);
                    for (a, b) in self.look_at.iter_mut().zip(v) {
                        *a += b;
                    }
                }
            }
            2 => {
                self.pitch += self.turn[1] * dy * std::f32::consts::PI;
                self.yaw += dx * std::f32::consts::PI * self.turn[0];
            }
            3 => {
                let v = r.vector([self.scale * self.pan * -dx, self.pan * dy * self.scale, 0.0]);
                for (a, b) in self.look_at.iter_mut().zip(v) {
                    *a += b;
                }
            }
            _ => {}
        }
    }
}

/// One preset (`0x40ce50`, `0x40d0b0`, `0x40d2f0`, `0x40d560`, `0x40d7c0`, `0x40da30`).
pub struct Preset {
    /// DAT_005434c0, DAT_00543000, DAT_0054b840.
    pub speed: f32,
    pub spin: u32,
    pub angle: f32,
    pub dist: f32,
    pub pitch: f32,
    pub yaw: f32,
    pub look_at: Vec3,
    pub head: Vec3,
    pub light0: Vec3,
    pub light2: Vec3,
    pub color0: Vec3,
    pub color2: Vec3,
    pub ambient: f32,
    pub background: f32,
}

pub const PRESETS: [Preset; 6] = [
    Preset {
        speed: 0.1,
        spin: 1,
        angle: 2.50094,
        dist: 770.81,
        pitch: -0.031743,
        yaw: 2.50094,
        look_at: [-10.0144, -10.0163, -10.0433],
        head: [0.2, 2.55, 0.0],
        light0: [-0.79, -1.692, 0.0],
        light2: [-0.78, 2.029, 0.0],
        color0: [0.8; 3],
        color2: [0.7; 3],
        ambient: 0.426,
        background: 0.35,
    },
    Preset {
        speed: 0.25,
        spin: 2,
        angle: 0.729,
        dist: 656.766,
        pitch: -0.045775,
        yaw: 2.56145,
        look_at: [-2.94039, -2.08949, -4.92797],
        head: [0.0, 2.55, 0.0],
        light0: [-0.933, 0.729, 0.0],
        light2: [-0.78, 2.029, 0.0],
        color0: [1.0; 3],
        color2: [0.0; 3],
        ambient: 0.0,
        background: 0.0,
    },
    Preset {
        speed: 0.1,
        spin: 1,
        angle: 0.089264,
        dist: 689.655,
        pitch: -0.030428,
        yaw: 0.089264,
        look_at: [0.449235, 3.27043, -9.36888],
        head: [0.0, 0.121, 0.0],
        light0: [-0.7, -1.089, 0.0],
        light2: [-0.88, -4.81, 0.0],
        color0: [0.35, 0.36, 0.366],
        color2: [0.59, 0.6, 0.62],
        ambient: 1.7,
        background: 0.495,
    },
    Preset {
        speed: 0.1,
        spin: 1,
        angle: -1.69,
        dist: 865.845,
        pitch: 0.175969,
        yaw: -2.0913,
        look_at: [7.61013, 3.79346, 27.5401],
        head: [0.367, -1.69, 0.0],
        light0: [-0.739, -2.527, 0.0],
        light2: [-0.51, -0.124, 0.0],
        color0: [0.78; 3],
        color2: [0.78; 3],
        ambient: 0.047,
        background: 0.322,
    },
    Preset {
        speed: 0.25,
        spin: 2,
        angle: -1.69,
        dist: 748.858,
        pitch: 0.264706,
        yaw: 0.445042,
        look_at: [-0.918945, 10.7875, 4.50247],
        head: [0.261, -0.004, 0.0],
        light0: [-0.573, -1.696, 0.0],
        light2: [-0.771, -3.607, 0.0],
        color0: [0.81; 3],
        color2: [0.584, 0.777, 0.927],
        ambient: 0.326,
        background: 0.175,
    },
    Preset {
        speed: 0.25,
        spin: 2,
        angle: -2.095,
        dist: 760.015,
        pitch: 0.257776,
        yaw: 0.011794,
        look_at: [1.13184, 14.8323, -3.33902],
        head: [0.276, -0.014, 0.0],
        light0: [-0.382, -2.095, 0.0],
        light2: [0.284, -0.191, 0.0],
        color0: [0.49; 3],
        color2: [0.442, 0.487, 0.528],
        ambient: 0.045,
        background: 0.14,
    },
];

/// MSVC's rand (the demo never seeds it, so it starts from 1).
#[derive(Debug, Clone)]
pub struct Rand(pub u32);

impl Rand {
    pub fn rand(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(214013).wrapping_add(2531011);
        (self.0 >> 16) & 0x7fff
    }
}

/// Which transform the mouse turns (`0x40ddf0`... set the viewer's navigator).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nav {
    Camera,
    Model,
    Light1,
    Light2,
}

pub struct Demo {
    pub orbit: Orbit,
    pub nav: Nav,
    pub spin_on: bool,
    pub speed: f32,
    pub spin: u32,
    pub angle: f32,
    pub rand: Rand,
    /// Wall time of the last preset change.
    pub last_preset: f64,
    /// The original adds 0.033 to its clocks once a frame; the port steps it 30 times a
    /// second [I: the demo ran near 30 fps on the GeForce 8800 Ultra].
    pub step_at: f64,
    /// Key 0–5 (`0x411eb0`): what the final pass shows.
    pub view: u32,
    pub cam: usize,
    pub head: usize,
    pub light0: usize,
    pub light2: usize,
}

/// Index of a named transform, or an error.
fn tr(s: &Scene, n: &str) -> Result<usize, crate::Error> {
    s.transform(n)
        .ok_or_else(|| format!("no transform {n}").into())
}

impl Demo {
    pub fn new(scene: &mut Scene) -> Result<Demo, crate::Error> {
        let mut d = Demo {
            orbit: Orbit::default(),
            nav: Nav::Camera,
            spin_on: false,
            speed: 0.0333333,
            spin: 0,
            angle: 0.0,
            rand: Rand(1),
            last_preset: 0.0,
            step_at: 0.0,
            view: 0,
            cam: tr(scene, "mainCam")?,
            head: tr(scene, "rotateHead")?,
            light0: tr(scene, "rotatePointLight0")?,
            light2: tr(scene, "rotatePoint2")?,
        };
        d.orbit.apply(scene, d.cam);
        Ok(d)
    }

    /// Applies preset `i` (0–5).
    pub fn preset(&mut self, scene: &mut Scene, i: usize) {
        let p = &PRESETS[i];
        self.speed = p.speed;
        self.spin = p.spin;
        self.spin_on = true;
        self.angle = p.angle;
        self.orbit.dist = p.dist;
        self.orbit.pitch = p.pitch;
        self.orbit.yaw = p.yaw;
        self.orbit.look_at = p.look_at;
        self.orbit.apply(scene, self.cam);
        scene.transforms[self.head].rotation = p.head;
        scene.transforms[self.light0].rotation = p.light0;
        scene.transforms[self.light2].rotation = p.light2;
        for (name, c) in [
            ("PointLightShape0", p.color0),
            ("PointLightShape2", p.color2),
        ] {
            if let Some(l) = scene.light(name) {
                scene.lights[l].color = c;
            }
        }
        ambient(scene, p.ambient);
        background(scene, p.background);
        waxy(scene, 0.5);
        scene.set_float("threeLayerSkin_f", "s_chromeAmount", [0.0; 4]);
    }

    /// The spin (`0x40ebd0`): mode 0 turns the head, 1 the camera, 2 light 1, about y.
    fn turn(&mut self, scene: &mut Scene) {
        match self.spin {
            0 => scene.transforms[self.head].rotation[1] = self.angle,
            1 => {
                self.orbit.yaw = self.angle;
                self.orbit.apply(scene, self.cam);
            }
            2 => scene.transforms[self.light0].rotation[1] = self.angle,
            _ => {}
        }
    }

    /// Once a frame of the original (`0x40ed90`), at wall time `now`.
    pub fn step(&mut self, scene: &mut Scene, now: f64) {
        if self.spin_on {
            self.angle = (0.033 * self.speed as f64 + self.angle as f64) as f32;
            self.turn(scene);
        }
        if now - self.last_preset > 60.0 {
            let i = (self.rand.rand() % 6) as usize;
            self.preset(scene, i);
            self.last_preset = now;
        }
    }

    /// Steps the frame clock to wall time `now`.
    pub fn update(&mut self, scene: &mut Scene, now: f64) {
        if self.step_at == 0.0 {
            self.step_at = now;
            self.last_preset = now;
        }
        let mut n = 0;
        while now >= self.step_at && n < 8 {
            self.step(scene, self.step_at);
            self.step_at += 1.0 / 30.0;
            n += 1;
        }
        if now > self.step_at {
            self.step_at = now;
        }
    }

    /// A drag of the active navigator.
    pub fn drag(&mut self, scene: &mut Scene, dx: f32, dy: f32, b: [bool; 3]) {
        if !(b[0] || b[1] || b[2]) {
            return;
        }
        let t = match self.nav {
            Nav::Camera => {
                self.orbit.drag(dx, dy, b);
                self.orbit.apply(scene, self.cam);
                return;
            }
            Nav::Model => self.head,
            Nav::Light1 => self.light0,
            Nav::Light2 => self.light2,
        };
        // NVEugNavigator (0x402490): x by twice the drag's height, y by twice its width.
        let r = &mut scene.transforms[t].rotation;
        r[0] += 2.0 * dy;
        r[1] += 2.0 * dx;
    }
}

/// ambient_cb (`0x40ca70`) and the presets' `0x40ca10`: s_envAmount = 0.2·v for the skin and
/// the texture-space light.
pub fn ambient(scene: &mut Scene, v: f32) {
    let a = (0.2f64 * v.max(0.0) as f64) as f32;
    scene.set_float("threeLayerSkin_f", "s_envAmount", [a, 0.0, 0.0, 0.0]);
    scene.set_float("textureSpaceLight_f", "s_envAmount", [a, 0.0, 0.0, 0.0]);
}

/// background_cb (`0x40ccd0`), `0x40cb20`: the background's colorScale.
pub fn background(scene: &mut Scene, v: f32) {
    scene.set_float("background", "colorScale", [v.max(0.0), 0.0, 0.0, 0.0]);
}

/// waxy_cb (`0x40cd20`, results checked by running it): below ½ s_nonBlur goes from its
/// tuned value to 5, above ½ s_blur32 does.
pub fn waxy(scene: &mut Scene, w: f32) {
    const NB: [f64; 3] = [0.651023, 0.761059, 0.661339];
    const B32: [f64; 3] = [0.220194, 0.0, 0.0];
    let t = 2.0 * w as f64 - 1.0;
    let lerp = |a: [f64; 3], s: f64| {
        [
            (a[0] * (1.0 - s) + 5.0 * s) as f32,
            (a[1] * (1.0 - s) + 5.0 * s) as f32,
            (a[2] * (1.0 - s) + 5.0 * s) as f32,
            0.0,
        ]
    };
    let (nb, b32) = if t < 0.0 {
        (lerp(NB, -t), lerp(B32, 0.0))
    } else {
        (lerp(NB, 0.0), lerp(B32, t))
    };
    scene.set_float("threeLayerSkin_f", "s_nonBlur", nb);
    scene.set_float("threeLayerSkin_f", "s_blur32", b32);
}

/// chrome_cb (`0x40c970`).
pub fn chrome(scene: &mut Scene, v: f32) {
    scene.set_float("threeLayerSkin_f", "s_chromeAmount", [v, 0.0, 0.0, 0.0]);
}

/// bump_cb (`0x40c9a0`): the chrome's bumpiness.
pub fn bump(scene: &mut Scene, v: f32) {
    scene.set_float("threeLayerSkin_f", "s_chromeBumpiness", [v, 0.0, 0.0, 0.0]);
}
