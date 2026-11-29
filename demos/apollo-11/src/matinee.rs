//! Matinee (UInterpData) playback: director cuts, camera move tracks, fades
//! and float property tracks, evaluated like FInterpCurve (with
//! AutoSetTangents for CIM_CurveAuto / CIM_CurveAutoClamped keys).

use glam::{Quat, Vec3};

use crate::scene::{World, rotator_quat};
use crate::ue::{Props, Value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Linear,
    CurveAuto,
    Constant,
    CurveUser,
    CurveBreak,
    CurveAutoClamped,
}

#[derive(Clone, Debug)]
pub struct Point<T> {
    pub t: f32,
    pub v: T,
    pub arrive: T,
    pub leave: T,
    pub mode: Mode,
}

pub trait Lerp: Copy + Default {
    fn add(self, o: Self) -> Self;
    fn sub(self, o: Self) -> Self;
    fn scale(self, s: f32) -> Self;
    fn comps(self) -> Vec<f32>;
    fn from_comps(c: &[f32]) -> Self;
}

impl Lerp for f32 {
    fn add(self, o: Self) -> Self { self + o }
    fn sub(self, o: Self) -> Self { self - o }
    fn scale(self, s: f32) -> Self { self * s }
    fn comps(self) -> Vec<f32> { vec![self] }
    fn from_comps(c: &[f32]) -> Self { c[0] }
}
impl Lerp for Vec3 {
    fn add(self, o: Self) -> Self { self + o }
    fn sub(self, o: Self) -> Self { self - o }
    fn scale(self, s: f32) -> Self { self * s }
    fn comps(self) -> Vec<f32> { vec![self.x, self.y, self.z] }
    fn from_comps(c: &[f32]) -> Self { Vec3::new(c[0], c[1], c[2]) }
}

#[derive(Clone, Debug, Default)]
pub struct Curve<T> {
    pub points: Vec<Point<T>>,
}

const KINDA_SMALL: f32 = 1e-4;

/// ClampFloatTangent / ComputeClampableFloatVectorCurveTangent (4.2).
fn clamped_tangent(pt: f32, pv: f32, ct: f32, cv: f32, nt: f32, nv: f32) -> f32 {
    let prev_to_next_t = (nt - pt).max(KINDA_SMALL);
    let prev_to_cur_t = (ct - pt).max(KINDA_SMALL);
    let cur_to_next_t = (nt - ct).max(KINDA_SMALL);
    let prev_to_cur_h = cv - pv;
    let cur_to_next_h = nv - cv;
    if (prev_to_cur_h >= 0.0 && cur_to_next_h <= 0.0) || (prev_to_cur_h <= 0.0 && cur_to_next_h >= 0.0) {
        return 0.0;
    }
    let tangent = (nv - pv) / prev_to_next_t;
    let a = prev_to_cur_h / prev_to_cur_t;
    let b = cur_to_next_h / cur_to_next_t;
    let limit = 3.0 * a.abs().min(b.abs());
    tangent.clamp(-limit, limit)
}

impl<T: Lerp> Curve<T> {
    /// FInterpCurve::AutoSetTangents (Tension 0, not looped).
    pub fn auto_set_tangents(&mut self) {
        let n = self.points.len();
        for i in 0..n {
            let pi = if i == 0 { 0 } else { i - 1 };
            let ni = if i + 1 >= n { n - 1 } else { i + 1 };
            let (p, c, nx) = (self.points[pi].clone(), self.points[i].clone(), self.points[ni].clone());
            let tangent = match c.mode {
                Mode::CurveAuto | Mode::CurveAutoClamped => {
                    if i == 0 || i == n - 1 {
                        T::default()
                    } else if c.mode == Mode::CurveAutoClamped {
                        let (pc, cc, nc) = (p.v.comps(), c.v.comps(), nx.v.comps());
                        let t: Vec<f32> = (0..pc.len()).map(|k| clamped_tangent(p.t, pc[k], c.t, cc[k], nx.t, nc[k])).collect();
                        T::from_comps(&t)
                    } else {
                        let d = (nx.t - p.t).max(KINDA_SMALL);
                        c.v.sub(p.v).add(nx.v.sub(c.v)).scale(1.0 / d)
                    }
                }
                Mode::Linear => {
                    // linear segments ignore tangents
                    T::default()
                }
                _ => continue,
            };
            self.points[i].arrive = tangent;
            self.points[i].leave = tangent;
        }
    }

