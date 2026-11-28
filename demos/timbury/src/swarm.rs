//! The swarm: the program's flock of 40 beetles (`FUN_004194f0` sets it up,
//! `FUN_00421610` steps it, `FUN_00421840` gathers neighbors,
//! `FUN_004219d0` steers, `FUN_0040f9a0` places each bug). It enters the
//! scene 36 seconds into the show (`FUN_0041a600`), bursting from a point
//! under the nest plant, and steers toward eleven animated targets
//! (`swarm_b`…`swarm_s6`) while shying from Timbury's head. A restart sends
//! every bug back (`FUN_0041a3a0`).
//!
//! The program steps once per drawn frame with the frame's time; the port
//! steps at a fixed 60 Hz [I], so every build and every frozen moment sees
//! the same flight, and replays the steps from 36 s when time goes back.
use glam::{EulerRot, Quat, Vec3};

/// When the swarm joins the scene, in seconds of the show.
pub const START: f64 = 36.0;
/// The port's fixed step [I].
pub const STEP: f64 = 1.0 / 60.0;
/// Where the bugs set out from (0x6404fc).
pub const SPAWN: Vec3 = Vec3::new(88.959, -124.144, -174.591);
/// The animated targets, in the program's list (0x6403dc).
pub const TARGETS: [&str; 11] = [
    "swarm_b", "swarm_b1", "swarm_b2", "swarm_b3", "swarm_s", "swarm_s1", "swarm_s2", "swarm_s3",
    "swarm_s4", "swarm_s5", "swarm_s6",
];
/// The joint the swarm shies from (0x640508).
pub const SHY_OF: &str = "BL_Head_J";

/// The swarm's settings, as `FUN_004194f0` files them over the defaults.
const SEPARATION: f32 = 1.0;
const ALIGNMENT: f32 = 1.0;
const CENTRE: f32 = 100.0;
const SLOWEST: f32 = 40.0;
const FASTEST: f32 = 400.0;
const SPEED_UP: f32 = 40.0;
const SLOW_DOWN: f32 = 40.0;
const TURN: f32 = 0.55;
const NEIGHBORHOOD: f32 = 100.0;
const TILT: f32 = 6.0;
const TILT_RATE: f32 = 1.0;
const BOB: f32 = 5.0;
const BOB_RATE: f32 = 1.0;
/// Pull a + b/L + c/L² toward each target; the head pushes with −2/L².
const PULL: [f32; 3] = [0.5, 1.0, 2.0];
const PUSH: [f32; 3] = [0.0, 0.0, -2.0];

/// Microsoft's `rand`, which the program never seeds [I: the stream is the
/// port's own, so the flock's details differ from run to run of the original].
struct Rand(u32);

