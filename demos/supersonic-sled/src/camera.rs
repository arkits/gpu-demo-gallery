//! CameraManager: presets (`bin/cameraPresets.txt`), automatic camera events
//! (`models/autocam*.txt`) and the Maya navigator that turns pitch/yaw/distance/lookAt
//! into the main camera transform.
//!
//! - Navigator (`0x5781e0`): rotation (pitch, yaw, 0), order xyz; translation =
//!   lookAt + R·(0, 0, distance).
//! - Transitions (`0x402cf0`): each frame α = min(1, speed·dt); pitch, yaw (wrapped
//!   to the nearer turn), distance and (when not following) lookAt move by α toward
//!   the event's values.
//! - Follow targets (`0x406880`, `0x407e50`): off, dude, sled, sled_offset1; a
//!   followed camera looks at the target's position.
//! - Events trigger once the sled passes their track position (`0x4063e0`).

use glam::{Mat4, Vec3};

/// The sequence the automatic camera plays during a run (`autocamEvents_cinematic1.txt`).
pub const AUTO_SEQUENCE: &str = "user1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Follow {
    #[default]
    Off,
    Dude,
    Sled,
    SledOffset1,
}

impl Follow {
    pub fn parse(s: &str) -> Follow {
        match s {
            "dude" => Follow::Dude,
            "sled" => Follow::Sled,
            "sled_offset1" => Follow::SledOffset1,
            _ => Follow::Off,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Shot {
    pub name: String,
    pub pos: f32,
    pub speed: f32,
    pub follow: Follow,
    pub shadow_rig: String,
    pub action: String,
    pub extrapolate: bool,
    pub pitch: f32,
    pub yaw: f32,
    pub distance: f32,
    pub look_at: Vec3,
    pub switchable: bool,
}

/// Values of a `// comment` annotated text file, one per line.
fn values(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.split("//").next().unwrap_or("").trim().to_string())
        .collect()
}

fn v3(s: &str) -> Vec3 {
    let v: Vec<f32> = s
        .split_whitespace()
        .filter_map(|x| x.parse().ok())
        .collect();
    Vec3::new(
        *v.first().unwrap_or(&0.0),
        *v.get(1).unwrap_or(&0.0),
        *v.get(2).unwrap_or(&0.0),
    )
}

/// `cameraPresets.txt`: blocks of name, pitch, yaw, distance, followTarget, switchable,
/// lookAt, shadowRig, actionToken, extrapolation.
pub fn parse_presets(text: &str) -> Vec<Shot> {
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim_start().starts_with("// Camera") {
            let vals: Vec<String> = lines[i + 1..(i + 11).min(lines.len())]
                .iter()
                .map(|l| l.split("//").next().unwrap_or("").trim().to_string())
                .collect();
            if vals.len() == 10 {
                out.push(Shot {
                    name: vals[0].clone(),
                    pitch: vals[1].parse().unwrap_or(0.0),
                    yaw: vals[2].parse().unwrap_or(0.0),
                    distance: vals[3].parse().unwrap_or(10.0),
                    follow: Follow::parse(&vals[4]),
                    switchable: vals[5] == "1",
                    look_at: v3(&vals[6]),
                    shadow_rig: vals[7].clone(),
                    action: vals[8].clone(),
                    extrapolate: vals[9] == "1",
                    pos: 0.0,
                    speed: 1.0e6,
                });
            }
            i += 11;
        } else {
            i += 1;
        }
    }
    out
}

/// `autocamEvents_*.txt`: sequence name, then blocks of pos, speed, followTarget,
/// shadowRig, actionToken, extrapolate, pitch, yaw, distance, lookAt.
pub fn parse_events(text: &str) -> (String, Vec<Shot>) {
    let v: Vec<String> = values(text);
    let mut it = v.into_iter().filter(|s| !s.is_empty());
    let name = it.next().unwrap_or_default();
    let rest: Vec<String> = it.collect();
    let mut out = Vec::new();
    for c in rest.chunks(10) {
        if c.len() < 10 {
            break;
        }
        out.push(Shot {
            name: String::new(),
            pos: c[0].parse().unwrap_or(0.0),
            speed: c[1].parse().unwrap_or(1.0),
            follow: Follow::parse(&c[2]),
            shadow_rig: c[3].clone(),
            action: c[4].clone(),
            extrapolate: c[5] == "1",
            pitch: c[6].parse().unwrap_or(0.0),
            yaw: c[7].parse().unwrap_or(0.0),
            distance: c[8].parse().unwrap_or(10.0),
            look_at: v3(&c[9]),
            switchable: false,
        });
    }
    (name, out)
}

#[derive(Clone, Debug, Default)]
pub struct Navigator {
    pub pitch: f32,
    pub yaw: f32,
    pub distance: f32,
    pub look_at: Vec3,
}

impl Navigator {
    pub fn matrix(&self) -> Mat4 {
        let r = crate::xform::euler(Vec3::new(self.pitch, self.yaw, 0.0), *b"xyz");
        let t = self.look_at + r.transform_vector3(Vec3::new(0.0, 0.0, self.distance));
        Mat4::from_translation(t) * r
    }
}

#[derive(Default)]
pub struct CameraManager {
    pub presets: Vec<Shot>,
    pub sequences: Vec<(String, Vec<Shot>)>,
    pub nav: Navigator,
    pub target: Shot,
    /// Index into `presets` of the manual camera.
    pub preset: usize,
    /// Active automatic sequence and the next event to fire.
    pub sequence: Option<(usize, usize)>,
}

impl CameraManager {
    pub fn set_shot(&mut self, s: &Shot, snap: bool) {
        self.target = s.clone();
        if snap {
            self.nav = Navigator {
                pitch: s.pitch,
                yaw: s.yaw,
                distance: s.distance,
                look_at: s.look_at,
            };
        }
    }

