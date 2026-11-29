//! The dragonflies' CPU side: the rig of `fly.nma` and 0x417e30, which each
//! frame turns the flock particles into instance matrices, bends the body
//! joints, flaps the wings, picks a level of detail and sums the buzzing.
//!
//! The rig's animation curves never play (nothing starts an `NVAnimation`
//! here), so every joint keeps its rest pose except the fourteen 0x417e30
//! rotates. `xform_skin` is the joint's world matrix times the inverse of its
//! rest world matrix: the meshes are in model space and `fly.nma` holds no
//! bind poses.
use std::collections::HashMap;

use glam::{Mat4, Vec3};

use crate::Error;
use crate::nma::{Node, Value};

/// Flock size: `numVertices 50` in flock.nma.
pub const COUNT: usize = 50;
/// Floats per particle as stream-out wrote them: pos 4, velocity 3, params 4.
pub const STRIDE: usize = 11;
/// Model scale of every dragonfly (0x417e30).
const SCALE: f32 = 0.0018;

struct Joint {
    parent: Option<usize>,
    joint: bool,
    scale: Vec3,
    rot_orient: Vec3,
    rot: Vec3,
    joint_orient: Vec3,
    trans: Vec3,
    rot_pivot: Vec3,
}

/// Rotation order xyz, as Maya composes it for column vectors: Rz Ry Rx.
fn euler(r: Vec3) -> Mat4 {
    Mat4::from_rotation_z(r.z) * Mat4::from_rotation_y(r.y) * Mat4::from_rotation_x(r.x)
}

impl Joint {
    /// MayaJoint (0x51e340): T JO R RO S. MayaTransform: T R S; the rig's
    /// transforms above joints are all identity, so their pivots cancel.
    fn local(&self) -> Mat4 {
        let s = Mat4::from_scale(self.scale);
        let t = Mat4::from_translation(self.trans);
        if self.joint {
            t * euler(self.joint_orient) * euler(self.rot) * euler(self.rot_orient) * s
        } else {
            t * euler(self.rot) * s
        }
    }
}

pub struct Rig {
    joints: Vec<Joint>,
    rest_inv: Vec<Mat4>,
    /// g_skinCluster1Infuences (67) and g_skinCluster2Infuences (83).
    pub clusters: [Vec<usize>; 2],
    /// The fourteen joints 0x417e30 turns.
    driven: [usize; 14],
    /// Wing hinges: rotationPivot of the four wing controls, then of the four
    /// DF_HighResGeo transforms (the mid-wing hinge).
    pivots: [Vec3; 8],
}

fn v3(n: &Node, f: &str) -> Vec3 {
    Vec3::new(n.num(f, 0) as f32, n.num(f, 1) as f32, n.num(f, 2) as f32)
}