    pub fn eval(&self, t: f32, default: T) -> T {
        let n = self.points.len();
        if n == 0 {
            return default;
        }
        if n < 2 || t <= self.points[0].t {
            return self.points[0].v;
        }
        if t >= self.points[n - 1].t {
            return self.points[n - 1].v;
        }
        let i = self.points.iter().rposition(|p| p.t <= t).unwrap();
        let (a, b) = (&self.points[i], &self.points[i + 1]);
        let diff = b.t - a.t;
        if diff <= 0.0 || a.mode == Mode::Constant {
            return a.v;
        }
        let alpha = (t - a.t) / diff;
        if a.mode == Mode::Linear {
            return a.v.add(b.v.sub(a.v).scale(alpha));
        }
        // FMath::CubicInterp(P0, T0, P1, T1, A)
        let (a2, a3) = (alpha * alpha, alpha * alpha * alpha);
        let h00 = 2.0 * a3 - 3.0 * a2 + 1.0;
        let h10 = a3 - 2.0 * a2 + alpha;
        let h01 = -2.0 * a3 + 3.0 * a2;
        let h11 = a3 - a2;
        a.v.scale(h00).add(a.leave.scale(diff * h10)).add(b.v.scale(h01)).add(b.arrive.scale(diff * h11))
    }
}

fn mode_of(s: &str) -> Mode {
    match s {
        "CIM_Linear" => Mode::Linear,
        "CIM_CurveAuto" => Mode::CurveAuto,
        "CIM_Constant" => Mode::Constant,
        "CIM_CurveUser" => Mode::CurveUser,
        "CIM_CurveBreak" => Mode::CurveBreak,
        _ => Mode::CurveAutoClamped,
    }
}

fn curve<T: Lerp>(p: Option<&Props>, get: &dyn Fn(&Props, &str) -> Option<T>) -> Curve<T> {
    let mut c = Curve { points: Vec::new() };
    let Some(p) = p else { return c };
    for v in p.array("Points").unwrap_or(&[]) {
        let Some(pp) = v.as_props() else { continue };
        c.points.push(Point {
            t: pp.f32("InVal").unwrap_or(0.0),
            v: get(pp, "OutVal").unwrap_or_default(),
            arrive: get(pp, "ArriveTangent").unwrap_or_default(),
            leave: get(pp, "LeaveTangent").unwrap_or_default(),
            mode: mode_of(pp.enm("InterpMode").unwrap_or("CIM_Linear")),
        });
    }
    c.auto_set_tangents();
    c
}

fn fcurve(p: Option<&Props>) -> Curve<f32> {
    curve(p, &|pp, k| pp.f32(k))
}
fn vcurve(p: Option<&Props>) -> Curve<Vec3> {
    curve(p, &|pp, k| pp.vec3(k).map(Vec3::from))
}

pub struct Group {
    pub name: String,
    pub actor: Option<usize>,
    pub pos: Curve<Vec3>,
    pub euler: Curve<Vec3>,
    pub floats: Vec<(String, Curve<f32>)>,
}

pub struct Cut {
    pub time: f32,
    pub group: String,
}

pub struct Matinee {
    pub length: f32,
    pub groups: Vec<Group>,
    pub cuts: Vec<Cut>,
    pub fade: Curve<f32>,
}

#[derive(Clone, Copy, Debug)]
pub struct Shot {
    pub location: Vec3,
    pub rotation: Quat,
    /// camera actor of the active group
    pub actor: Option<usize>,
    pub fade: f32,
    pub fov: Option<f32>,
    /// index of the director cut in effect (a change is a camera cut)
    pub cut: usize,
}

