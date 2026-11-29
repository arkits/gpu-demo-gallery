//! Animations: BitSquid's interleaved key streams (decoded as the job DLL
//! `job_animation_player_win32_dev.dll` does: 0x10001ac0 sync, 0x10001d70 stream,
//! 0x100027e0/0x10002920 evaluation), bones lists and state machines.

use glam::{Mat4, Quat, Vec3, Vec4};

use crate::res::reader::Rd;

const PACK: f32 = 1.525_925_5e-5 * 20.0;

fn unpack_pos(a: u16, b: u16, c: u16) -> Vec3 {
    Vec3::new(
        a as f32 * 1.525_925_5e-5 * 20.0 - 10.0,
        b as f32 * PACK - 10.0,
        c as f32 * PACK - 10.0,
    )
}

/// 0x10001a10: smallest-three quaternion, 10 bits each, largest index in bits 0-1.
fn unpack_quat(w: u32) -> Vec4 {
    let big = (w & 3) as usize;
    let a = (w >> 2 & 0x3ff) as f32 * 0.001_464_843_8 - 0.75;
    let b = (w >> 12 & 0x3ff) as f32 * 0.001_464_843_8 - 0.75;
    let c = (w >> 22) as f32 * 0.001_464_843_8 - 0.75;
    let mut q = [0.0f32; 4];
    q[big] = (1.0 - a * a - b * b - c * c).sqrt();
    q[(big + 1) & 3] = a;
    q[(big + 2) & 3] = b;
    q[(big + 3) & 3] = c;
    Vec4::from_array(q)
}

#[derive(Clone, Copy, Default)]
struct Key<T: Copy> {
    t: f32,
    v: T,
}

#[derive(Clone, Copy, Default)]
struct Bone {
    pos: [Key<Vec3>; 4],
    rot: [Key<Vec4>; 4],
}

pub struct Animation {
    pub data: Vec<u8>,
    pub bones: u32,
    pub length: f32,
}

impl Animation {
    pub fn parse(d: &[u8]) -> Option<Animation> {
        let mut r = Rd::new(d);
        if r.u16() != 0 {
            return None;
        }
        let bones = r.u32();
        let length = r.f32();
        Some(Animation {
            data: d.to_vec(),
            bones,
            length,
        })
    }
}

/// Catmull-Rom Hermite of 0x10002300 / 0x10002520 (component-wise).
fn hermite<T>(p0: T, p1: T, p2: T, p3: T, t1: f32, t2: f32, t: f32) -> T
where
    T: Copy
        + std::ops::Sub<Output = T>
        + std::ops::Mul<f32, Output = T>
        + std::ops::Add<Output = T>,
{
    let s = (t - t1) / (t2 - t1);
    let s2 = s * s;
    let s3 = s2 * s;
    let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
    let h10 = s3 - 2.0 * s2 + s;
    let h01 = 3.0 * s2 - 2.0 * s3;
    let h11 = s3 - s2;
    let m1 = (p2 - p0) * 0.5;
    let m2 = (p3 - p1) * 0.5;
    p1 * h00 + m1 * h10 + p2 * h01 + m2 * h11
}

fn eval<T>(k: &[Key<T>; 4], t: f32) -> T
where
    T: Copy
        + std::ops::Sub<Output = T>
        + std::ops::Mul<f32, Output = T>
        + std::ops::Add<Output = T>,
{
    if k[3].t <= t {
        return k[3].v;
    }
    if t < k[2].t {
        hermite(k[0].v, k[1].v, k[2].v, k[3].v, k[1].t, k[2].t, t)
    } else {
        hermite(k[1].v, k[2].v, k[3].v, k[3].v, k[2].t, k[3].t, t)
    }
}

/// Plays one animation stream forward.
pub struct Stream {
    bones: Vec<Bone>,
    /// Byte offset of the next item and of the sync item.
    pos: usize,
    sync: usize,
    pub t: f32,
    pub ended: bool,
}

impl Stream {
    pub fn new(a: &Animation) -> Stream {
        let mut s = Stream {
            bones: vec![Bone::default(); a.bones as usize],
            pos: 10,
            sync: 10,
            t: 0.0,
            ended: false,
        };
        s.pos = s.read_sync(a);
        s
    }

    fn read_sync(&mut self, a: &Animation) -> usize {
        let mut r = Rd::at(&a.data, self.sync);
        self.ended = false;
        let ty = r.u16();
        for b in &mut self.bones {
            let (p, q) = if ty == 1 {
                let p = unpack_pos(r.u16(), r.u16(), r.u16());
                (p, unpack_quat(r.u32()))
            } else {
                let p = Vec3::new(r.f32(), r.f32(), r.f32());
                (p, Vec4::new(r.f32(), r.f32(), r.f32(), r.f32()))
            };
            b.pos = [Key { t: 0.0, v: p }; 4];
            b.rot = [Key { t: 0.0, v: q }; 4];
        }
        r.p
    }