impl Rig {
    pub fn new(fly: &Node) -> Result<Self, Error> {
        let mut joints = Vec::new();
        let mut names = HashMap::new();
        fn walk(
            n: &Node,
            parent: Option<usize>,
            out: &mut Vec<Joint>,
            names: &mut HashMap<String, usize>,
        ) {
            let joint = n.kind == "MayaJoint";
            if !joint && n.kind != "MayaTransform" {
                return;
            }
            let i = out.len();
            assert_eq!(n.ident("rotationOrder"), "xyz", "{}", n.name);
            out.push(Joint {
                parent,
                joint,
                scale: v3(n, "scale"),
                rot_orient: v3(n, "rotationOrientation"),
                rot: v3(n, "rotation"),
                joint_orient: v3(n, "jointOrientation"),
                trans: v3(n, "translation"),
                rot_pivot: v3(n, "rotationPivot"),
            });
            names.insert(n.name.clone(), i);
            for c in n.nodes("children") {
                walk(c, Some(i), out, names);
            }
        }
        let mut clusters: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
        let mut cluster_names: [Vec<String>; 2] = [Vec::new(), Vec::new()];
        for (field, v) in &fly.fields {
            let Value::Nodes(list) = v else { continue };
            for n in list {
                if field == "transforms" {
                    walk(n, None, &mut joints, &mut names);
                }
                let k = match n.name.as_str() {
                    "g_skinCluster1Infuences" => 0,
                    "g_skinCluster2Infuences" => 1,
                    _ => continue,
                };
                for p in n.nodes("constants") {
                    let slot: usize = p
                        .text("paramName")
                        .trim_start_matches("model[")
                        .trim_end_matches(']')
                        .parse()?;
                    let list = &mut cluster_names[k];
                    if list.len() <= slot {
                        list.resize(slot + 1, String::new());
                    }
                    list[slot] = p.text("transform").to_string();
                }
            }
        }
        let find = |n: &str| {
            names
                .get(n)
                .copied()
                .ok_or_else(|| format!("fly.nma: no {n}"))
        };
        for k in 0..2 {
            clusters[k] = cluster_names[k]
                .iter()
                .map(|n| find(n))
                .collect::<Result<_, _>>()?;
        }
        if clusters[0].len() != 67 || clusters[1].len() != 83 {
            return Err("fly.nma: skin clusters".into());
        }
        const DRIVEN: [&str; 14] = [
            "DF_Tail_CNTL",
            "DF_Neck_CNTL",
            "DF_Joint_4",
            "DF_Joint_8",
            "DF_Joint_39",
            "DF_Joint_41",
            "DF_Joint_5",
            "DF_Joint_9",
            "DF_Joint_62",
            "DF_Joint_64",
            "DF_Joint_38",
            "DF_Joint_40",
            "DF_Joint_63",
            "DF_Joint_65",
        ];
        let mut driven = [0; 14];
        for (d, n) in driven.iter_mut().zip(DRIVEN) {
            *d = find(n)?;
        }
        const HINGES: [&str; 8] = [
            "DF_L_RearWing_CNTL",
            "DF_L_FrontWing_CNTL",
            "DF_R_RearWing_CNTL",
            "DF_R_FrontWing_CNTL",
            "DF_HighResGeo_1",
            "DF_HighResGeo_2",
            "DF_HighResGeo_3",
            "DF_HighResGeo_4",
        ];
        let mut pivots = [Vec3::ZERO; 8];
        for (p, n) in pivots.iter_mut().zip(HINGES) {
            *p = joints[find(n)?].rot_pivot;
        }
        let mut rig = Self {
            joints,
            rest_inv: Vec::new(),
            clusters,
            driven,
            pivots,
        };
        rig.rest_inv = rig.world().iter().map(|m| m.inverse()).collect();
        Ok(rig)
    }

    fn world(&self) -> Vec<Mat4> {
        let mut w: Vec<Mat4> = Vec::with_capacity(self.joints.len());
        for j in &self.joints {
            let l = j.local();
            w.push(j.parent.map_or(l, |p| w[p] * l));
        }
        w
    }

    /// Skin matrices of both clusters after turning the driven joints.
    pub fn skin(&mut self, rot: &[Vec3; 14]) -> [Vec<Mat4>; 2] {
        for (&j, r) in self.driven.iter().zip(rot) {
            self.joints[j].rot = *r;
        }
        let w = self.world();
        let m = |&j: &usize| w[j] * self.rest_inv[j];
        [
            self.clusters[0].iter().map(m).collect(),
            self.clusters[1].iter().map(m).collect(),
        ]
    }
}

/// What a frame of 0x417e30 hands the renderer and the sound.
pub struct Frame {
    pub skin: [Vec<Mat4>; 2],
    pub model: Vec<Mat4>,
    /// wingMat 1-4 then midWingMat 1-4, one per particle.
    pub wings: [Vec<Mat4>; 8],
    /// Particle numbers drawn at SUPER_LO, LO and HI detail.
    pub lod: [Vec<u32>; 3],
    /// Buzz sums for flycluster, flybed3 and insectflap.
    pub buzz: [f32; 3],
}

