//! The Wizard's Tower: five rooms lit by light maps, walked through in the
//! first person. `wiz.exe` loads `room1` to `room5` and the `floor`
//! collision mesh from `wiz.bof` (`0x403c50`); each lit triangle carries its
//! own light map, multiplied over its texture in a second pass. See
//! `docs/ENGINE.md`.
use atb::bof::Object;
use atb::{Bof, Item, View};
use glam::{Mat4, Vec3};

use crate::Error;
use crate::data::Files;
use crate::gl::{Gl, Gpu};
use crate::render::{self, Camera, Frame, Light, Pictures};

pub const SHADER: &str = include_str!("../shaders/demo.wgsl");
pub const PROGRAMS: &[&str] = &["plain", "textured", "glide"];
pub const BUTTONS: &[(&str, &str)] = &[
    ("1", "Room 1"),
    ("2", "Room 2"),
    ("3", "Room 3"),
    ("5", "Room 5"),
    ("ArrowUp", "Forward"),
    ("ArrowDown", "Back"),
    ("ArrowLeft", "Turn left"),
    ("ArrowRight", "Turn right"),
    ("w", "Wireframe"),
    ("t", "Textures"),
];

pub const FILES: &[&str] = &["wiz.bof"];
pub const PARTS: &[(&str, usize, usize)] = &[];
pub const SOUNDS: &[&str] = &[];

const RATE: f64 = 60.0;
const ROOMS: [&str; 5] = ["room1", "room2", "room3", "room4", "room5"];
/// Eye height over the floor (`0x403b30` passes 45 to `0x402650`).
const EYE: f32 = 45.0;
/// What `0x403b60` answers where there is no floor: a wall too high to climb.
const NO_FLOOR: f32 = 10000.0;

/// A doorway of `0x4026d0`: inside `x` and `z` (both ends included) the player
/// moves to room `to`, and `at` replaces the coordinates it names.
struct Door {
    x: (f32, f32),
    z: (f32, f32),
    to: usize,
    at: (Option<f32>, Option<f32>),
}

const fn door(x: (f32, f32), z: (f32, f32), to: usize, at: (Option<f32>, Option<f32>)) -> Door {
    Door { x, z, to, at }
}

/// The doorways out of each room, in the order `0x4026d0` tries them.
const DOORS: [&[Door]; 5] = [
    &[
        door(
            (-420.0, -380.0),
            (259.0, 296.0),
            1,
            (Some(-400.0), Some(305.0)),
        ),
        door((381.0, 423.0), (259.0, 300.0), 4, (Some(430.0), None)),
    ],
    &[
        door(
            (-423.0, -386.0),
            (263.0, 301.0),
            0,
            (Some(-400.0), Some(255.0)),
        ),
        door(
            (-292.0, -260.0),
            (834.0, 879.0),
            2,
            (Some(-250.0), Some(850.0)),
        ),
    ],
    &[
        door((-285.0, -252.0), (838.0, 885.0), 1, (Some(-290.0), None)),
        door((250.0, 281.0), (838.0, 885.0), 4, (Some(300.0), None)),
        door((-19.0, 19.0), (561.0, 690.0), 3, (None, Some(555.0))),
    ],
    &[door((-19.0, 19.0), (558.0, 590.0), 2, (None, Some(700.0)))],
    &[
        door(
            (385.0, 422.0),
            (263.0, 301.0),
            0,
            (Some(390.0), Some(255.0)),
        ),
        door((260.0, 294.0), (834.0, 879.0), 2, (Some(248.0), None)),
    ],
];

/// The player of `0x4026d0`, whose record is at `0x86e2f0`.
struct Walker {
    /// The collision mesh: triangles as three corners.
    floor: Vec<[Vec3; 3]>,
    /// The feet now, a frame ago and two frames ago.
    pos: Vec3,
    before: [Vec3; 2],
    /// Speed, a frame's worth.
    speed: Vec3,
    /// The room drawn: only the one the player is in (`0x402fb0`).
    room: usize,
    /// Heading and tilt in degrees, and what each gains a frame.
    yaw: f32,
    pitch: f32,
    turning: f32,
    tilting: f32,
}

impl Walker {
    /// At the program's start (`0x403b30`).
    fn new(floor: Vec<[Vec3; 3]>) -> Self {
        let mut w = Self {
            floor,
            pos: Vec3::ZERO,
            before: [Vec3::ZERO; 2],
            speed: Vec3::ZERO,
            room: 0,
            yaw: 0.0,
            pitch: 0.0,
            turning: 0.0,
            tilting: 0.0,
        };
        w.place(0, Some(0.0), Some(-362.0));
        w
    }

