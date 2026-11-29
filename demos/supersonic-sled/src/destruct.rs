//! Breakable scenery: the bridge, its rubble and track sections, the shack, the rock arch
//! and the canyon wall (`0x4a7770`, called every frame from the SledController update
//! `0x497300`).
//!
//! The pieces are pre-broken PhysX actors in the scene files (`enabled 0`). `0x4a6270`
//! sorts them by name into the controller's lists; a disabled actor is kinematic where
//! it stands (`0x691fb0`). The controller enables pieces and pushes them:
//!
//! - above 600 m/s, every bridge element and rubble piece 25 m behind the sled, track
//!   sections 50 m behind, shack pieces 25 to 50 m behind, with impulses scaled by the
//!   frame time and the speed;
//! - above 750 m/s between z = 2600 and 6000, with a chance of 0.4 · dt a frame, the
//!   arch: 0.25 s later every arch piece is enabled with a random horizontal force; for
//!   15 s their velocities are kept falling and under 50 m/s, then they freeze again;
//! - above 400 m/s between z = 2000 and 11000, with a chance of 0.8 · dt a frame, the
//!   canyon wall ("Collapsing canyon"): its rocks get a force of −1000 down and freeze
//!   again after 30 s.
//!
//! The first bridge element to go also shows the rubble shapes (hidden until then).

use crate::sim::World;
use glam::Vec3;

/// The SledController's piece lists (offsets of their std::vector in the controller).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Piece {
    /// `+0x364`: `br_p:br:BridgeElement`, `br_p:br:Rubble` outside the rubble scene.
    Bridge,
    /// `+0x37c`: `br_p:br:Rubble` of `rubble_SimScene`.
    Rubble,
    /// `+0x394`: `br_p:br:bridge_track`.
    Track,
    /// `+0x3c4`: `p_sk:shack:`.
    Shack,
    /// `+0x3dc`: `p_sk:Splinter` (no such actors ship).
    Splinter,
    /// `+0x3f4`: `arch:arch:slot`, the canyon wall.
    Slot,
    /// `+0x40c`: `arch:arch:arch`.
    Arch,
}

impl Piece {
    /// `0x4a6270`: the merged scene's actors are tested against the prefixes in order;
    /// `shack_SimScene` and `rubble_SimScene` stay separate scenes with their own
    /// tests. Matching is a case-insensitive substring search (`0x678c70`).
    pub fn classify(scene: &str, actor: &str) -> Option<Piece> {
        let n = actor.to_ascii_lowercase();
        let has = |p: &str| n.contains(p);
        match scene {
            "shack_SimScene" => has("p_sk:shack:").then_some(Piece::Shack),
            "rubble_SimScene" => {
                if has("br_p:br:rubble") {
                    Some(Piece::Rubble)
                } else if has("br_p:br:bridgeelement") {
                    Some(Piece::Bridge)
                } else {
                    None
                }
            }
            _ => {
                if has("br_p:br:bridgeelement") || has("br_p:br:rubble") {
                    Some(Piece::Bridge)
                } else if has("br_p:br:bridge_track") {
                    Some(Piece::Track)
                } else if has("p_sk:shack:") {
                    Some(Piece::Shack)
                } else if has("p_sk:splinter") {
                    Some(Piece::Splinter)
                } else if has("arch:arch:slot") {
                    Some(Piece::Slot)
                } else if has("arch:arch:arch") {
                    Some(Piece::Arch)
                } else {
                    None
                }
            }
        }
    }
}