/// The camera as 0x417e30 sees it.
pub struct View {
    pub eye: Vec3,
    /// The camera's +z axis in the world (it looks down -z).
    pub back: Vec3,
    /// Clip planes (a, b, c, d) with the inside positive.
    pub planes: [glam::Vec4; 6],
}

/// 0x408030: `a` moved by whole turns to lie within half a turn of `b`.
fn near_turn(a: f32, b: f32) -> f32 {
    const TURN: f64 = 6.2831854820251465;
    let a = (f64::from(a) / TURN) as f32;
    let b = (f64::from(b) / TURN) as f32;
    let d = b - a;
    // ftol truncates towards zero.
    let a = if d >= 0.0 {
        ((f64::from(d) + 0.5).trunc() + f64::from(a)) as f32
    } else {
        (f64::from(a) - (-f64::from(d) + 0.5).trunc()) as f32
    };
    (f64::from(a) * TURN) as f32
}

/// The body's joint angles for animation time `t` (0x417e30's first half),
/// with `table` the 8192 random doubles of 0x41df10.
pub fn joint_angles(t: f64, table: &[f64]) -> [Vec3; 14] {
    let c = |x: f64| ((x as f32) as f64).cos() as f32;
    let a = c(t * 2.3440001010894775 + 1.0) as f64 * 0.5 + 0.5;
    let a = a as f32;
    let b = (c(t * 1.7029999494552612 + 3.0) as f64 * 0.5 + 0.5) as f32;
    let wave = || {
        let c1 = c(t * 0.7129999995231628 + 2.0);
        let p1 = (a as f64).powf(1.2999999523162842) as f32;
        let c2 = c(t * 1.2510000467300415 + 4.0);
        let x = f64::from(c1) * 0.5400000214576721 * f64::from(p1);
        let y = f64::from(c2) * 0.5400000214576721;
        let p2 = (b as f64).powf(1.5) as f32;
        f64::from(p2) * y + x
    };
    let v = wave();
    let v = v.clamp(-0.4000000059604645, 0.4000000059604645);
    let mut out = [Vec3::ZERO; 14];
    out[0] = Vec3::new(0.0, 0.0, (-0.10000000149011612 + v) as f32);
    out[1] = Vec3::new(
        (f64::from(c(t * 0.29100000858306885)) * 0.20000000298023224) as f32,
        (f64::from(c(t * 0.3709999918937683)) * 0.4000000059604645) as f32,
        0.0,
    );
    const W: [f32; 14] = [
        1.0, 1.0, 0.9, 0.9, 0.9, 0.9, 0.45, 0.45, 0.45, 0.45, 0.2, 0.2, 0.2, 0.2,
    ];
    for (i, o) in out.iter_mut().enumerate().skip(2) {
        let k = (i - 2) * 6;
        let tb = |j: usize| table.get(k + j).copied().unwrap_or(0.0);
        let arg = |f: usize, p: usize| (1.5 * tb(f) + 1.5) * t + tb(p) * 6.28000020980835;
        let c1 = c(arg(4, 5));
        let c2 = c(arg(2, 3));
        let c3 = c(arg(0, 1));
        let w = f64::from(W[i]) * 0.3499999940395355;
        *o = Vec3::new(
            (f64::from(c3) * w) as f32,
            (f64::from(c2) * w) as f32,
            (f64::from(c1) * w) as f32,
        );
    }
    out
}

/// The flock's long-term goals for animation time `t` around look-at height `y`.
pub fn goals(t: f64, y: f32) -> [Vec3; 2] {
    let s = |x: f64| x.sin();
    [
        Vec3::new(
            (s((t + 19.0) * 0.2293) + s((t + 37.0) * 0.393)) as f32,
            (s(t * 0.1) * 0.6 + f64::from(y)) as f32,
            (s((t + 15.0) * 0.262) + s((t + 39.0) * 0.327)) as f32,
        ),
        Vec3::new(
            (s((t + 18.0) * 0.2493) + s((t + 37.0) * 0.373)) as f32,
            (s(t * 0.127) * 0.5 + f64::from(y)) as f32,
            (s((t + 16.0) * 0.276) + s((t + 40.0) * 0.337)) as f32,
        ),
    ]
}