    /// The places the room keys put the player (`0x402fb0`). Key 4 keeps the
    /// player's own z while the floor is looked up, then uses room 2's.
    const STARTS: [(f32, f32); 5] = [
        (5.0, -360.0),
        (-472.0, 295.0),
        (-230.0, 867.0),
        (-472.0, 295.0),
        (305.0, 836.0),
    ];

    fn warp(&mut self, room: usize) {
        let (x, z) = Self::STARTS[room];
        if room == 3 {
            self.place(room, Some(x), None);
            for p in std::iter::once(&mut self.pos).chain(&mut self.before) {
                p.z = z;
            }
        } else {
            self.place(room, Some(x), Some(z));
        }
    }

    /// Stands the player in `room` at the coordinates given, on the floor
    /// there, as the room keys and the doorways do.
    fn place(&mut self, room: usize, x: Option<f32>, z: Option<f32>) {
        let x = x.unwrap_or(self.pos.x);
        let z = z.unwrap_or(self.pos.z);
        self.pos = Vec3::new(x, self.ground(x, z), z);
        self.before = [self.pos; 2];
        self.room = room;
    }

    /// The highest floor at a place (`0x40e780`), or `NO_FLOOR`.
    fn ground(&self, x: f32, z: f32) -> f32 {
        let mut best: Option<f32> = None;
        for [a, b, c] in &self.floor {
            // Only triangles wound to face up count (`0x40e980`): the mesh
            // holds the ceilings and walls too.
            let d = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
            if d > -1e-6 {
                continue;
            }
            let u = ((x - a.x) * (c.z - a.z) - (c.x - a.x) * (z - a.z)) / d;
            let v = ((b.x - a.x) * (z - a.z) - (x - a.x) * (b.z - a.z)) / d;
            if u < 0.0 || v < 0.0 || u + v > 1.0 {
                continue;
            }
            let y = a.y + u * (b.y - a.y) + v * (c.y - a.y);
            if best.is_none_or(|h| y > h) {
                best = Some(y);
            }
        }
        best.unwrap_or(NO_FLOOR)
    }

    /// One frame: doorways, then turning, walking and falling. `walk`, `turn`
    /// and `tilt` are the keys' pushes (-1, 0 or 1); `drag` adds degrees.
    fn tick(&mut self, walk: f32, turn: f32, tilt: f32, drag: (f32, f32)) {
        let through = DOORS[self.room].iter().find(|d| {
            (d.x.0..=d.x.1).contains(&self.pos.x) && (d.z.0..=d.z.1).contains(&self.pos.z)
        });
        let moved = through.is_some();
        if let Some(d) = through {
            self.place(d.to, d.at.0, d.at.1);
        }
        self.tilting = self.tilting * 0.75 + tilt;
        // The original does not stop the tilt; the port stops short of upright.
        self.pitch = (self.pitch + self.tilting + drag.1).clamp(-89.0, 89.0);
        self.speed.x *= 0.85;
        self.speed.z *= 0.85;
        self.turning = self.turning * 0.75 + turn;
        self.yaw += self.turning + drag.0;
        let (sin, cos) = self.yaw.to_radians().sin_cos();
        self.speed += Vec3::new(sin * walk, -5.0, cos * walk);
        let next = self.pos + self.speed;
        // The floor under where the player stood, not where the step leads.
        let floor = self.ground(self.pos.x, self.pos.z);
        let mut hit = false;
        if floor <= next.y {
            self.pos = next;
        } else {
            self.speed.y = 0.0;
            self.pos = Vec3::new(next.x, floor, next.z);
            // Too high to step on: a wall.
            hit = EYE * 1.7 + self.before[0].y < floor;
        }
        if hit && !moved {
            self.pos = self.before[1];
            self.speed = -self.speed;
        }
        self.before = [self.pos, self.before[0]];
    }
}

pub struct Demo {
    bof: Bof,
    rooms: Vec<u32>,
    pictures: Pictures,
    walker: Walker,
    /// Forward, back, left, right, then Shift; and those pressed since the
    /// last frame, so that a tap shorter than a frame still counts.
    held: [bool; 5],
    tapped: [bool; 5],
    drag: (f32, f32),
    pointer: Option<(f64, f64, u8)>,
    wireframe: bool,
    textures: bool,
    due: f64,
    frames: u64,
    triangles: usize,
}

impl Demo {
    pub fn new(_gpu: &Gpu, _gl: &mut Gl, files: &Files) -> Result<Self, Error> {
        let bof = Bof::parse(files.get("wiz.bof")?)?;
        let rooms = ROOMS
            .iter()
            .map(|r| bof.find(r).ok_or_else(|| format!("wiz.bof has no {r}")))
            .collect::<Result<Vec<_>, _>>()?;
        // The collision mesh: each record a plane, then three corners.
        let floor = match bof.find("floor").and_then(|id| bof.get(id)) {
            Some(Object::CMesh(_, tris)) => tris
                .iter()
                .map(|t| [4, 7, 10].map(|i| Vec3::new(t[i], t[i + 1], t[i + 2])))
                .collect(),
            _ => return Err("wiz.bof has no floor mesh".into()),
        };
        Ok(Self {
            bof,
            rooms,
            pictures: Pictures::default(),
            walker: Walker::new(floor),
            held: [false; 5],
            tapped: [false; 5],
            drag: (0.0, 0.0),
            pointer: None,
            wireframe: false,
            textures: true,
            due: 0.0,
            frames: 0,
            triangles: 0,
        })
    }

