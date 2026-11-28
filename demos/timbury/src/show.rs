//! Time, cameras, the bug crowd, the menu and input, shared by native and web builds.
use glam::{Mat4, Quat, Vec3};

use crate::demo;
use crate::menu::{Menu, MenuDef, Press};

/// What the camera does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// The demo's own camera.
    Movie,
    /// A free camera.
    Free,
}

#[derive(Clone, Copy)]
pub struct Cue {
    pub name: &'static str,
    pub repeat: bool,
}

#[derive(Clone, Copy)]
pub enum Camera {
    /// One of the movie cameras by index into the model's list.
    Movie(usize),
    Free {
        yaw: f32,
        pitch: f32,
        distance: f32,
        pan: Vec3,
        /// What it turns around; the head joint when none.
        anchor: Option<Vec3>,
    },
}

pub struct Shot {
    /// The camera to the world.
    pub place: Mat4,
    pub fov: f32,
}

impl Camera {
    /// `movie` places the movie cameras with their filed lenses; the free one
    /// turns around `root`.
    pub fn shot(&self, movies: &[(Mat4, f32)], root: Vec3) -> Shot {
        let Camera::Free {
            yaw,
            pitch,
            distance,
            pan,
            anchor,
        } = *self
        else {
            let &Camera::Movie(i) = self else {
                unreachable!()
            };
            let (place, fov) = movies.get(i).copied().unwrap_or((Mat4::IDENTITY, 0.7));
            return Shot { place, fov };
        };
        let turn = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch);
        let target = anchor.unwrap_or(root) + pan;
        let eye = target + turn * Vec3::new(0.0, 0.0, distance);
        Shot {
            place: Mat4::from_rotation_translation(turn, eye),
            fov: 0.7,
        }
    }
}

pub struct Frame {
    /// Seconds since the show started.
    pub time: f64,
    pub camera: Camera,
    /// The blur and exposure sliders, 0 to 1.
    pub sliders: [f32; 5],
    /// How white the picture is.
    pub white: f32,
    pub logo: bool,
    pub paused: bool,
    pub sliders_open: bool,
    pub about: bool,
}

pub struct Show {
    time: f64,
    started: f64,
    last_wall: Option<f64>,
    touched: f64,
    /// The movie camera shown, and the last cut taken (`FUN_00415650`).
    shown: usize,
    cut: usize,
    /// The movie camera's last placement, for handing over to the free one.
    seen: Option<Mat4>,
    anchor: Option<Vec3>,
    /// A frozen hand-over waiting for the movie view of its moment, with
    /// the turn to add afterwards.
    pending: Option<(f32, f32)>,
    mode: Mode,
    yaw: f32,
    pitch: f32,
    distance: f32,
    pan: Vec3,
    drag: Option<(f64, f64)>,
    cues: Vec<Cue>,
    pub paused: bool,
    pub logo: bool,
    sliders: [f32; 5],
    about: f64,
    menu_def: MenuDef,
    menu: Menu,
    dragging: Option<usize>,
    pub quit: bool,
}

/// The sliders' starting values from 0x4115b0: output scale, AGC damping,
/// light angle, softening amount, softening radius.
pub const SLIDERS: [f32; 5] = [0.465, 0.35, 0.565, 0.5, 0.5];
const HOME: (f32, f32, f32) = (0.0, 0.0, 420.0);
const FARTHEST: f32 = 4000.0;

/// The movie's cuts (0x6406c8, filled from the camera table at 0x5873d0):
/// from these seconds on, Camera1 (0) or the close-up Camera2 (1).
const CUTS: [(f64, usize); 3] = [(0.0, 0), (24.0, 1), (34.5, 0)];

/// How far ahead of the movie camera the free one starts turning, by the
/// first entry at or after the moment (`FUN_00413b10`); 150 past the end.
const HANDOVER: [(f32, f32); 13] = [
    (15.1, 55.6),
    (21.866_667, 142.6),
    (24.533_333, 142.6),
    (33.466_667, 192.6),
    (34.033_333, 292.6),
    (36.633_335, 472.6),
    (38.633_335, 1032.6),
    (39.466_667, 242.6),
    (45.2, 997.6),
    (49.4, 240.6),
    (51.4, 192.6),
    (56.3, 47.6),
    (333.3, 3432.6),
];
/// The same while the close-up is shown.
const HANDOVER_CLOSE: [(f32, f32); 2] = [(28.766_666, 92.6), (333.3, 32.6)];