impl Rand {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(214_013).wrapping_add(2_531_011);
        (self.0 >> 16 & 0x7fff) as f32
    }

    /// A heading leaning up: (a, 1, b) for a, b in [−1, 1], normalized.
    fn heading(&mut self) -> Vec3 {
        let a = self.next() * 6.103_702e-5 - 1.0;
        let b = self.next() * 6.103_702e-5 - 1.0;
        Vec3::new(a, 1.0, b).normalize()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Boid {
    pub position: Vec3,
    pub heading: Vec3,
    pub speed: f32,
    /// Roll about the heading, radians.
    pub tilt: f32,
    tilt_phase: f32,
    bob_phase: f32,
}

impl Boid {
    /// The bug's turn: +z along the heading, rolled by the tilt
    /// (rotation (−asin y, atan2(x, z), tilt), yaw outermost).
    pub fn turn(&self) -> Quat {
        let h = self.heading;
        let flat = Vec3::new(h.x, 0.0, h.z).length().max(1e-6);
        let yaw = (h.x / flat).atan2(h.z / flat);
        let pitch = -h.y.clamp(-1.0, 1.0).asin();
        Quat::from_euler(EulerRot::YXZ, yaw, pitch, self.tilt)
    }
}

pub struct Swarm {
    pub boids: Vec<Boid>,
    /// The show time stepped to; `None` before the swarm enters.
    time: Option<f64>,
}

impl Swarm {
    pub fn new(count: usize) -> Self {
        let mut rand = Rand(1);
        let boids = (0..count)
            .map(|_| {
                let speed = rand.next() * 0.010_986_663 + SLOWEST;
                let bob_phase = rand.next() * 1.917_534_5e-4 - std::f32::consts::PI;
                let tilt_phase = rand.next() * 1.917_534_5e-4 - std::f32::consts::PI;
                Boid {
                    position: SPAWN,
                    heading: rand.heading(),
                    speed,
                    tilt: 0.0,
                    tilt_phase,
                    bob_phase,
                }
            })
            .collect();
        Self { boids, time: None }
    }

    /// The flock at `seconds` into the show, or nothing before it enters.
    /// `places` gives the head and the targets at a moment.
    pub fn follow(
        &mut self,
        seconds: f64,
        mut places: impl FnMut(f64) -> (Vec3, Vec<Vec3>),
    ) -> &[Boid] {
        // Going back (a restart, a seek) starts the flock afresh. The program
        // re-deals speeds and headings on restart (`FUN_0041a3a0`); the port
        // deals the same ones again so every moment always looks alike [I].
        if seconds < START || self.time.is_some_and(|t| seconds < t) {
            if self.time.is_some() {
                *self = Self::new(self.boids.len());
            }
            if seconds < START {
                return &[];
            }
        }
        let mut now = self.time.unwrap_or(START);
        if self.time.is_none() {
            let (head, targets) = places(now);
            self.step(now as f32, STEP as f32, head, &targets);
        }
        while now + STEP <= seconds {
            now += STEP;
            let (head, targets) = places(now);
            self.step(now as f32, STEP as f32, head, &targets);
        }
        self.time = Some(now);
        &self.boids
    }

    /// One step of `FUN_00421610`.
    pub fn step(&mut self, time: f32, dt: f32, head: Vec3, targets: &[Vec3]) {
        let reach = NEIGHBORHOOD * NEIGHBORHOOD;
        let before = self.boids.clone();
        for (i, b) in self.boids.iter_mut().enumerate() {
            // FUN_00421840 over every other bug in reach.
            let (mut centre, mut along, mut apart, mut count) =
                (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, 0);
            for (j, o) in before.iter().enumerate() {
                let d = before[i].position - o.position;
                let d2 = d.length_squared();
                if j == i || !(1e-6..=reach).contains(&d2) {
                    continue;
                }
                centre += o.position;
                along += o.heading / d2;
                apart += d / d2;
                count += 1;
            }
            // FUN_004219d0.
            let mut want = Vec3::ZERO;
            if count > 0 {
                centre /= count as f32;
                let off = b.position - centre;
                let away = off / off.length_squared().max(1e-6);
                want = SEPARATION * apart + ALIGNMENT * along.normalize_or_zero() + CENTRE * away;
            }
            let pulls = targets.iter().map(|t| (*t, PULL));
            for (at, [a, k, c]) in pulls.chain([(head, PUSH)]) {
                let d = at - b.position;
                let l = d.length();
                if l > 1e-6 {
                    let w = (c / l + k) / l + a;
                    want += w * d / l;
                }
            }
            let want = want.normalize_or(b.heading);
            let rate = dt * TURN;
            let mut facing = want.dot(b.heading);
            if rate <= facing.abs() {
                b.heading = ((1.0 - rate) * b.heading + rate * want).normalize_or(b.heading);
                facing = want.dot(b.heading);
            } else {
                b.heading = want;
            }
            b.speed += if facing <= 0.0 {
                -SLOW_DOWN
            } else {
                SPEED_UP * facing
            } * dt;
            b.speed = b.speed.clamp(SLOWEST, FASTEST);
            b.position += dt * b.speed * b.heading;
            // Added every step, as the program adds it every frame.
            b.position.y += (BOB_RATE * time + b.bob_phase).sin() * BOB;
            b.tilt = (TILT_RATE * time + b.tilt_phase).sin() * TILT;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(_: f64) -> (Vec3, Vec<Vec3>) {
        let around: Vec<Vec3> = (0..11)
            .map(|i| {
                let a = i as f32 * 0.6;
                Vec3::new(200.0 * a.cos(), 150.0, 200.0 * a.sin())
            })
            .collect();
        (Vec3::new(100.0, 40.0, -100.0), around)
    }

    #[test]
    fn the_swarm_waits_then_flies_toward_its_targets() {
        let mut s = Swarm::new(40);
        assert!(s.follow(20.0, targets).is_empty());
        let first: Vec<Boid> = s.follow(START, targets).to_vec();
        assert_eq!(first.len(), 40);
        assert!(first.iter().all(|b| b.position.distance(SPAWN) < 20.0));
        let later = s.follow(46.0, targets).to_vec();
        let centre = later.iter().map(|b| b.position).sum::<Vec3>() / 40.0;
        assert!(
            centre.distance(Vec3::new(0.0, 150.0, 0.0)) < 400.0,
            "{centre}"
        );
        for b in &later {
            assert!(b.position.is_finite() && (SLOWEST..=FASTEST).contains(&b.speed));
            assert!((b.heading.length() - 1.0).abs() < 1e-3);
            let forward = b.turn() * Vec3::Z;
            assert!(forward.dot(b.heading) > 0.999, "{forward} {}", b.heading);
        }
        // Going back replays the same flight.
        let again = s.follow(46.0, targets).to_vec();
        assert_eq!(later[3].position, again[3].position);
        s.follow(40.0, targets);
        let replay = s.follow(46.0, targets).to_vec();
        assert_eq!(later[3].position, replay[3].position);
    }
}