    pub fn select_preset(&mut self, i: usize) {
        if let Some(p) = self.presets.get(i).cloned() {
            self.preset = i;
            self.sequence = None;
            self.set_shot(&p, true);
        }
    }

    /// The camera buttons (`ui/cameraButtons.nma`): auto, then the switchable presets.
    pub fn buttons(&self) -> Vec<Option<usize>> {
        let mut v = vec![None];
        for name in ["pilot", "chase1", "chase2", "shack", "arch", "bridge"] {
            if let Some(i) = self.presets.iter().position(|p| p.name == name) {
                v.push(Some(i));
            }
        }
        v
    }

    /// Next/previous camera (arrow keys).
    pub fn cycle(&mut self, dir: i32) {
        let b = self.buttons();
        let cur = if self.sequence.is_some() {
            None
        } else {
            Some(self.preset)
        };
        let i = b.iter().position(|x| *x == cur).unwrap_or(0) as i32;
        match b[(i + dir).rem_euclid(b.len() as i32) as usize] {
            Some(p) => self.select_preset(p),
            None => self.auto(),
        }
    }

    /// Automatic cameras: the run's event sequence from the start.
    pub fn auto(&mut self) {
        self.start_sequence(AUTO_SEQUENCE);
    }

    pub fn start_sequence(&mut self, name: &str) {
        if let Some(i) = self.sequences.iter().position(|s| s.0 == name) {
            self.sequence = Some((i, 0));
        }
    }

    /// One frame: fire events passed by `track_pos`, blend toward the target, follow.
    pub fn update(&mut self, dt: f32, track_pos: f32, targets: &dyn Fn(Follow) -> Vec3) {
        if let Some((si, ei)) = self.sequence {
            let mut ei = ei;
            while let Some(ev) = self.sequences[si].1.get(ei) {
                if ev.pos < track_pos {
                    let ev = ev.clone();
                    self.set_shot(&ev, false);
                    ei += 1;
                } else {
                    break;
                }
            }
            self.sequence = Some((si, ei));
        }
        let a = (self.target.speed * dt).min(1.0);
        let t = &self.target;
        self.nav.distance = t.distance * a + (1.0 - a) * self.nav.distance;
        self.nav.pitch = t.pitch * a + (1.0 - a) * self.nav.pitch;
        let mut yaw = self.nav.yaw;
        if yaw - t.yaw > std::f32::consts::PI {
            yaw -= std::f32::consts::TAU;
        }
        if t.yaw - yaw > std::f32::consts::PI {
            yaw += std::f32::consts::TAU;
        }
        self.nav.yaw = t.yaw * a + (1.0 - a) * yaw;
        if t.follow == Follow::Off {
            self.nav.look_at = t.look_at * a + (1.0 - a) * self.nav.look_at;
        } else {
            self.nav.look_at = targets(t.follow);
        }
    }
}

/// Ortho shadow camera fitted around one rig (`0x4e1370`): bounds of the joint's
/// sphere in the light's view space.
pub fn fit_shadow(light_view: Mat4, center: Vec3, radius: f32, min_depth: f32) -> (Mat4, [f32; 6]) {
    let c = light_view.transform_point3(center);
    let (l, r, b, t) = (c.x - radius, c.x + radius, c.y - radius, c.y + radius);
    let near = -(c.z + radius);
    let mut far = -(c.z - radius);
    if far - near < min_depth {
        far = near + min_depth;
    }
    (light_view, [l, r, b, t, near, far])
}