/// The controller's event state (`+0x328` …).
#[derive(Default, Clone, Debug)]
pub struct State {
    /// `+0x348`: the bridge has started to go (rubble shown, collapse sound).
    pub bridge_broken: bool,
    /// `+0x328`, `+0x68`: the arch event and its start time.
    pub arch_started: bool,
    pub arch_start: f64,
    /// `+0x329`, `+0x330`: arch pieces enabled, seconds since.
    pub arch_pushed: bool,
    pub arch_t: f64,
    /// `+0x338`, `+0x339`, `+0x340`: the canyon wall.
    pub slot_started: bool,
    pub slot_pushed: bool,
    pub slot_t: f64,
    /// Simulation time (the demo clock `+0x5e0`).
    pub time: f64,
    /// Events for sound and particles this frame: (piece, position).
    pub events: Vec<(Piece, Vec3)>,
    /// The bridge started to go this frame (the collapse sound, `0x506a30`).
    pub bridge_fall: bool,
    /// A shack piece went this frame (the shack debris starts unless running, `0x4a7770`).
    pub shack_hit: bool,
    /// The arch event started this frame (its debris starts, `0x4a7610`).
    pub arch_fall: bool,
}

fn list(w: &World, p: Piece) -> Vec<usize> {
    (0..w.actors.len())
        .filter(|&i| w.actors[i].piece == Some(p))
        .collect()
}