    /// Restarts at time 0 (looping).
    pub fn restart(&mut self, a: &Animation) {
        self.pos = self.read_sync(a);
        self.t = 0.0;
    }

    /// 0x10001d70: consume the items needed for time `t`.
    pub fn advance(&mut self, a: &Animation, t: f32) {
        self.t = t;
        let d = &a.data;
        loop {
            let mut r = Rd::at(d, self.pos);
            if r.p + 2 > d.len() {
                self.ended = true;
                return;
            }
            let w0 = r.u16();
            let kind = if w0 & 0xc000 != 0 { w0 & 0xc000 } else { w0 };
            match kind {
                0x8000 => {
                    let w1 = r.u16();
                    let bone = (w0 >> 4 & 0x3ff) as usize;
                    let kt = ((((w0 as u32) << 16) | w1 as u32) & 0xfffff) as f32 * 0.001;
                    let Some(b) = self.bones.get_mut(bone) else {
                        return;
                    };
                    if t < b.pos[2].t {
                        return;
                    }
                    let p = unpack_pos(r.u16(), r.u16(), r.u16());
                    b.pos.rotate_left(1);
                    b.pos[3] = Key { t: kt, v: p };
                    self.pos = r.p;
                }
                0xc000 => {
                    let w1 = r.u16();
                    let bone = (w0 >> 4 & 0x3ff) as usize;
                    let kt = ((((w0 as u32) << 16) | w1 as u32) & 0xfffff) as f32 * 0.001;
                    let Some(b) = self.bones.get_mut(bone) else {
                        return;
                    };
                    if t < b.rot[2].t {
                        return;
                    }
                    let mut q = unpack_quat(r.u32());
                    if b.rot[3].v.dot(q) < 0.0 {
                        q = -q;
                    }
                    b.rot.rotate_left(1);
                    b.rot[3] = Key { t: kt, v: q };
                    self.pos = r.p;
                }
                2 => {
                    r.u16();
                    let bt = r.f32();
                    if bt > t {
                        return;
                    }
                    self.pos = r.p;
                }
                3 => {
                    self.ended = true;
                    return;
                }
                4 => {
                    let bone = r.u16() as usize;
                    let kt = r.f32();
                    let Some(b) = self.bones.get_mut(bone) else {
                        return;
                    };
                    if t < b.pos[2].t {
                        return;
                    }
                    let p = Vec3::new(r.f32(), r.f32(), r.f32());
                    b.pos.rotate_left(1);
                    b.pos[3] = Key { t: kt, v: p };
                    self.pos = r.p;
                }
                5 => {
                    let bone = r.u16() as usize;
                    let kt = r.f32();
                    let Some(b) = self.bones.get_mut(bone) else {
                        return;
                    };
                    if t < b.rot[2].t {
                        return;
                    }
                    let mut q = Vec4::new(r.f32(), r.f32(), r.f32(), r.f32());
                    if b.rot[3].v.dot(q) < 0.0 {
                        q = -q;
                    }
                    b.rot.rotate_left(1);
                    b.rot[3] = Key { t: kt, v: q };
                    self.pos = r.p;
                }
                _ => {
                    self.ended = true;
                    return;
                }
            }
        }
    }

    pub fn pose(&self, bone: usize) -> (Vec3, Quat) {
        let b = &self.bones[bone];
        let p = eval(&b.pos, self.t);
        let q = eval(&b.rot, self.t);
        (p, Quat::from_vec4(q).normalize())
    }

    pub fn bone_count(&self) -> usize {
        self.bones.len()
    }
}

pub fn parse_bones(d: &[u8]) -> Vec<String> {
    let mut r = Rd::new(d);
    r.list(|r| r.string())
}

#[derive(Clone, Debug)]
pub struct State {
    pub animation: String,
    pub looping: bool,
    /// (event, target state, blend time)
    pub transitions: Vec<(u32, u32, f32)>,
    /// (time, event)
    pub markers: Vec<(f32, u32, u32)>,
}

#[derive(Clone, Debug)]
pub struct StateMachine {
    pub states: Vec<State>,
    pub initial: u32,
}

/// State machines (read order of 0x43e620 → 0x43e540 → 0x43e450); one layer here.
pub fn parse_state_machine(d: &[u8]) -> Option<StateMachine> {
    let mut r = Rd::new(d);
    let mut layers = r.list(|r| {
        let states = r.list(|r| State {
            animation: r.string(),
            looping: r.u8() != 0,
            transitions: r.list(|r| (r.u32(), r.u32(), r.f32())),
            markers: r.list(|r| (r.f32(), r.u32(), r.u32())),
        });
        StateMachine {
            states,
            initial: r.u32(),
        }
    });
    if layers.is_empty() {
        None
    } else {
        Some(layers.remove(0))
    }
}

/// Local transform of an animated node (no scale; rotation then translation).
pub fn local(p: Vec3, q: Quat) -> Mat4 {
    Mat4::from_rotation_translation(q, p)
}

