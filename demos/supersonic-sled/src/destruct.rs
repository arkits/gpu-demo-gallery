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
    /// The bridge debris starts this frame without a time limit (`0x4a7770` only).
    pub bridge_debris: bool,
    /// `+0x4c4`: a demolition blast is due (the B key sets it).
    pub demolish: bool,
    /// `+0x4c8`, `+0x4d0`: seconds since the last blast (0 when idle), blasts so far.
    pub demolish_t: f64,
    pub demolish_n: u32,
    /// `+0x190`: seconds with every skid constraint broken.
    pub derailed_t: f64,
    /// `+0x524`: the sled is to break apart (the "!" button, or 10 s off the track).
    pub explode: bool,
}

/// The bridge's extent along the track and its eight track sections (`0x497300`).
pub const BRIDGE_Z0: f32 = 6251.5;
pub const BRIDGE_Z1: f32 = 6858.699;
pub const SECTION: f32 = 75.8999;
/// A skid past this leaves the end of the track.
pub const TRACK_END: f32 = 11852.5;

fn list(w: &World, p: Piece) -> Vec<usize> {
    (0..w.actors.len())
        .filter(|&i| w.actors[i].piece == Some(p))
        .collect()
}

/// The SledController's destruction work for one frame, in `0x497300`'s order: the
/// scenery triggers (`0x4a7770`), the skid constraints, a demolition blast, the damping
/// of rising bridge pieces (`0x4ad6a0`) and the blast timer.
pub fn update(w: &mut World, dt: f32) {
    if w.sled.chassis.is_none() {
        return;
    }
    scenery(w, dt);
    skids(w, dt);
    if w.destruct.demolish {
        w.destruct.demolish = false;
        w.destruct.demolish_t += dt as f64;
        blast(w);
    }
    damp_rising(w);
    let d = &mut w.destruct;
    if d.demolish_t > 0.0 {
        d.demolish_t += dt as f64;
    }
    if d.demolish_t > 0.1 {
        if d.demolish_n == 6 {
            collapse(w);
            w.destruct.demolish_t = 0.0;
            w.destruct.demolish_n = 0;
        } else {
            d.demolish = true;
            d.demolish_t = 0.01;
            d.demolish_n += 1;
        }
    }
}

/// `0x497300`: a skid's point-on-line constraint breaks past the end of the track or
/// over a fallen bridge section; ten seconds with all four broken, the sled explodes.
fn skids(w: &mut World, dt: f32) {
    let track = list(w, Piece::Track);
    let mut intact = 0;
    for k in 0..w.skids.len() {
        if w.skids[k].broken {
            continue;
        }
        let z = w.skid_position(k).z;
        if TRACK_END < z {
            w.break_skid(k);
        }
        for (s, &i) in track.iter().enumerate() {
            if w.enabled(i) {
                let a = s as f32 * SECTION + BRIDGE_Z0;
                if a < z && z < a + SECTION {
                    w.break_skid(k);
                    break;
                }
            }
        }
        // Counted even when it broke just now.
        intact += 1;
    }
    if intact == 0 {
        w.destruct.derailed_t += dt as f64;
        if w.destruct.derailed_t > 10.0 {
            w.destruct.explode = true;
        }
    }
}

/// The push on a piece at `p` from a blast at `c`: away from it, strength / (d² + 0.01),
/// at most `strength` (`std::min`), x scaled by `xs`.
fn push(p: Vec3, c: Vec3, strength: f32, xs: f32) -> Vec3 {
    let d = p - c;
    let s = (1.0 / (d.length_squared() + 0.01) * strength).min(strength);
    Vec3::new(d.x * s * xs, d.y * s, d.z * s)
}

/// One demolition blast (`0x497300` with `+0x4c4` set): centred on a random bridge
/// element (one retry if it has gone), moved to x = 0; bridge elements within 1/8 of the
/// bridge's length, rubble within 0.175 and track sections within 1/8 are enabled and
/// pushed away, 12000, 3000 and 120000 strong.
fn blast(w: &mut World) {
    // Three draws whose values the blast never uses.
    let _ = w.rand_range(-10.0, 10.0);
    let _ = w.rand_range(-100.0, 10.0);
    let _ = w.rand_range(BRIDGE_Z0, BRIDGE_Z1);
    let r1 = (BRIDGE_Z1 - BRIDGE_Z0) * 0.125;
    let r2 = (BRIDGE_Z1 - BRIDGE_Z0) * 0.175;
    let bridge = list(w, Piece::Bridge);
    if bridge.is_empty() {
        return;
    }
    let mut e = bridge[w.crt_rand() as usize % bridge.len()];
    if w.enabled(e) {
        e = bridge[w.crt_rand() as usize % bridge.len()];
    }
    let mut c = w.position(e);
    c.x = 0.0;
    for &i in &bridge {
        if w.enabled(i) {
            continue;
        }
        let p = w.position(i);
        if p.distance(c) < r1 {
            if !w.destruct.bridge_broken {
                w.destruct.bridge_broken = true;
                w.destruct.bridge_fall = true;
            }
            let j = push(p, c, 12000.0, 1.1);
            w.set_enabled(i, true);
            w.impulse(i, j);
            if w.rand_range(0.0, 1.0) > 0.8 {
                w.destruct.events.push((Piece::Bridge, p));
            }
        }
    }
    for i in list(w, Piece::Rubble) {
        if w.enabled(i) {
            continue;
        }
        let p = w.position(i);
        if p.distance(c) < r2 {
            let j = push(p, c, 3000.0, 1.0);
            w.set_enabled(i, true);
            w.impulse(i, j);
        }
    }
    // The rubble shapes show once the bridge has gone (`+0x3b8`): `bridge_broken`.
    for i in list(w, Piece::Track) {
        if w.enabled(i) {
            continue;
        }
        let p = w.position(i);
        if p.distance(c) < r1 {
            let j = push(p, c, 120000.0, 1.0);
            w.set_enabled(i, true);
            w.impulse(i, j);
        }
    }
}

/// `0x4ad250`, after the seventh blast: everything still standing drops.
fn collapse(w: &mut World) {
    for p in [Piece::Bridge, Piece::Rubble, Piece::Track] {
        for i in list(w, p) {
            if !w.enabled(i) {
                w.set_enabled(i, true);
                w.impulse(i, Vec3::new(0.0, -1.0, 0.0));
            }
        }
    }
}

/// `0x4ad6a0`, every frame: falling bridge elements and rubble more than 25 m up lose
/// 5% of a rising velocity. The rubble loop reads its heights from the bridge list at
/// the same index (as the original does).
fn damp_rising(w: &mut World) {
    let bridge = list(w, Piece::Bridge);
    let rubble = list(w, Piece::Rubble);
    for (k, &i) in bridge.iter().chain(rubble.iter()).enumerate() {
        if !w.enabled(i) {
            continue;
        }
        let at = if k < bridge.len() {
            i
        } else {
            *bridge.get(k - bridge.len()).unwrap_or(&i)
        };
        let mut v = w.linvel(i);
        if w.position(at).y > 25.0 && v.y > 0.0 {
            v.y -= v.y * 0.05;
            w.set_linvel(i, v);
        }
    }
}

/// `0x4a7770`.
fn scenery(w: &mut World, dt: f32) {
    let Some(ci) = w.sled.chassis else { return };
    w.destruct.events.clear();
    w.destruct.bridge_fall = false;
    w.destruct.shack_hit = false;
    w.destruct.arch_fall = false;
    w.destruct.bridge_debris = false;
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
                w.destruct.bridge_debris = true;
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