/// The movie camera shown at `seconds` into the show.
pub fn cut(seconds: f64) -> usize {
    CUTS.iter().rposition(|c| c.0 <= seconds).unwrap_or(0)
}
const NEAREST: f32 = 2.0;

impl Default for Show {
    fn default() -> Self {
        Self::new(MenuDef::default())
    }
}

impl Show {
    pub fn new(menu_def: MenuDef) -> Self {
        let mut show = Self {
            time: 0.0,
            started: 0.0,
            last_wall: None,
            touched: 0.0,
            shown: 0,
            cut: 0,
            seen: None,
            anchor: None,
            pending: None,
            mode: Mode::Movie,
            yaw: 0.0,
            pitch: 0.0,
            distance: 0.0,
            pan: Vec3::ZERO,
            drag: None,
            cues: Vec::new(),
            paused: false,
            logo: true,
            sliders: SLIDERS,
            about: -1.0,
            menu_def,
            menu: Menu::default(),
            dragging: None,
            quit: false,
        };
        show.home();
        show.begin();
        show
    }

    fn home(&mut self) {
        (self.yaw, self.pitch, self.distance) = HOME;
        self.pan = Vec3::ZERO;
        self.anchor = None;
    }

    fn begin(&mut self) {
        self.started = self.time;
        self.cut = 0;
        self.shown = CUTS[0].1;
        self.cues.push(Cue {
            name: "soundtrack",
            repeat: true,
        });
    }

