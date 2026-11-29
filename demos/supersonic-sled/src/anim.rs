//! Maya animation clips (`*.nmb` animations) and the pilot's clip choice.
//!
//! Curves: keys `[time, value, in x, out x, in y, out y]`, Hermite between keys with
//! slopes out y / out x and in y / in x; outside the range the end values hold
//! (pre/post 0), cycle (2) or cycle with offset (3). Clips mix by weight per channel.
//!
//! Pilot body (`0x4a9e00`): when the current clip ends, dude_idle repeats until the
//! launch, then A2_BreakRelease → B1_launchActionToLoopA → B2_idleLoopA / A3_freakout
//! (speed ≤ 300) or B5_LaToLb_leanfwd, B2 → B3/B4 by chance at speed, B5 → one of
//! B6–B9, B15, B16. Face clips (`FA1_idleLoop`, `F1`–`F5`) run continuously, weighted
//! by speed.

use crate::nmb::{Animation, Channel, Curve};
use crate::xform::Hierarchy;
use std::collections::HashMap;

pub fn eval(c: &Curve, t: f64) -> f32 {
    let k = &c.keys;
    if k.is_empty() {
        return 0.0;
    }
    if k.len() == 1 {
        return k[0][1];
    }
    let (t0, t1) = (k[0][0] as f64, k[k.len() - 1][0] as f64);
    let mut t = t;
    let mut offset = 0.0f32;
    let span = t1 - t0;
    if span > 0.0 && (t < t0 || t > t1) {
        let mode = if t < t0 { c.pre } else { c.post };
        match mode {
            2 | 3 => {
                let n = ((t - t0) / span).floor();
                if mode == 3 {
                    offset = n as f32 * (k[k.len() - 1][1] - k[0][1]);
                }
                t -= n * span;
            }
            _ => t = t.clamp(t0, t1),
        }
    }
    let i = k
        .partition_point(|key| (key[0] as f64) <= t)
        .clamp(1, k.len() - 1);
    let (a, b) = (k[i - 1], k[i]);
    let dt = b[0] - a[0];
    if dt <= 0.0 {
        return a[1] + offset;
    }
    let s = ((t as f32 - a[0]) / dt).clamp(0.0, 1.0);
    let slope = |y: f32, x: f32| if x.abs() < 1e-9 { 0.0 } else { y / x };
    let m0 = slope(a[5], a[3]) * dt;
    let m1 = slope(b[4], b[2]) * dt;
    let (s2, s3) = (s * s, s * s * s);
    (2.0 * s3 - 3.0 * s2 + 1.0) * a[1]
        + (s3 - 2.0 * s2 + s) * m0
        + (-2.0 * s3 + 3.0 * s2) * b[1]
        + (s3 - s2) * m1
        + offset
}

/// Accumulated, weighted channel values for one frame.
#[derive(Default)]
pub struct Mix {
    xf: HashMap<(usize, u8, u8), (f32, f32)>,
    arrays: HashMap<(String, usize), (f32, f32)>,
}

fn field_id(f: &str) -> Option<u8> {
    Some(match f {
        "translation" => 0,
        "rotation" => 1,
        "scale" => 2,
        "inverseScale" => 3,
        "jointOrientation" => 4,
        "rotationOrientation" => 5,
        _ => return None,
    })
}

impl Mix {
    pub fn add(&mut self, h: &Hierarchy, a: &Animation, t: f64, w: f32) {
        if w <= 0.0 {
            return;
        }
        for ch in &a.channels {
            match ch {
                Channel::Vec3 {
                    node,
                    field,
                    curves,
                    ..
                } => {
                    let (Some(x), Some(f)) = (h.get(node), field_id(field)) else {
                        continue;
                    };
                    for (axis, c) in curves.iter().enumerate() {
                        if let Some(c) = c {
                            let e = self.xf.entry((x, f, axis as u8)).or_insert((0.0, 0.0));
                            e.0 += eval(c, t) * w;
                            e.1 += w;
                        }
                    }
                }
                Channel::Float {
                    nodes,
                    indices,
                    curve,
                    ..
                } => {
                    let v = eval(curve, t);
                    for (n, &i) in nodes
                        .iter()
                        .zip(indices.iter().chain(std::iter::repeat(&0)))
                    {
                        let e = self
                            .arrays
                            .entry((n.clone(), i.max(0) as usize))
                            .or_insert((0.0, 0.0));
                        e.0 += v * w;
                        e.1 += w;
                    }
                }
            }
        }
    }

    pub fn apply(&self, h: &mut Hierarchy, arrays: &mut HashMap<String, Vec<f32>>) {
        for (&(x, f, axis), &(sum, w)) in &self.xf {
            if w <= 0.0 {
                continue;
            }
            let v = sum / w;
            let xf = &mut h.xf[x];
            let target = match f {
                0 => &mut xf.translation,
                1 => &mut xf.rotation,
                2 => &mut xf.scale,
                3 => &mut xf.inverse_scale,
                4 => &mut xf.joint_orientation,
                _ => &mut xf.rotation_orientation,
            };
            target[axis as usize] = v;
        }
        for ((n, i), &(sum, w)) in &self.arrays {
            if w <= 0.0 {
                continue;
            }
            let a = arrays.entry(n.clone()).or_insert_with(|| vec![0.0; 48]);
            if *i >= a.len() {
                a.resize(i + 1, 0.0);
            }
            a[*i] = sum / w;
        }
    }
}