    fn tick(&mut self) {
        let axis = |a: bool, b: bool| f32::from(u8::from(a)) - f32::from(u8::from(b));
        let tapped = std::mem::take(&mut self.tapped);
        let [up, down, left, right, shift] = std::array::from_fn(|i| self.held[i] || tapped[i]);
        // With Shift the up and down keys tilt the view instead (`0x402440`).
        let (walk, tilt) = if shift {
            (0.0, axis(down, up))
        } else {
            (axis(up, down), 0.0)
        };
        let drag = std::mem::take(&mut self.drag);
        self.walker.tick(walk, axis(right, left), tilt, drag);
        self.frames += 1;
    }

    pub fn step(&mut self, dt: f64) {
        self.due = (self.due + dt * RATE).min(8.0);
        while self.due >= 1.0 {
            self.due -= 1.0;
            self.tick();
        }
    }

    pub fn freeze(&mut self, seconds: f64, keys: &str) {
        let mut hold = None;
        for k in keys.chars() {
            let k = k.to_string();
            match k.as_str() {
                "^" => hold = Some("ArrowUp"),
                "<" => hold = Some("ArrowLeft"),
                ">" => hold = Some("ArrowRight"),
                _ => {
                    self.key(&k, true);
                    self.key(&k, false);
                }
            }
        }
        if let Some(h) = hold {
            self.key(h, true);
        }
        for _ in 0..(seconds * RATE).round() as usize {
            self.tick();
        }
        if let Some(h) = hold {
            self.key(h, false);
        }
    }

    pub fn key(&mut self, key: &str, down: bool) -> bool {
        let hold = match key {
            "ArrowUp" => Some(0),
            "ArrowDown" => Some(1),
            "ArrowLeft" => Some(2),
            "ArrowRight" => Some(3),
            "Shift" => Some(4),
            _ => None,
        };
        if let Some(i) = hold {
            self.held[i] = down;
            self.tapped[i] |= down;
            return true;
        }
        if !down {
            return matches!(key, "w" | "W" | "t" | "T" | "1" | "2" | "3" | "4" | "5");
        }
        match key {
            "1" | "2" | "3" | "4" | "5" => self.walker.warp(key.parse::<usize>().unwrap_or(1) - 1),
            "w" | "W" => self.wireframe = !self.wireframe,
            "t" | "T" => self.textures = !self.textures,
            _ => return false,
        }
        true
    }

    pub fn pointer(&mut self, x: f64, y: f64, buttons: u8) {
        if buttons & 1 != 0 {
            if let Some((px, py, pb)) = self.pointer
                && pb & 1 != 0
            {
                // Half a turn across the window, in degrees.
                self.drag.0 += (x - px) as f32 * 180.0;
                self.drag.1 += (y - py) as f32 * 120.0;
            }
            self.pointer = Some((x, y, buttons));
        } else {
            self.pointer = None;
        }
    }

    pub fn wheel(&mut self, _amount: f64) {}

    pub fn cues(&mut self) -> Vec<String> {
        Vec::new()
    }

    pub fn report(&self) -> String {
        format!(
            "room {} at {:.0},{:.0},{:.0} yaw {:.2} tris {} frame {}",
            self.walker.room + 1,
            self.walker.pos.x,
            self.walker.pos.y,
            self.walker.pos.z,
            self.walker.yaw,
            self.triangles,
            self.frames
        )
    }