    pub fn menu(&self) -> (&MenuDef, &Menu) {
        (&self.menu_def, &self.menu)
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn camera(&self) -> usize {
        self.shown
    }

    /// Takes the movie's next cut once its moment comes; a cut already
    /// taken is not taken again, so choosing Camera1 mid close-up holds it.
    fn follow_cuts(&mut self) {
        let at = cut(self.time - self.started);
        if at > self.cut {
            self.cut = at;
            self.shown = CUTS[at].1;
        }
    }

    /// Where the movie camera was last drawn from. True when that view
    /// completed a frozen hand-over, whose still then measures its exposure
    /// afresh like any still's first frame.
    pub fn saw(&mut self, place: Mat4) -> bool {
        if self.mode != Mode::Movie {
            return false;
        }
        self.seen = Some(place);
        let Some((yaw, pitch)) = self.pending.take() else {
            return false;
        };
        self.hand_over();
        self.turn(yaw, pitch);
        true
    }

    /// The free camera takes over where the movie camera looks: it turns
    /// around a point a moment-dependent distance ahead, from 4 behind the
    /// movie camera (`FUN_00413b10`).
    fn hand_over(&mut self) {
        if self.mode != Mode::Movie {
            return;
        }
        self.mode = Mode::Free;
        let Some(place) = self.seen else {
            return;
        };
        let t = (self.time - self.started) as f32;
        let table: &[(f32, f32)] = if self.shown == 1 {
            &HANDOVER_CLOSE
        } else {
            &HANDOVER
        };
        let ahead = table.iter().find(|e| t <= e.0).map_or(150.0, |e| e.1);
        let eye = place.w_axis.truncate();
        let forward = (-place.z_axis.truncate()).normalize_or(Vec3::NEG_Z);
        self.anchor = Some(eye + forward * ahead);
        self.pan = Vec3::ZERO;
        self.distance = (ahead + 4.0).clamp(NEAREST, FARTHEST);
        self.yaw = (-forward.x).atan2(-forward.z);
        self.pitch = forward.y.clamp(-1.0, 1.0).asin();
        self.turn(0.0, 0.0);
    }

    pub fn sliders(&self) -> [f32; 5] {
        self.sliders
    }

    pub fn slide(&mut self, i: usize, value: f32) {
        self.touched = self.time;
        if i < self.sliders.len() {
            self.sliders[i] = value.clamp(0.0, 1.0);
        }
    }

    pub fn advance(&mut self, wall: f64) {
        let dt = self
            .last_wall
            .replace(wall)
            .map_or(0.0, |last| (wall - last).clamp(0.0, 0.1));
        if self.paused {
            return;
        }
        self.time += dt;
        // The show restarts with its music after 63 seconds (0x41c840).
        if self.time - self.started > crate::scene::SHOW_LENGTH {
            self.begin();
        }
        self.follow_cuts();
        if self.mode != Mode::Movie && self.time - self.touched > demo::IDLE {
            self.mode = Mode::Movie;
        }
    }

    pub fn level(&self) -> f32 {
        1.0
    }

    pub fn frame(&self) -> Frame {
        Frame {
            time: self.time - self.started,
            camera: match self.mode {
                Mode::Movie => Camera::Movie(self.shown),
                Mode::Free => Camera::Free {
                    yaw: self.yaw,
                    pitch: self.pitch,
                    distance: self.distance,
                    pan: self.pan,
                    anchor: self.anchor,
                },
            },
            sliders: self.sliders,
            white: 0.0,
            logo: self.logo,
            paused: self.paused,
            sliders_open: self.menu.sliders,
            about: self.time < self.menu.about_until,
        }
    }

    pub fn take_cues(&mut self) -> Vec<Cue> {
        std::mem::take(&mut self.cues)
    }

    pub fn key(&mut self, key: &str) -> bool {
        self.touched = self.time;
        match key {
            " " | "p" | "P" => self.paused = !self.paused,
            "l" | "L" => self.logo = !self.logo,
            "1" => self.action(demo::CAMERA_1),
            "2" | "f" | "F" => self.action(demo::CAMERA_2),
            "Home" => self.home(),
            _ => return false,
        }
        true
    }

    fn action(&mut self, callback: &str) {
        self.touched = self.time;
        match callback {
            // Camera1CB shows Camera1 now; later cuts still come
            // (0x415940). Camera2CB frees the camera (0x415960, the
            // DumbCamera; its button reads "free camera").
            "Camera1CB" => {
                self.mode = Mode::Movie;
                self.shown = 0;
                self.paused = false;
            }
            "Camera2CB" => self.hand_over(),
            "SlidersCB" => self.menu.sliders = !self.menu.sliders,
            "ResetCB" => {
                self.home();
                self.mode = Mode::Movie;
                self.shown = CUTS[self.cut].1;
            }
            "PauseCB" => self.paused = !self.paused,
            "RestartCB" => self.begin(),
            "AboutCB" => self.menu.about_until = self.time + 5.0,
            "QuitCB" => self.quit = true,
            _ => {}
        }
    }

    /// Stops at a moment. Keys: `1` or none, the movie as cut then; `2`,
    /// the free camera taken over from that movie view once it is drawn;
    /// `f`, the free camera around the head; others as pressed.
    pub fn freeze(&mut self, seconds: f64, yaw: f64, pitch: f64, key: &str) {
        self.started = self.time - seconds;
        self.cut = 0;
        self.shown = CUTS[0].1;
        self.follow_cuts();
        self.paused = true;
        self.pending = None;
        let (yaw, pitch) = (yaw as f32, pitch as f32);
        match key {
            "" | "1" => self.mode = Mode::Movie,
            "2" => {
                self.mode = Mode::Movie;
                self.pending = Some((yaw, pitch));
                return;
            }
            "f" | "F" => {
                self.home();
                self.mode = Mode::Free;
            }
            other => {
                self.key(other);
            }
        }
        self.paused = true;
        self.turn(yaw, pitch);
    }

    fn turn(&mut self, yaw: f32, pitch: f32) {
        self.yaw += yaw;
        let (low, high) = (-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_4);
        self.pitch = (self.pitch + pitch).clamp(low, high);
    }

    /// The camera is free from here, as after choosing that in the menu.
    fn take_hold(&mut self) {
        self.touched = self.time;
        self.hand_over();
    }

    pub fn press(&mut self, x: f64, y: f64) {
        if let Some(hit) = self.menu.press(
            &self.menu_def,
            x as f32,
            y as f32,
            self.time,
            self.sliders.len(),
        ) {
            match hit {
                Press::Button(callback) => self.action(callback),
                Press::Slider(i, v) => {
                    self.dragging = Some(i);
                    self.slide(i, v);
                }
            }
            self.drag = None;
            return;
        }
        self.dragging = None;
        self.drag = Some((x, y));
    }

    pub fn motion(&mut self, x: f64, y: f64) {
        if let Some(i) = self.dragging
            && let Some((_, v)) =
                self.menu
                    .drag(&self.menu_def, x as f32, y as f32, self.sliders.len())
        {
            self.slide(i, v);
            self.drag = Some((x, y));
            return;
        }
        if let Some((px, py)) = self.drag {
            self.take_hold();
            self.turn(
                -(x - px) as f32 * std::f32::consts::TAU,
                -(y - py) as f32 * std::f32::consts::PI,
            );
            self.drag = Some((x, y));
        }
    }

    pub fn release(&mut self) {
        self.dragging = None;
        self.drag = None;
    }

    /// Moves what the camera looks at up.
    pub fn pan(&mut self, amount: f32) {
        self.take_hold();
        self.pan.y = (self.pan.y + amount * self.distance * 0.6).clamp(-12.0, 12.0);
    }

    pub fn zoom(&mut self, amount: f32) {
        self.take_hold();
        self.distance = (self.distance * (-amount).exp()).clamp(NEAREST, FARTHEST);
    }

    pub fn about(&self) -> f64 {
        self.about
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec2;

    #[test]
    fn the_movie_cuts_as_the_program_does() {
        let mut s = Show::new(crate::menu::MenuDef::default());
        for (t, camera) in [
            (5.0, 0),
            (23.9, 0),
            (24.1, 1),
            (30.0, 1),
            (34.6, 0),
            (50.0, 0),
        ] {
            s.freeze(t, 0.0, 0.0, "1");
            assert_eq!((s.mode(), s.camera()), (Mode::Movie, camera), "t={t}");
        }
        // Camera1 chosen during the close-up holds until the next cut.
        s.freeze(25.0, 0.0, 0.0, "1");
        s.paused = false;
        s.key("1");
        assert_eq!(s.camera(), 0);
        s.advance(0.0);
        for i in 1..=120 {
            s.advance(f64::from(i) * 0.1);
        }
        assert_eq!(s.camera(), 0);
    }

    #[test]
    fn the_free_camera_takes_over_where_the_movie_looks() {
        let mut s = Show::new(crate::menu::MenuDef::default());
        s.freeze(10.0, 0.0, 0.0, "1");
        // A movie camera at (100, 50, 0) looking along -x and a little down.
        let forward = Vec3::new(-1.0, -0.2, 0.0).normalize();
        let eye = Vec3::new(100.0, 50.0, 0.0);
        let back = -forward;
        let right = Vec3::Y.cross(back).normalize();
        let place = Mat4::from_cols(
            right.extend(0.0),
            back.cross(right).extend(0.0),
            back.extend(0.0),
            eye.extend(1.0),
        );
        s.saw(place);
        s.key("2");
        assert_eq!(s.mode(), Mode::Free);
        let Camera::Free {
            anchor, distance, ..
        } = s.frame().camera
        else {
            panic!("free camera")
        };
        // 55.6 ahead at 10 s, from 4 behind the movie camera.
        assert!(anchor.unwrap().abs_diff_eq(eye + forward * 55.6, 1e-3));
        assert!((distance - 59.6).abs() < 1e-3);
        let shot = s.frame().camera.shot(&[], Vec3::ZERO);
        let from = shot.place.w_axis.truncate();
        assert!(from.abs_diff_eq(eye - forward * 4.0, 1e-2), "{from}");
        let look = -shot.place.z_axis.truncate();
        assert!(look.abs_diff_eq(forward, 1e-3), "{look}");
        s.key("1");
        assert_eq!((s.mode(), s.camera()), (Mode::Movie, 0));
        // Dragging frees it too.
        s.press(0.5, 0.5);
        s.motion(0.75, 0.5);
        assert_eq!(s.mode(), Mode::Free);
        // A frozen hand-over waits for the movie view of its moment.
        s.freeze(10.0, 0.0, 0.0, "2");
        assert_eq!(s.mode(), Mode::Movie);
        s.saw(place);
        assert_eq!(s.mode(), Mode::Free);
        let Camera::Free { anchor, .. } = s.frame().camera else {
            panic!("free camera")
        };
        assert!(anchor.unwrap().abs_diff_eq(eye + forward * 55.6, 1e-3));
    }

    #[test]
    fn menu_buttons_and_sliders_act() {
        use crate::menu::{Menu, MenuDef};
        let mut def = MenuDef::default();
        def.buttons.push(crate::menu::Button {
            callback: "Camera2CB",
            image: String::new(),
            position: Vec2::new(0.0, 0.8),
            size: Vec2::new(0.2, 0.05),
        });
        def.sliders.push(crate::menu::Slider {
            index: 0,
            position: Vec2::new(0.0, 0.0),
            size: Vec2::new(0.4, 0.02),
        });
        let mut show = Show::new(def);
        show.press(0.1, 0.17);
        assert_eq!(show.mode(), Mode::Free);
        show.menu.sliders = true;
        show.press(0.1, 0.99);
        show.motion(0.3, 0.99);
        assert!((show.sliders()[0] - 0.75).abs() < 1e-6);
        show.release();
        let menu = Menu::default();
        assert!(!menu.sliders);
    }
}