/// The driver's state across frames.
pub struct Driver {
    pub rig: Rig,
    /// Fifteen frames of each particle's velocity (demo+0x168).
    history: [[Vec3; COUNT]; 15],
    /// The bug camera's smoothed yaw and pitch (statics at 0x68c6a0, 0x68c69c).
    cam_yaw: f32,
    cam_pitch: f32,
}

impl Driver {
    pub fn new(rig: Rig) -> Self {
        Self {
            rig,
            history: [[Vec3::ZERO; COUNT]; 15],
            cam_yaw: 0.0,
            cam_pitch: 0.0,
        }
    }

    /// One frame: `particles` as last read back, `t` the animation time;
    /// `set_cam` moves the bug camera and returns the new clip planes.
    /// (demo+0x2b28, which forces the high detail, is only set while the
    /// original saves big screenshots.)
    pub fn frame(
        &mut self,
        t: f64,
        table: &[f64],
        particles: &[f32],
        view: &View,
        bug_cam: bool,
        set_cam: &mut dyn FnMut(Vec3, f32, f32) -> [glam::Vec4; 6],
    ) -> Frame {
        let skin = self.rig.skin(&joint_angles(t, table));
        let mut f = Frame {
            skin,
            model: vec![Mat4::IDENTITY; COUNT],
            wings: std::array::from_fn(|_| vec![Mat4::IDENTITY; COUNT]),
            lod: [Vec::new(), Vec::new(), Vec::new()],
            buzz: [0.0; 3],
        };
        // Culling asks the camera object, which the bug camera moves first;
        // the level of detail uses the eye read before the loop.
        let mut planes = view.planes;
        // Ten flapping patterns; particle i flaps like i % 10.
        let mut flap = [[Mat4::IDENTITY; 8]; 10];
        for i in 0..COUNT {
            let p = &particles[i * STRIDE..(i + 1) * STRIDE];
            let pos = Vec3::new(p[0], p[1], p[2]);
            let vel = Vec3::new(p[4], p[5], p[6]);
            let mut sum = vel;
            if !vel.x.is_nan() {
                for k in (1..15).rev() {
                    sum += self.history[k][i];
                    self.history[k][i] = self.history[k - 1][i];
                }
                self.history[0][i] = vel;
            }
            let fwd = sum * (1.0 / sum.dot(sum).sqrt());
            let side = fwd.cross(Vec3::Y);
            let side = side * (1.0 / side.dot(side).sqrt());
            let up = side.cross(fwd);
            let up = up * (1.0 / up.dot(up).sqrt());
            if bug_cam && i == 0 && !fwd.x.is_nan() {
                let yaw0 = fwd.x.atan2(fwd.z) + std::f32::consts::PI;
                let at = pos.x.atan2(pos.z);
                let yaw = (f64::from(yaw0) * 0.20000000298023224
                    + f64::from(near_turn(at, yaw0)) * 0.800000011920929)
                    as f32;
                let yaw = (f64::from(near_turn(self.cam_yaw, yaw)) * 0.9750000238418579
                    + f64::from(yaw) * 0.02500000037252903) as f32;
                let pitch = (f64::from(self.cam_pitch) * 0.9750000238418579) as f32;
                planes = set_cam(pos, yaw, pitch);
                self.cam_yaw = yaw;
                self.cam_pitch = pitch;
            }
            let m = Mat4::from_cols(
                (side * SCALE).extend(0.0),
                (up * SCALE).extend(0.0),
                (fwd * SCALE).extend(0.0),
                pos.extend(1.0),
            );
            f.model[i] = m;
            for j in 0..8 {
                if i < 10 {
                    let a = if j >= 4 { 1.0 } else { 0.0 };
                    let b = if j & 1 == 1 { 0.0 } else { 1.0 };
                    let tb = table.get(i).copied().unwrap_or(0.0);
                    let x = f64::from(1.9f32) * ((15.0 * tb + 20.0) * t)
                        - f64::from(0.18f32) * b * 6.28000020980835
                        - f64::from(-0.03f32) * a * 6.28000020980835;
                    let x = x as f32;
                    let c = (f64::from((x as f64).cos() as f32) * 0.5) as f32;
                    let ang = c * if (j / 2) & 1 == 1 { 1.0 } else { -1.0 };
                    let (s, co) = ((ang as f64).sin() as f32, (ang as f64).cos() as f32);
                    // [[c, s], [s, -c]] about z, as 0x417e30 fills its type-4 matrix.
                    let r = Mat4::from_cols(
                        glam::Vec4::new(co, s, 0.0, 0.0),
                        glam::Vec4::new(s, -co, 0.0, 0.0),
                        glam::Vec4::Z,
                        glam::Vec4::W,
                    );
                    let pv = self.rig.pivots[j];
                    flap[i][j] = Mat4::from_translation(pv) * r * Mat4::from_translation(-pv);
                }
                f.wings[j][i] = m * flap[i % 10][j];
            }
            // Culled by the view frustum: no draw, no buzz.
            let ext = Vec3::splat(10.0 * SCALE);
            if outside(&planes, pos - ext, pos + ext) {
                continue;
            }
            let r1 = (f64::from(SCALE) * 1.100000023841858 / 0.019999999552965164) as f32;
            let r2 = (f64::from(SCALE) * 5.0 / 0.019999999552965164) as f32;
            let ahead = |r: f32| (view.eye + (-view.back * r) * 0.5 - pos).length();
            let mut lod = if (f64::from(r1) * 0.699999988079071) as f32 > ahead(r1) {
                2
            } else {
                1
            };
            if lod == 1 && ahead(r2) > (f64::from(r2) * 0.699999988079071) as f32 {
                lod = 0;
            }
            f.lod[lod].push(i as u32);
            let d = (view.eye - pos).length();
            let buzz = |k: f64, e: f64, num: f64, off: f64| {
                let p = ((f64::from((f64::from(d) * k) as f32)).powf(e)) as f32;
                let v = (num / (f64::from(p) + 9.999999747378752e-05) - off) as f32;
                v.clamp(0.0, 1.0)
            };
            f.buzz[0] += buzz(
                2.799999952316284,
                1.0,
                1.7999999523162842,
                0.009999999776482582,
            );
            f.buzz[1] += buzz(4.0, 2.0, 7.0, 0.10000000149011612);
            f.buzz[2] += buzz(6.5, 3.0, 12.0, 0.30000001192092896);
        }
        f
    }
}

/// 0x416ef0: true when all eight corners of the box lie outside one plane.
fn outside(planes: &[glam::Vec4; 6], lo: Vec3, hi: Vec3) -> bool {
    planes.iter().any(|p| {
        (0..8).all(|k| {
            let c = Vec3::new(
                if k & 1 == 0 { lo.x } else { hi.x },
                if k & 2 == 0 { lo.y } else { hi.y },
                if k & 4 == 0 { lo.z } else { hi.z },
            );
            p.truncate().dot(c) + p.w <= 0.0
        })
    })
}

/// Clip planes of a D3D-style projection (depth 0..1), inside positive.
pub fn planes(view_proj: Mat4) -> [glam::Vec4; 6] {
    let r = |i| view_proj.row(i);
    [
        r(3) + r(0),
        r(3) - r(0),
        r(3) + r(1),
        r(3) - r(1),
        r(2),
        r(3) - r(2),
    ]
}