    pub fn draw(&mut self, gpu: &Gpu, gl: &mut Gl, (w, h): (u32, u32)) {
        let aspect = w.max(1) as f32 / h.max(1) as f32;
        // The eye's frame (`0x402ef0`), then 70 degrees and far 5000 (`0x4039b0`).
        let w = &self.walker;
        let frame = Mat4::from_translation(w.pos + Vec3::Y * EYE)
            * Mat4::from_rotation_y(w.yaw.to_radians())
            * Mat4::from_rotation_x(w.pitch.to_radians())
            * Mat4::from_translation(Vec3::Y * 0.125);
        let mut camera = Camera::new(frame);
        camera.fov = 1.221_730_5;
        camera.far = 5000.0;
        let mut items: Vec<Item> = Vec::new();
        for &r in &self.rooms[w.room..=w.room] {
            atb::walk(
                &self.bof,
                r,
                &View {
                    eye: camera.eye(),
                    ..View::default()
                },
                &mut items,
            );
        }
        let lights = [Light::ambient(Vec3::ONE)];
        let frame = Frame {
            camera,
            lights: &lights,
            fog: None,
            texture_image: &|_| None,
            extra: &[],
            pass: None,
            wireframe: self.wireframe,
            textures: self.textures,
            bilinear: true,
        };
        gl.begin([0.0, 0.0, 0.0, 1.0]);
        self.triangles = render::draw(
            gpu,
            gl,
            &mut self.pictures,
            &self.bof,
            &items,
            &frame,
            aspect,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square of floor at height `y` from (x0, z0) to (x1, z1), facing up
    /// unless `down`.
    fn square(x0: f32, z0: f32, x1: f32, z1: f32, y: f32, down: bool) -> Vec<[Vec3; 3]> {
        let p = |x, z| Vec3::new(x, y, z);
        let up = [
            [p(x0, z0), p(x0, z1), p(x1, z0)],
            [p(x1, z0), p(x0, z1), p(x1, z1)],
        ];
        if down {
            up.map(|[a, b, c]| [a, c, b]).to_vec()
        } else {
            up.to_vec()
        }
    }

    #[test]
    fn ceilings_are_not_floor() {
        let mut mesh = square(-1000.0, -1000.0, 1000.0, 1000.0, 10.0, false);
        mesh.extend(square(-1000.0, -1000.0, 1000.0, 1000.0, 200.0, true));
        let w = Walker::new(mesh);
        assert_eq!(w.ground(0.0, 0.0), 10.0);
        assert_eq!(w.pos, Vec3::new(0.0, 10.0, -362.0));
        assert_eq!(w.ground(5000.0, 0.0), NO_FLOOR);
    }

    #[test]
    fn doorways_lead_to_the_next_room() {
        let mut w = Walker::new(square(-1000.0, -1000.0, 1000.0, 1000.0, 0.0, false));
        // Room 1's west door leads to room 2, and that door back again.
        w.place(0, Some(-400.0), Some(270.0));
        w.tick(0.0, 0.0, 0.0, (0.0, 0.0));
        assert_eq!((w.room, w.pos.x, w.pos.z), (1, -400.0, 305.0));
        w.place(1, Some(-400.0), Some(290.0));
        w.tick(0.0, 0.0, 0.0, (0.0, 0.0));
        assert_eq!((w.room, w.pos.x, w.pos.z), (0, -400.0, 255.0));
        // Room 3's south door keeps x and leads to room 4; outside any door
        // the room stays.
        w.place(2, Some(7.0), Some(600.0));
        w.tick(0.0, 0.0, 0.0, (0.0, 0.0));
        assert_eq!((w.room, w.pos.x, w.pos.z), (3, 7.0, 555.0));
        w.tick(0.0, 0.0, 0.0, (0.0, 0.0));
        assert_eq!(w.room, 3);
        // Every door leads where the table says. Room 3's west door sets the
        // player down inside room 2's door there, so only someone walking on
        // (west, at speed) stays in room 2, as in the original.
        for (room, doors) in DOORS.iter().enumerate() {
            for d in *doors {
                w.speed = Vec3::ZERO;
                w.place(
                    room,
                    Some((d.x.0 + d.x.1) / 2.0),
                    Some((d.z.0 + d.z.1) / 2.0),
                );
                if (room, d.to) == (2, 1) {
                    w.speed = Vec3::new(-6.0, 0.0, 0.0);
                }
                w.tick(0.0, 0.0, 0.0, (0.0, 0.0));
                assert_eq!(w.room, d.to);
                w.tick(0.0, 0.0, 0.0, (0.0, 0.0));
                assert_eq!(w.room, d.to, "room {room} bounces back");
            }
        }
    }

    #[test]
    fn walking_reaches_its_speed_and_walls_turn_the_player_back() {
        // Floor up to z = 0; beyond it nothing, which counts as a wall.
        let mut w = Walker::new(square(-1000.0, -1000.0, 1000.0, 0.0, 0.0, false));
        for _ in 0..40 {
            w.tick(1.0, 0.0, 0.0, (0.0, 0.0));
        }
        // 1 / (1 - 0.85) a frame.
        assert!((w.speed.z - 6.66).abs() < 0.05, "{}", w.speed.z);
        for _ in 0..40 {
            w.tick(1.0, 0.0, 0.0, (0.0, 0.0));
            assert!(w.pos.z < 15.0 && w.pos.y == 0.0, "{}", w.pos);
        }
        // A right turn gains up to four degrees a frame.
        for _ in 0..40 {
            w.tick(0.0, 1.0, 0.0, (0.0, 0.0));
        }
        assert!((w.turning - 4.0).abs() < 0.01);
    }
}