impl Matinee {
    /// Loads a MatineeActor's data.
    pub fn load(world: &World, actor: usize) -> Option<Matinee> {
        let data = world.objects[actor].get("MatineeData").and_then(|v| world.obj_ref(actor, v))?;
        let d = &world.objects[data];
        let length = d.f32("InterpLength").unwrap_or(5.0);
        // GroupActorInfos: group name -> actors
        let mut group_actor = Vec::new();
        if let Some(Value::Array(infos)) = world.objects[actor].get("GroupActorInfos") {
            for i in infos {
                let Some(p) = i.as_props() else { continue };
                let name = p.enm("ObjectName").unwrap_or("").to_string();
                let a = p.array("Actors").and_then(|a| a.first()).and_then(|v| world.obj_ref(actor, v));
                group_actor.push((name, a));
            }
        }
        let mut m = Matinee { length, groups: Vec::new(), cuts: Vec::new(), fade: Curve { points: Vec::new() } };
        let groups = match d.get("InterpGroups") {
            Some(Value::Array(g)) => g.clone(),
            _ => Vec::new(),
        };
        for gv in &groups {
            let Some(gi) = world.obj_ref(data, gv) else { continue };
            let g = &world.objects[gi];
            let tracks = match g.get("InterpTracks") {
                Some(Value::Array(t)) => t.clone(),
                _ => Vec::new(),
            };
            let name = g.enm("GroupName").unwrap_or(&g.name).to_string();
            let mut grp = Group {
                actor: group_actor.iter().find(|x| x.0 == g.name || x.0 == name).and_then(|x| x.1),
                name,
                pos: Curve { points: Vec::new() },
                euler: Curve { points: Vec::new() },
                floats: Vec::new(),
            };
            for tv in &tracks {
                let Some(ti) = world.obj_ref(gi, tv) else { continue };
                let t = &world.objects[ti];
                match t.class.as_str() {
                    "InterpTrackMove" => {
                        grp.pos = vcurve(t.get("PosTrack").and_then(|v| v.as_props()));
                        grp.euler = vcurve(t.get("EulerTrack").and_then(|v| v.as_props()));
                    }
                    "InterpTrackDirector" => {
                        if let Some(Value::Array(cuts)) = t.get("CutTrack") {
                            for c in cuts {
                                if let Some(p) = c.as_props() {
                                    m.cuts.push(Cut { time: p.f32("Time").unwrap_or(0.0), group: p.enm("TargetCamGroup").unwrap_or("").to_string() });
                                }
                            }
                        }
                    }
                    "InterpTrackFade" => m.fade = fcurve(t.get("FloatTrack").and_then(|v| v.as_props())),
                    "InterpTrackFloatProp" => {
                        let prop = t.enm("PropertyName").unwrap_or("").to_string();
                        grp.floats.push((prop, fcurve(t.get("FloatTrack").and_then(|v| v.as_props()))));
                    }
                    _ => {}
                }
            }
            m.groups.push(grp);
        }
        Some(m)
    }

    /// Director state at time `t`.
    pub fn shot(&self, t: f32) -> Option<Shot> {
        let ci = self.cuts.iter().rposition(|c| c.time <= t).unwrap_or(0);
        let cut = self.cuts.get(ci)?;
        let g = self.groups.iter().find(|g| g.name.eq_ignore_ascii_case(&cut.group))?;
        let pos = g.pos.eval(t, Vec3::ZERO);
        let e = g.euler.eval(t, Vec3::ZERO);
        // Euler track holds (roll, pitch, yaw) in degrees: FRotator::MakeFromEuler.
        let rotation = rotator_quat([e.y, e.z, e.x]);
        let fov = g.floats.iter().find(|f| f.0.ends_with("FieldOfView")).map(|f| f.1.eval(t, 90.0));
        Some(Shot { location: pos, rotation, actor: g.actor, fade: self.fade.eval(t, 0.0), fov, cut: ci })
    }
}