pub struct Pilot {
    pub body: String,
    pub body_t: f64,
    prev: Option<(String, f64, f32)>,
    face_t: f64,
    rng: u32,
}

const BLEND: f32 = 0.25;

impl Pilot {
    pub fn new() -> Pilot {
        Pilot {
            body: "dude_idle".into(),
            body_t: 0.0,
            prev: None,
            face_t: 0.0,
            rng: 7,
        }
    }

    fn rand(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(214013).wrapping_add(2531011);
        ((self.rng >> 16) & 0x7fff) as f32 / 32767.0
    }

    fn next(&mut self, speed: f32, launched: bool) -> &'static str {
        match self.body.as_str() {
            "dude_idle" => {
                if launched {
                    "A2_BreakRelease"
                } else {
                    "dude_idle"
                }
            }
            "A2_BreakRelease" => "B1_launchActionToLoopA",
            "B1_launchActionToLoopA" => {
                if speed <= 300.0 {
                    if self.rand() <= 0.5 {
                        "A3_freakout"
                    } else {
                        "B2_idleLoopA"
                    }
                } else {
                    "B5_LaToLb_leanfwd"
                }
            }
            "A3_freakout" => {
                if speed <= 300.0 {
                    "B2_idleLoopA"
                } else {
                    "B5_LaToLb_leanfwd"
                }
            }
            "B2_idleLoopA" => {
                if speed > 300.0 && self.rand() > 0.6 {
                    "B4_actionProtectFace"
                } else if speed > 200.0 && self.rand() > 0.8 {
                    "B3_LA_PrayingBody"
                } else if speed > 300.0 {
                    "B5_LaToLb_leanfwd"
                } else if speed >= 10.0 {
                    "B2_idleLoopA"
                } else {
                    "dude_idle"
                }
            }
            "B4_actionProtectFace" => {
                if speed <= 300.0 || self.rand() <= 0.8 {
                    "B2_idleLoopA"
                } else {
                    "B3_LA_PrayingBody"
                }
            }
            "B3_LA_PrayingBody" => {
                if speed <= 300.0 || self.rand() <= 0.3 {
                    "B2_idleLoopA"
                } else {
                    "B5_LaToLb_leanfwd"
                }
            }
            _ => {
                const B: [&str; 6] = [
                    "B6_idleLoopB",
                    "B7_LB_legslifting",
                    "B8_LB_LookLeft",
                    "B9_LB_LookRight",
                    "B15_LB_LookAround",
                    "B16_LB_GrabsHelm",
                ];
                if speed < 10.0 {
                    "dude_idle"
                } else {
                    B[(self.rand() * 5.999) as usize]
                }
            }
        }
    }

    /// One frame: advance clips, mix them into the joints and face weights.
    pub fn update(
        &mut self,
        dt: f64,
        speed: f32,
        launched: bool,
        clips: &HashMap<String, Animation>,
        h: &mut Hierarchy,
        arrays: &mut HashMap<String, Vec<f32>>,
    ) {
        self.body_t += dt;
        self.face_t += dt;
        if let Some(p) = &mut self.prev {
            p.1 += dt;
            p.2 -= dt as f32 / BLEND;
        }
        if self.prev.as_ref().map(|p| p.2 <= 0.0).unwrap_or(false) {
            self.prev = None;
        }
        let len = clips.get(&self.body).map(|a| a.stop as f64).unwrap_or(1.0);
        if self.body_t >= len {
            let n = self.next(speed, launched).to_string();
            let t = if n == self.body {
                self.body_t - len
            } else {
                0.0
            };
            if n != self.body {
                self.prev = Some((std::mem::replace(&mut self.body, n), self.body_t, 1.0));
            }
            self.body_t = t;
        }
        let mut mix = Mix::default();
        if let Some(a) = clips.get(&self.body) {
            let w = self
                .prev
                .as_ref()
                .map(|p| 1.0 - p.2.clamp(0.0, 1.0))
                .unwrap_or(1.0);
            mix.add(h, a, self.body_t + a.start as f64, w.max(1e-3));
        }
        if let Some((name, t, w)) = &self.prev {
            if let Some(a) = clips.get(name) {
                mix.add(h, a, (*t).min(a.stop as f64), *w);
            }
        }
        // Face (`0x4a9e00`): windblast from 100 to 500, extreme from 500 to 700, idle below 50–75.
        let c = |x: f32| x.clamp(0.0, 1.0);
        let wind = c((speed - 100.0) / 400.0).powi(2);
        let extreme = c((speed - 500.0) / 200.0);
        let idle = 1.0 - ((speed - 50.0) / 25.0).clamp(0.0, 1.1);
        for (name, w) in [
            ("FA1_idleLoop", idle.max(0.0)),
            ("F1_WindblastCycle", wind * (1.0 - extreme)),
            ("F4_WindblastExtreme", extreme),
        ] {
            if let Some(a) = clips.get(name) {
                let len = (a.stop - a.start).max(0.01) as f64;
                mix.add(
                    h,
                    a,
                    a.start as f64 + self.face_t % len,
                    w.max(if name == "FA1_idleLoop" { 1e-3 } else { 0.0 }),
                );
            }
        }
        mix.apply(h, arrays);
    }
}

impl Default for Pilot {
    fn default() -> Self {
        Self::new()
    }
}