/// A unit's animation state: its state machine, the playing stream and the one
/// being blended out.
pub struct Player {
    pub sm: StateMachine,
    /// Animation per state (loaded once).
    anims: Vec<Option<std::rc::Rc<Animation>>>,
    /// Bone channel → node index.
    pub nodes: Vec<Option<usize>>,
    pub state: usize,
    stream: Option<Stream>,
    t: f32,
    /// Previous pose being blended out: (pose per channel, blend time, elapsed).
    fade: Option<(Vec<(Vec3, Quat)>, f32, f32)>,
    /// Events from markers passed this update: (time, event hash).
    pub fired: Vec<u32>,
}

impl Player {
    pub fn new(
        sm: StateMachine,
        anims: Vec<Option<std::rc::Rc<Animation>>>,
        nodes: Vec<Option<usize>>,
    ) -> Player {
        let state = sm.initial as usize;
        let mut p = Player {
            sm,
            anims,
            nodes,
            state,
            stream: None,
            t: 0.0,
            fade: None,
            fired: Vec::new(),
        };
        p.enter(state, 0.0);
        p
    }

    fn current_pose(&self) -> Vec<(Vec3, Quat)> {
        let Some(s) = &self.stream else {
            return Vec::new();
        };
        let mut out: Vec<(Vec3, Quat)> = (0..s.bone_count()).map(|b| s.pose(b)).collect();
        if let Some((old, blend, el)) = &self.fade {
            let w = if *blend > 0.0 {
                (el / blend).min(1.0)
            } else {
                1.0
            };
            for (i, o) in out.iter_mut().enumerate() {
                if let Some(prev) = old.get(i) {
                    o.0 = prev.0.lerp(o.0, w);
                    let q = if prev.1.dot(o.1) < 0.0 { -o.1 } else { o.1 };
                    o.1 = prev.1.lerp(q, w).normalize();
                }
            }
        }
        out
    }

    fn enter(&mut self, state: usize, blend: f32) {
        if blend > 0.0 && self.stream.is_some() {
            self.fade = Some((self.current_pose(), blend, 0.0));
        } else {
            self.fade = None;
        }
        self.state = state;
        self.t = 0.0;
        self.stream = self
            .anims
            .get(state)
            .and_then(|a| a.as_ref())
            .map(|a| Stream::new(a));
        if let Some(s) = &mut self.stream {
            s.advance(self.anims[state].as_ref().unwrap(), 0.0);
        }
        // Markers at time 0 fire on entry.
        let markers: Vec<u32> = self.sm.states.get(state).map_or(Vec::new(), |s| {
            s.markers
                .iter()
                .filter(|m| m.0 <= 0.0)
                .map(|m| m.1)
                .collect()
        });
        self.fired.extend(markers);
    }

    /// Unit.animation_event: takes the state's transition for `event`.
    pub fn event(&mut self, event: u32) -> bool {
        let Some(st) = self.sm.states.get(self.state) else {
            return false;
        };
        if let Some(&(_, target, blend)) = st.transitions.iter().find(|t| t.0 == event) {
            self.enter(target as usize, blend);
            true
        } else {
            false
        }
    }

    pub fn update(&mut self, dt: f32) {
        let Some(anim) = self.anims.get(self.state).and_then(|a| a.clone()) else {
            return;
        };
        let st = self.sm.states[self.state].clone();
        let t0 = self.t;
        let mut t1 = t0 + dt;
        if let Some(f) = &mut self.fade {
            f.2 += dt;
            if f.2 >= f.1 {
                self.fade = None;
            }
        }
        for m in &st.markers {
            if m.0 > t0 && m.0 <= t1 {
                self.fired.push(m.1);
            }
        }
        if t1 >= anim.length {
            if st.looping {
                t1 -= anim.length;
                if let Some(s) = &mut self.stream {
                    s.restart(&anim);
                }
                for m in &st.markers {
                    if m.0 <= t1 {
                        self.fired.push(m.1);
                    }
                }
            } else {
                t1 = anim.length;
            }
        }
        self.t = t1;
        if let Some(s) = &mut self.stream {
            s.advance(&anim, t1);
        }
    }

    /// Writes the animated local transforms. Channel 0 is the root, composed with
    /// the unit's pose.
    pub fn apply(&self, local: &mut [Mat4], root: Mat4) {
        for (ch, (p, q)) in self.current_pose().into_iter().enumerate() {
            let Some(Some(n)) = self.nodes.get(ch) else {
                continue;
            };
            let m = local_tr(p, q);
            if *n == 0 {
                // The root channel is root motion (see the loop handling of
                // 0x10001000), not part of the pose: node 0 stays the unit pose.
                local[0] = root;
            } else if let Some(l) = local.get_mut(*n) {
                *l = m;
            }
        }
    }

    pub fn time(&self) -> f32 {
        self.t
    }
}

fn local_tr(p: Vec3, q: Quat) -> Mat4 {
    local(p, q)
}