/// `0x4a7770`.
pub fn update(w: &mut World, dt: f32) {
    let Some(ci) = w.sled.chassis else { return };
    w.destruct.events.clear();
    w.destruct.bridge_fall = false;
    w.destruct.shack_hit = false;
    w.destruct.arch_fall = false;
    w.destruct.time += dt as f64;
    let sled = w.position(ci);
    let z = sled.z;
    let speed = w.sled.speed;
    let now = w.destruct.time;

    // The arch.
    if !w.destruct.arch_started && speed > 750.0 && 2600.0 < z && z < 6000.0 {
        let p = dt * 0.4;
        if 1.0 - p < w.rand_range(0.0, 1.0) {
            // `0x4a7610`: arch dust and debris start here.
            w.destruct.arch_started = true;
            w.destruct.arch_fall = true;
            w.destruct.arch_start = now;
            for i in list(w, Piece::Arch) {
                let at = w.position(i) - Vec3::Y * 2.0;
                w.destruct.events.push((Piece::Arch, at));
            }
        }
    }
    if w.destruct.arch_started && !w.destruct.arch_pushed && w.destruct.arch_start + 0.25 < now {
        for i in list(w, Piece::Arch) {
            w.set_enabled(i, true);
            let fx = w.rand_range(-10000.0, 10000.0);
            let fz = w.rand_range(-10000.0, 10000.0);
            w.force(i, Vec3::new(fx, 0.0, fz));
        }
        w.destruct.arch_pushed = true;
    }
    if w.destruct.arch_pushed && w.destruct.arch_t < 15.0 {
        w.destruct.arch_t += dt as f64;
        let arch = list(w, Piece::Arch);
        if w.destruct.arch_t <= 15.0 {
            for i in arch {
                let mut vel = w.linvel(i);
                let len = vel.length();
                if vel.y > 0.0 {
                    vel.y = 0.0;
                }
                w.set_linvel(i, if len <= 50.0 { vel } else { vel * (50.0 / len) });
            }
        } else {
            for i in arch {
                w.set_enabled(i, false);
            }
        }
    }

    // The canyon wall.
    if !w.destruct.slot_started && speed > 400.0 && 2000.0 < z && z < 11000.0 {
        let p = dt * 0.8;
        if 1.0 - p < w.rand_range(0.0, 1.0) {
            w.destruct.slot_started = true;
        }
    }
    if w.destruct.slot_started && !w.destruct.slot_pushed {
        for i in list(w, Piece::Slot) {
            w.set_enabled(i, true);
            let a = w.rand_range(0.0, 1.0);
            let c = w.rand_range(0.0, 1.0);
            w.force(i, Vec3::new(a + a, -1000.0, c * 3.0));
        }
        w.destruct.slot_pushed = true;
    }
    if w.destruct.slot_pushed && w.destruct.slot_t < 30.0 {
        w.destruct.slot_t += dt as f64;
        if w.destruct.slot_t > 30.0 {
            for i in list(w, Piece::Slot) {
                w.set_enabled(i, false);
            }
        }
    }

    if speed < 600.0 {
        return;
    }
    let dtf = dt;
    // Bridge elements, 25 m behind the sled.
    for i in list(w, Piece::Bridge) {
        if w.enabled(i) {
            continue;
        }
        let p = w.position(i);
        if p.z - z < -25.0 {
            if !w.destruct.bridge_broken {
                w.destruct.bridge_broken = true;
                w.destruct.bridge_fall = true;
            }
            w.set_enabled(i, true);
            let a = w.rand_range(-1.0, 1.0);
            let b = w.rand_range(-1.0, 1.0);
            w.impulse(
                i,
                Vec3::new(a * 50.0 * dtf, b * 50.0 * dtf, speed * 10.0 * dtf),
            );
            if w.rand_range(0.0, 1.0) > 0.8 {
                w.destruct.events.push((Piece::Bridge, p));
            }
        }
    }
    for i in list(w, Piece::Rubble) {
        if w.enabled(i) {
            continue;
        }
        if w.position(i).z - z < -25.0 {
            w.set_enabled(i, true);
            let a = w.rand_range(-1.0, 1.0);
            let b = w.rand_range(-0.2, 1.0);
            w.impulse(
                i,
                Vec3::new(a * 50.0 * dtf, b * 50.0 * dtf, speed * 2.0 * dtf),
            );
        }
    }
    // Track sections, 50 m behind, pushed down.
    for i in list(w, Piece::Track) {
        if w.enabled(i) {
            continue;
        }
        if w.position(i).z - z < -50.0 {
            w.set_enabled(i, true);
            w.impulse(i, Vec3::new(0.0, dtf * -200.0, speed * 0.0 * dtf));
        }
    }
    // The shack, 25 to 50 m behind.
    for i in list(w, Piece::Shack) {
        if w.enabled(i) {
            continue;
        }
        let p = w.position(i);
        let d = p.z - z;
        if d < -25.0 && -50.0 < d {
            w.set_enabled(i, true);
            let a = w.rand_range(-1.0, 1.0);
            let b = w.rand_range(0.0, 1.0);
            w.impulse(
                i,
                Vec3::new(a * 75.0 * dtf, b * 150.0 * dtf, speed * 5.0 * dtf),
            );
            if w.rand_range(0.0, 1.0) > 0.3 {
                w.destruct.events.push((Piece::Shack, p));
            }
            w.destruct.shack_hit = true;
        }
    }
    for i in list(w, Piece::Splinter) {
        if w.enabled(i) {
            continue;
        }
        let d = w.position(i).z - z;
        if d < -25.0 && -50.0 < d {
            w.set_enabled(i, true);
            let a = w.rand_range(-1.0, 1.0);
            let b = w.rand_range(0.0, 1.0);
            w.impulse(
                i,
                Vec3::new(a * 5.0 * dtf, b * 100.0 * dtf, speed * 0.5 * dtf),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classify_follows_the_prefix_order() {
        let c = Piece::classify;
        assert_eq!(
            c("bridge_SimScene", "br_p:br:BridgeElement12_SimActor"),
            Some(Piece::Bridge)
        );
        assert_eq!(
            c("bridge_SimScene", "br_p:br:bridge_track_section_3_SimActor"),
            Some(Piece::Track)
        );
        assert_eq!(
            c("rubble_SimScene", "br_p:br:Rubble17_SimActor"),
            Some(Piece::Rubble)
        );
        assert_eq!(
            c("rubble_SimScene", "br_p:br:BridgeElement3_SimActor"),
            Some(Piece::Bridge)
        );
        assert_eq!(
            c("shack_SimScene", "p_sk:shack:SHACK_4_SimActor"),
            Some(Piece::Shack)
        );
        assert_eq!(
            c("terrain_SimScene", "arch:arch:ARCH_101_SimActor"),
            Some(Piece::Arch)
        );
        assert_eq!(
            c("terrain_SimScene", "arch:arch:SLOT_rocks_06_SimActor"),
            Some(Piece::Slot)
        );
        assert_eq!(c("terrain_SimScene", "arch:arch:Cutter_02_SimActor"), None);
        assert_eq!(c("bunker_SimScene", "b_p:crate_1_SimActor"), None);
    }
}
