//! Physics: the scene files' PhysX 2.8 descriptions (SimScene, SimActor, shapes,
//! constraints) rebuilt on rapier, plus the SledController's forces.
//!
//! PhysX conventions kept: box `dimensions` are half extents, capsules stand along
//! their local y with `height` between the sphere centres, densities give masses.
//! An actor's frame is its `animTransform`'s world pose; shape `localPose`s are
//! relative to it. Joints use `point0`/`axis0`/`normal0` as global anchor and axes
//! (the actors' frames are the rest pose). Steps are fixed 1/120 s (`0x67c290`),
//! gravity (0, −9.81, 0) (`0x428f40`).

use crate::destruct::Piece;
use crate::nma::Node;
use crate::scene::Scene;
use crate::sliders::Sliders;
use crate::xform::Hierarchy;
use glam::{Mat4, Quat, Vec3};
use rapier3d::math as rm;
use rapier3d::prelude::*;
use std::collections::HashMap;

pub const STEP: f32 = 1.0 / 120.0;
/// Lightest dynamic actor; PhysX copes with the shipped 1000:1 mass ratios, rapier's solver does not.
pub const MIN_MASS: f32 = 0.5;

#[derive(Default, Clone, Copy)]
pub struct Input {
    pub thrust: bool,
    pub brake: bool,
    /// The run clock (`+0x4f8`): thrust comes in over its first five seconds.
    pub run_time: f64,
}

pub fn v(x: Vec3) -> rm::Vector {
    rm::Vector::new(x.x, x.y, x.z)
}

pub fn gv(x: rm::Vector) -> Vec3 {
    Vec3::new(x.x, x.y, x.z)
}

fn q(x: Quat) -> rm::Rotation {
    rm::Rotation::from_xyzw(x.x, x.y, x.z, x.w)
}

fn gq(x: rm::Rotation) -> Quat {
    Quat::from_xyzw(x.x, x.y, x.z, x.w)
}

/// Rigid part of a matrix as a rapier pose.
pub fn pose(m: Mat4) -> rm::Pose {
    let (_, r, t) = m.to_scale_rotation_translation();
    rm::Pose::from_parts(v(t), q(r.normalize()))
}

pub fn mat(p: &rm::Pose) -> Mat4 {
    Mat4::from_rotation_translation(gq(p.rotation), gv(p.translation))
}

pub struct Actor {
    pub name: String,
    pub scene: String,
    pub body: RigidBodyHandle,
    pub xf: Option<usize>,
    /// The transform's world matrix at rest divided by the actor pose (keeps scale/pivots).
    pub offset: Mat4,
    pub rest: rm::Pose,
    /// The actor's pose relative to its body (parts merged into the rigid sled).
    pub rel: rm::Pose,
    /// Breakable scenery: which of the SledController's lists holds the actor.
    pub piece: Option<Piece>,
    pub colliders: Vec<ColliderHandle>,
    /// Sled parts merged into the rigid sled: their pose relative to it, kept for
    /// putting the parts back together after an explosion.
    pub merged_rel: Option<rm::Pose>,
}

/// A skid's point-on-line constraint along the track (`0x49b8c0`; the SledController's
/// `+0x184` list).
pub struct Skid {
    pub actor: usize,
    /// The skid's bounding-box centre in its body's frame: the constraint point.
    pub anchor: Vec3,
    /// Its own joint, once the rigid slide has been split up.
    pub joint: Option<ImpulseJointHandle>,
    pub broken: bool,
}

/// A joint with PhysX break limits, kept to put back on reset.
pub struct Breakable {
    pub joint: Option<ImpulseJointHandle>,
    pub max_force: f32,
    pub max_torque: f32,
    def: (RigidBodyHandle, RigidBodyHandle, GenericJoint),
}

pub struct SledController {
    pub low_speed_thrust: f32,
    pub low_speed_accel: f32,
    pub low_speed: f32,
    pub high_speed_thrust: f32,
    pub high_speed_accel: f32,
    pub high_speed: f32,
    pub drag: f32,
    /// Current thrust, its ramp rate and ceiling (`0x49ae80`).
    pub thrust: f32,
    pub accel: f32,
    pub max_thrust: f32,
    pub speed: f32,
    /// Brake value, ramping to -1000 while the brake is held (`sled + 0x4ac`).
    pub brake: f32,
    pub chassis: Option<usize>,
}

pub struct World {
    pipeline: PhysicsPipeline,
    params: IntegrationParameters,
    islands: IslandManager,
    broad: BroadPhaseBvh,
    narrow: NarrowPhase,
    pub bodies: RigidBodySet,
    pub colliders: ColliderSet,
    joints: ImpulseJointSet,
    multibody: MultibodyJointSet,
    soft: SoftBodySet,
    ccd: CCDSolver,
    pub actors: Vec<Actor>,
    pub by_name: HashMap<String, usize>,
    pub sled: SledController,
    /// `+0x38`: the engine actor, which thrust and drag push.
    pub engine: Option<usize>,
    pub track_joint: Option<ImpulseJointHandle>,
    /// The slide, kept to put back on reset.
    track_def: Option<(RigidBodyHandle, RigidBodyHandle, GenericJoint)>,
    ground: Option<RigidBodyHandle>,
    pub skids: Vec<Skid>,
    pub breakable: Vec<Breakable>,
    /// The rigid sled's body, and whether it has been blown into its parts.
    sled_body: Option<RigidBodyHandle>,
    pub exploded: bool,
    pub destruct: crate::destruct::State,
    accum: f32,
    rng: u32,
}

fn material(scene: &Node, name: &str) -> (f32, f32, f32) {
    for m in scene.nodes("materials") {
        if m.name == name {
            return (
                m.f32_or("restitution", 0.0),
                m.f32_or("staticFriction", 0.5),
                m.f32_or("dynamicFriction", 0.5),
            );
        }
    }
    (0.0, 0.5, 0.5)
}

impl World {
    pub fn new(scene: &Scene, h: &Hierarchy, sliders: &Sliders) -> World {
        let mut w = World {
            pipeline: PhysicsPipeline::new(),
            params: IntegrationParameters {
                dt: STEP,
                // Per body below: islands take their bodies' largest count, as PhysX does.
                num_solver_iterations: 1,
                // PhysX has no speed limit; the sled passes 800 mph.
                normalized_max_linear_velocity: f32::MAX,
                ..Default::default()
            },
            islands: IslandManager::new(),
            broad: BroadPhaseBvh::new(),
            narrow: NarrowPhase::new(),
            bodies: RigidBodySet::new(),
            colliders: ColliderSet::new(),
            joints: ImpulseJointSet::new(),
            multibody: MultibodyJointSet::new(),
            soft: SoftBodySet::new(),
            ccd: CCDSolver::new(),
            actors: Vec::new(),
            by_name: HashMap::new(),
            sled: SledController {
                low_speed_thrust: sliders.f("SledControllerParams/LowSpeedThrust"),
                low_speed_accel: sliders.f("SledControllerParams/LowSpeedAccelleration"),
                low_speed: sliders.f("SledControllerParams/LowSpeed"),
                high_speed_thrust: sliders.f("SledControllerParams/HighSpeedThrust"),
                high_speed_accel: sliders.f("SledControllerParams/HighSpeedAccelleration"),
                high_speed: sliders.f("SledControllerParams/HighSpeed"),
                drag: sliders.f("SledControllerParams/DragCoeff"),
                thrust: 0.0,
                accel: 0.0,
                max_thrust: 0.0,
                speed: 0.0,
                brake: 0.0,
                chassis: None,
            },
            track_joint: None,
            track_def: None,
            engine: None,
            ground: None,
            skids: Vec::new(),
            breakable: Vec::new(),
            sled_body: None,
            exploded: false,
            destruct: Default::default(),
            accum: 0.0,
            rng: 1,
        };
        let convex: HashMap<String, Vec<rm::Vector>> = scene
            .list("simConvexMeshes")
            .iter()
            .map(|m| {
                let p = m.nums("points");
                (
                    m.name.clone(),
                    p.chunks(3)
                        .map(|c| rm::Vector::new(c[0] as f32, c[1] as f32, c[2] as f32))
                        .collect(),
                )
            })
            .collect();
        // On the track the sled moves as one rigid assembly; its parts' joints are
        // used once it breaks apart.
        let rigid_sled = std::env::var("SLED_ARTICULATED").is_err();
        let mut skid_anchor: HashMap<String, (usize, Vec3)> = HashMap::new();
        let mut sled_body: Option<RigidBodyHandle> = None;
        for ss in scene.list("simScenes") {
            // Only the sled, track and scenery for now; debris scenes stay asleep.
            let dynamic_scene = ss.name == "sled_SimScene";
            for a in ss.nodes("actors") {
                let is_static = a.num("isStatic").unwrap_or(0.0) != 0.0;
                // Dynamic scenery is breakable when it is in one of the controller's
                // lists (`0x4a6270`); the other dynamic actors are not simulated here.
                let piece = if is_static || dynamic_scene {
                    None
                } else {
                    Piece::classify(&ss.name, &a.name)
                };
                if !is_static && !dynamic_scene && piece.is_none() {
                    continue;
                }
                if is_static && std::env::var("SLED_NOSTATIC").is_ok() {
                    continue;
                }
                let xf = a.str("animTransform").and_then(|t| h.get(t));
                if xf.is_none() {
                    continue; // created at run time (rubble)
                }
                let world = xf.map(|i| h.xf[i].world).unwrap_or(Mat4::IDENTITY);
                let p = pose(world);
                let merged = dynamic_scene && rigid_sled;
                let body = if is_static {
                    RigidBodyBuilder::fixed()
                } else if piece.is_some() {
                    // Disabled pieces are kinematic (`0x691fb0`) and stay at rest.
                    RigidBodyBuilder::kinematic_position_based()
                } else {
                    RigidBodyBuilder::dynamic()
                }
                .pose(if merged { rm::Pose::identity() } else { p })
                .linear_damping(match piece {
                    // Rubble scene pieces get 0.2 (`0x436900` from `0x4a6270`).
                    Some(_) if ss.name == "rubble_SimScene" => 0.2,
                    _ => a.f32_or("LinearDamping", 0.0),
                })
                .angular_damping(a.f32_or("angularDamping", 0.05))
                .additional_solver_iterations({
                    let n = a.f32_or("solverIterationCount", 4.0).max(1.0) as usize;
                    if piece.is_some() {
                        // Breakable scenery keeps its own count (1 for the arch, shack
                        // and rubble), which is what lets the arch sag and fall.
                        n - 1
                    } else {
                        // The sled and the rest as before: 8 plus anything over 4.
                        7 + n.max(4) - 4
                    }
                })
                .build();
                let bh = if merged {
                    *sled_body.get_or_insert_with(|| w.bodies.insert(body))
                } else {
                    w.bodies.insert(body)
                };
                let rel = if merged { p } else { rm::Pose::identity() };
                let mut bounds: Option<(Vec3, Vec3)> = None;
                let mut handles = Vec::new();
                for s in a.nodes("shapes") {
                    let local = s.str("localPose").and_then(|t| {
                        scene
                            .find("transforms", t)
                            .or_else(|| find_nested(scene, t))
                    });
                    let lp = local
                        .and_then(|n| n.vec::<16>("matrix"))
                        .map(|m| Mat4::from_cols_array(&m).transpose())
                        .unwrap_or(Mat4::IDENTITY);
                    let shape = match s.kind.as_str() {
                        "SimBoxShape" => {
                            let d = s.vec::<3>("dimensions").unwrap_or([0.5; 3]);
                            ColliderBuilder::cuboid(
                                d[0].max(0.001),
                                d[1].max(0.001),
                                d[2].max(0.001),
                            )
                        }
                        "SimSphereShape" => ColliderBuilder::ball(s.f32_or("radius", 0.5)),
                        "SimCapsuleShape" => ColliderBuilder::capsule_y(
                            s.f32_or("height", 1.0) * 0.5,
                            s.f32_or("radius", 0.5),
                        ),
                        "SimConvexMeshShape" => {
                            let pts = s.str("mesh").and_then(|m| convex.get(m));
                            match pts.and_then(|p| ColliderBuilder::convex_hull(p)) {
                                Some(c) => c,
                                None => continue,
                            }
                        }
                        _ => continue,
                    };
                    let (rest, sf, df) = material(ss, s.str("material").unwrap_or(""));
                    let groups = if piece.is_some() {
                        // Pieces miss the sled: the port's sled rides a joint that
                        // contacts with debris would upset [I].
                        InteractionGroups::new(
                            Group::GROUP_5,
                            Group::ALL ^ Group::GROUP_2,
                            InteractionTestMode::And,
                        )
                    } else if dynamic_scene {
                        InteractionGroups::new(
                            Group::GROUP_2,
                            Group::ALL ^ Group::GROUP_2,
                            InteractionTestMode::And,
                        )
                    } else {
                        InteractionGroups::new(Group::GROUP_1, Group::ALL, InteractionTestMode::And)
                    };
                    let c = shape
                        .collision_groups(groups)
                        .position(rel * pose(lp))
                        .density(s.f32_or("density", 1.0))
                        .restitution(rest)
                        .friction((sf + df) * 0.5)
                        .build();
                    // In the body's frame (bodies are built at their rest pose).
                    let bb = c.compute_aabb();
                    let (lo, hi) = (gv(bb.mins), gv(bb.maxs));
                    bounds = Some(match bounds {
                        Some((a, b)) => (a.min(lo), b.max(hi)),
                        None => (lo, hi),
                    });
                    handles.push(w.colliders.insert_with_parent(c, bh, &mut w.bodies));
                }
                if piece == Some(Piece::Arch) {
                    // The arch's sleep velocities are set to 10 (`0x4a7200`, `0x4a7270`).
                    let act = w.bodies[bh].activation_mut();
                    act.normalized_linear_threshold = 10.0;
                    act.angular_threshold = 10.0;
                }
                if !is_static && !merged && piece.is_none() {
                    let m = w.bodies[bh].mass();
                    if m < MIN_MASS {
                        w.bodies[bh].set_additional_mass(MIN_MASS - m, true);
                    }
                }
                let i = w.actors.len();
                if a.name.contains("_Skid_SimActor") && dynamic_scene {
                    let anchor = bounds.map(|(a, b)| (a + b) * 0.5).unwrap_or(Vec3::ZERO);
                    // Unmerged bodies: the anchor relative to the body's pose.
                    let anchor = if merged {
                        anchor
                    } else {
                        let pi = p.inverse();
                        mat(&pi).transform_point3(anchor)
                    };
                    skid_anchor.insert(a.name.clone(), (i, anchor));
                }
                let offset = pose(world).inverse();
                w.actors.push(Actor {
                    name: a.name.clone(),
                    scene: ss.name.clone(),
                    body: bh,
                    xf,
                    offset: mat(&offset) * world,
                    rest: if merged { rm::Pose::identity() } else { p },
                    rel,
                    piece,
                    colliders: handles,
                    merged_rel: merged.then_some(rel),
                });
                w.by_name.insert(a.name.clone(), i);
            }
            if dynamic_scene && !rigid_sled && std::env::var("SLED_NOJOINTS").is_err() {
                for c in ss.nodes("constraints") {
                    let _ = w.add_joint(c);
                }
            }
        }
        w.sled.chassis = w.by_name.get("s_p:sled:Chasis_SimActor").copied();
        w.engine = w.by_name.get("s_p:sled:Mid_Engine_SimActor").copied();
        // The skids ride point-on-line joints along the track (+z) through their
        // bounding-box centres (`0x49b8c0`: NVPointOnLineConstraint, axis (0,0,1),
        // normal (0,1,0), actor1 = world); the rails themselves ignore the skids (`0x4ab9e0`).
        let ground = w.bodies.insert(RigidBodyBuilder::fixed().build());
        let skid = InteractionGroups::new(
            Group::GROUP_2 | Group::GROUP_3,
            Group::ALL ^ Group::GROUP_2 ^ Group::GROUP_4,
            InteractionTestMode::And,
        );
        let rail = InteractionGroups::new(
            Group::GROUP_4,
            Group::ALL ^ Group::GROUP_3,
            InteractionTestMode::And,
        );
        for a in &w.actors {
            let g = if a.name.contains("_Skid_SimActor") {
                skid
            } else if a.name.starts_with("b_p:LeftRail") || a.name.starts_with("b_p:RightRail") {
                rail
            } else {
                continue;
            };
            for &c in w.bodies[a.body].colliders() {
                w.colliders[c].set_collision_groups(g);
            }
        }
        if let Some(b) = sled_body {
            // Four point-on-line joints on one rigid body: a slide along +z.
            let c = gv(w.bodies[b].center_of_mass());
            let frame = Mat4::from_translation(c);
            let j = GenericJointBuilder::new(
                JointAxesMask::LIN_X
                    | JointAxesMask::LIN_Y
                    | JointAxesMask::ANG_X
                    | JointAxesMask::ANG_Y
                    | JointAxesMask::ANG_Z,
            )
            .local_frame1(pose(frame))
            .local_frame2(pose(frame))
            .contacts_enabled(false)
            .build();
            w.track_joint = Some(w.joints.insert(ground, b, j, true));
            w.track_def = Some((ground, b, j));
        }
        w.ground = Some(ground);
        w.sled_body = sled_body;
        // The breakable scenery's joints: the bridge's elements hold to each other and
        // to the world until a joint's force or torque passes its limit.
        for ss in scene.list("simScenes") {
            if ss.name == "sled_SimScene" {
                continue;
            }
            for c in ss.nodes("constraints") {
                let pieces = ["actor0", "actor1"].iter().all(|k| {
                    c.str(k)
                        .map(|a| {
                            w.by_name
                                .get(a)
                                .is_some_and(|&i| w.actors[i].piece.is_some())
                        })
                        .unwrap_or(true)
                });
                if !pieces {
                    continue;
                }
                if let Some(h) = w.add_joint(c) {
                    let j = w.joints.get(h).unwrap();
                    let def = (j.body1(), j.body2(), j.data);
                    w.breakable.push(Breakable {
                        joint: Some(h),
                        max_force: c.f32_or("maxForce", f32::MAX),
                        max_torque: c.f32_or("maxTorque", f32::MAX),
                        def,
                    });
                }
            }
        }
        for s in ["FL", "FR", "RL", "RR"] {
            if let Some(&(actor, anchor)) = skid_anchor.get(&format!("s_p:sled:{s}_Skid_SimActor"))
            {
                w.skids.push(Skid {
                    actor,
                    anchor,
                    joint: None,
                    broken: false,
                });
            }
        }
        for s in ["FL", "FR", "RL", "RR"] {
            if sled_body.is_some() {
                break;
            }
            let Some(&i) = w.by_name.get(&format!("s_p:sled:{s}_Skid_SimActor")) else {
                continue;
            };
            let b = w.actors[i].body;
            let c = gv(w.bodies[b].center_of_mass());
            let frame = Mat4::from_cols(
                Vec3::Z.extend(0.0),
                Vec3::Y.extend(0.0),
                Vec3::NEG_X.extend(0.0),
                c.extend(1.0),
            );
            let p = *w.bodies[b].position();
            let j = GenericJointBuilder::new(JointAxesMask::LIN_Y | JointAxesMask::LIN_Z)
                .local_frame1(pose(frame))
                .local_frame2(pose(mat(&p.inverse()) * frame))
                .contacts_enabled(false)
                .build();
            let h = w.joints.insert(ground, b, j, true);
            if let Some(k) = w.skids.iter().position(|k| k.actor == i) {
                w.skids[k].joint = Some(h);
            }
        }
        w.add_terrain(scene);
        w
    }

    fn add_joint(&mut self, c: &Node) -> Option<ImpulseJointHandle> {
        let a0 = c.str("actor0")?;
        let a1 = c.str("actor1");
        if let Ok(skip) = std::env::var("SLED_SKIPJ") {
            if skip
                .split(',')
                .any(|k| c.kind.contains(k) || c.name.contains(k))
            {
                return None;
            }
        }
        let b0 = self.actors[*self.by_name.get(a0)?].body;
        // No second actor: the world.
        let b1 = match a1 {
            Some(a1) => self.actors[*self.by_name.get(a1)?].body,
            None => self.ground?,
        };
        let p0 = *self.bodies[b0].position();
        let p1 = *self.bodies[b1].position();
        let anchor = Vec3::from(c.vec::<3>("point0").unwrap_or([0.0; 3]));
        let axis = Vec3::from(c.vec::<3>("axis0").unwrap_or([0.0, 0.0, 1.0])).normalize_or(Vec3::Z);
        let normal =
            Vec3::from(c.vec::<3>("normal0").unwrap_or([0.0, 1.0, 0.0])).normalize_or(Vec3::Y);
        // Joint frame: x along the axis, y along the normal.
        let y = (normal - axis * normal.dot(axis)).normalize_or(axis.any_orthonormal_vector());
        let frame = Mat4::from_cols(
            axis.extend(0.0),
            y.extend(0.0),
            axis.cross(y).extend(0.0),
            anchor.extend(1.0),
        );
        let f0 = mat(&p0.inverse()) * frame;
        let f1 = mat(&p1.inverse()) * frame;
        let locked = match c.kind.as_str() {
            "FixedConstraint" => JointAxesMask::LOCKED_FIXED_AXES,
            "RevoluteConstraint" => JointAxesMask::LOCKED_REVOLUTE_AXES,
            "PrismaticConstraint" => JointAxesMask::LOCKED_PRISMATIC_AXES,
            "SphericalConstraint" => JointAxesMask::LOCKED_SPHERICAL_AXES,
            "CylindricalConstraint" => {
                JointAxesMask::LIN_Y
                    | JointAxesMask::LIN_Z
                    | JointAxesMask::ANG_Y
                    | JointAxesMask::ANG_Z
            }
            "PointOnLineConstraint" => JointAxesMask::LIN_Y | JointAxesMask::LIN_Z,
            "DistanceConstraint" => JointAxesMask::empty(),
            _ => return None,
        };
        let mut j = GenericJointBuilder::new(locked)
            .local_frame1(pose(f0))
            .local_frame2(pose(f1))
            .contacts_enabled(c.f32_or("enableActorCollision", 0.0) != 0.0)
            .build();
        if c.kind == "RevoluteConstraint" && c.f32_or("limitEnabled", 0.0) != 0.0 {
            let lo = c.nums("lowLimit").first().copied().unwrap_or(0.0) as f32;
            let hi = c.nums("highLimit").first().copied().unwrap_or(0.0) as f32;
            j.set_limits(JointAxis::AngX, [lo.min(hi), lo.max(hi)]);
        }
        if c.kind == "RevoluteConstraint" && c.f32_or("springEnabled", 0.0) != 0.0 {
            let s = c.nums("spring");
            let g = |i: usize| s.get(i).copied().unwrap_or(0.0) as f32;
            j.set_motor_position(JointAxis::AngX, g(2), g(0), g(1));
        }
        if c.kind == "DistanceConstraint" {
            // Anchors: a zero point is the actor's centre of mass, others are global.
            let pt = |f: &str, b: RigidBodyHandle| -> rm::Vector {
                let p = Vec3::from(c.vec::<3>(f).unwrap_or([0.0; 3]));
                let body = &self.bodies[b];
                if p == Vec3::ZERO {
                    body.position()
                        .inverse_transform_point(body.center_of_mass())
                } else {
                    body.position().inverse_transform_point(v(p))
                }
            };
            let (a0, a1) = (pt("point0", b0), pt("point1", b1));
            let w0 = self.bodies[b0].position().transform_point(a0);
            let w1 = self.bodies[b1].position().transform_point(a1);
            let lo = c.f32_or("minDistance", 0.0);
            let hi = c.f32_or("maxDistance", 1e6).max(lo);
            let rest = (w0 - w1).length().clamp(lo, hi);
            let s = c.nums("spring");
            let (k, d) = (
                s.first().copied().unwrap_or(0.0) as f32,
                s.get(1).copied().unwrap_or(0.0) as f32,
            );
            let mut j = SpringJointBuilder::new(rest, k, d * k.sqrt())
                .spring_model(MotorModel::ForceBased)
                .build();
            j.data.set_local_anchor1(a0);
            j.data.set_local_anchor2(a1);
            return Some(self.joints.insert(b0, b1, j, true));
        }
        Some(self.joints.insert(b0, b1, j, true))
    }

    /// PhysX breakable joints (`maxForce`, `maxTorque`): a joint whose force or torque
    /// over a step passes its limit goes.
    fn break_joints(&mut self) {
        for b in &mut self.breakable {
            let Some(h) = b.joint else { continue };
            let Some(j) = self.joints.get(h) else {
                continue;
            };
            let i = j.impulses;
            let f = Vec3::new(i[0], i[1], i[2]).length() / STEP;
            let t = Vec3::new(i[3], i[4], i[5]).length() / STEP;
            if f > b.max_force || t > b.max_torque {
                self.joints.remove(h, true);
                b.joint = None;
            }
        }
    }

    /// Heightfield ground from the displacement map (`0x422d50`): the strip spans
    /// x ∈ [−3069, 3531], z ∈ [−8206, 18194] with heights 1485·d^(1/2.2) − 1298.1.
    fn add_terrain(&mut self, scene: &Scene) {
        let _ = scene;
    }

    /// Ground heights sampled from the displacement map as the terrain shader does.
    pub fn terrain_from(&mut self, img: &crate::image::Image, scale: f32, offset: f32) {
        if img.fmt != crate::image::Fmt::R32f {
            return;
        }
        let (w, hh) = (img.width as usize, img.height as usize);
        let data: &[f32] = bytemuck::cast_slice(&img.data[0]);
        let (nx, nz) = (641usize, 2561usize);
        let (x0, x1) = (-3069.0f32, 3531.0f32);
        let (z0, z1) = (-8206.8f32, 18193.2f32);
        let (sx, sz) = ((x1 - x0) / (nx - 1) as f32, (z1 - z0) / (nz - 1) as f32);
        let mut heights = vec![0.0f32; nx * nz];
        for r in 0..nz {
            for c in 0..nx {
                let x = x0 + c as f32 * sx;
                let z = z0 + r as f32 * sz;
                let u = 1.0 - (x / 6600.0 + 93.0 / 200.0);
                let vv = z / 26400.0 + 0.310864;
                let px = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
                let py = (vv * hh as f32 - 0.5).clamp(0.0, (hh - 1) as f32);
                let (ix, iy) = (px as usize, py as usize);
                let (fx, fy) = (px - ix as f32, py - iy as f32);
                let at = |x: usize, y: usize| data[y.min(hh - 1) * w + x.min(w - 1)];
                let d = at(ix, iy) * (1.0 - fx) * (1.0 - fy)
                    + at(ix + 1, iy) * fx * (1.0 - fy)
                    + at(ix, iy + 1) * (1.0 - fx) * fy
                    + at(ix + 1, iy + 1) * fx * fy;
                heights[r * nx + c] = offset + scale * d.max(0.0).powf(1.0 / 2.2);
            }
        }
        self.set_terrain(&heights, nx, nz, x0, z0, sx, sz);
    }

    pub fn set_terrain(
        &mut self,
        heights: &[f32],
        nx: usize,
        nz: usize,
        x0: f32,
        z0: f32,
        sx: f32,
        sz: f32,
    ) {
        let mut hm = rapier3d::parry::utils::Array2::new(nz, nx, vec![0.0; nx * nz]);
        for r in 0..nz {
            for c in 0..nx {
                hm[(r, c)] = heights[r * nx + c];
            }
        }
        let scale = rm::Vector::new(sx * (nx - 1) as f32, 1.0, sz * (nz - 1) as f32);
        let center = Vec3::new(x0 + scale.x * 0.5, 0.0, z0 + scale.z * 0.5);
        let c = ColliderBuilder::heightfield(hm, scale)
            .translation(v(center))
            .friction(0.6)
            .build();
        self.colliders.insert(c);
    }

    pub fn sled_velocity(&self) -> Vec3 {
        self.sled
            .chassis
            .map(|c| gv(self.bodies[self.actors[c].body].linvel()))
            .unwrap_or(Vec3::ZERO)
    }

    pub fn reset(&mut self) {
        self.unexplode();
        for a in &self.actors {
            if let Some(b) = self.bodies.get_mut(a.body) {
                b.set_position(a.rest, true);
                b.set_linvel(rm::Vector::ZERO, true);
                b.set_angvel(rm::Vector::ZERO, true);
            }
        }
        self.sled.thrust = 0.0;
        self.sled.brake = 0.0;
        // `0x4a37d0`: every piece disabled again, the event flags cleared.
        for i in 0..self.actors.len() {
            if self.actors[i].piece.is_some() {
                self.set_enabled(i, false);
                let b = &mut self.bodies[self.actors[i].body];
                b.set_position(self.actors[i].rest, true);
                b.set_next_kinematic_position(self.actors[i].rest);
            }
        }
        self.destruct = Default::default();
        for b in &mut self.breakable {
            if b.joint.is_none() {
                let (b0, b1, j) = b.def;
                b.joint = Some(self.joints.insert(b0, b1, j, true));
            }
        }
        // The skids back on the track.
        if self.track_def.is_some() {
            for k in &mut self.skids {
                if let Some(j) = k.joint.take() {
                    self.joints.remove(j, true);
                }
                k.broken = false;
            }
            if self.track_joint.is_none() {
                let (g, b, j) = self.track_def.unwrap();
                self.track_joint = Some(self.joints.insert(g, b, j, true));
            }
            self.pieces_hit_sled(false);
        }
    }

    /// A skid's constraint point in the world.
    pub fn skid_position(&self, k: usize) -> Vec3 {
        let s = &self.skids[k];
        let b = &self.bodies[self.actors[s.actor].body];
        mat(b.position()).transform_point3(s.anchor)
    }

    /// Break a skid's constraint (`+0xa4`). The rigid sled's slide stands for all four;
    /// the first break replaces it with a point-on-line joint per remaining skid.
    pub fn break_skid(&mut self, k: usize) {
        if self.skids[k].broken {
            return;
        }
        self.skids[k].broken = true;
        if let Some(j) = self.track_joint.take() {
            self.joints.remove(j, true);
            let g = self.ground.unwrap();
            for s in 0..self.skids.len() {
                if self.skids[s].broken {
                    continue;
                }
                let b = self.actors[self.skids[s].actor].body;
                let p = *self.bodies[b].position();
                let at = mat(&p).transform_point3(self.skids[s].anchor);
                let frame = Mat4::from_cols(
                    Vec3::Z.extend(0.0),
                    Vec3::Y.extend(0.0),
                    Vec3::NEG_X.extend(0.0),
                    at.extend(1.0),
                );
                let j = GenericJointBuilder::new(JointAxesMask::LIN_Y | JointAxesMask::LIN_Z)
                    .local_frame1(pose(frame))
                    .local_frame2(pose(mat(&p.inverse()) * frame))
                    .contacts_enabled(false)
                    .build();
                self.skids[s].joint = Some(self.joints.insert(g, b, j, true));
            }
            // Off the track the sled meets the falling pieces.
            self.pieces_hit_sled(true);
        } else if let Some(j) = self.skids[k].joint.take() {
            self.joints.remove(j, true);
        }
    }

    /// `0x497300` with `+0x524` set: every sled constraint breaks but the skids' and the
    /// pilot's (`constraint_tp`). The rigid sled splits into its parts, each moving as
    /// the sled did at its place; skids still on the track keep their constraints.
    pub fn explode(&mut self) {
        let Some(sb) = self.sled_body else { return };
        if self.exploded {
            return;
        }
        self.exploded = true;
        let (pose0, lin, ang, com) = {
            let b = &self.bodies[sb];
            (
                *b.position(),
                gv(b.linvel()),
                gv(b.angvel()),
                gv(b.center_of_mass()),
            )
        };
        if let Some(j) = self.track_joint.take() {
            self.joints.remove(j, true);
        }
        for k in &mut self.skids {
            if let Some(j) = k.joint.take() {
                self.joints.remove(j, true);
            }
        }
        let chassis = self.sled.chassis;
        for i in 0..self.actors.len() {
            let Some(rel) = self.actors[i].merged_rel else {
                continue;
            };
            if Some(i) == chassis {
                // The chassis keeps the sled's body, holding only its own shapes.
                continue;
            }
            let at = pose0 * rel;
            let body = RigidBodyBuilder::dynamic()
                .pose(at)
                .angular_damping(0.05)
                .additional_solver_iterations(7)
                .build();
            let nb = self.bodies.insert(body);
            for &c in &self.actors[i].colliders {
                let local = rel.inverse() * *self.colliders[c].position_wrt_parent().unwrap();
                self.colliders.set_parent(c, Some(nb), &mut self.bodies);
                self.colliders[c].set_position_wrt_parent(local);
            }
            let b = &mut self.bodies[nb];
            let m = b.mass();
            if m < MIN_MASS {
                b.set_additional_mass(MIN_MASS - m, true);
            }
            let c = gv(b.center_of_mass());
            b.set_linvel(v(lin + ang.cross(c - com)), true);
            b.set_angvel(v(ang), true);
            self.actors[i].body = nb;
            self.actors[i].rel = rm::Pose::identity();
        }
        // Skids still on the track ride it on their own.
        let g = self.ground.unwrap();
        for k in 0..self.skids.len() {
            if self.skids[k].broken {
                continue;
            }
            let a = &self.actors[self.skids[k].actor];
            let local = a
                .merged_rel
                .map(|r| r.inverse())
                .unwrap_or(rm::Pose::identity());
            let anchor = mat(&local).transform_point3(self.skids[k].anchor);
            let b = a.body;
            let p = *self.bodies[b].position();
            let at = mat(&p).transform_point3(anchor);
            let frame = Mat4::from_cols(
                Vec3::Z.extend(0.0),
                Vec3::Y.extend(0.0),
                Vec3::NEG_X.extend(0.0),
                at.extend(1.0),
            );
            let j = GenericJointBuilder::new(JointAxesMask::LIN_Y | JointAxesMask::LIN_Z)
                .local_frame1(pose(frame))
                .local_frame2(pose(mat(&p.inverse()) * frame))
                .contacts_enabled(false)
                .build();
            self.skids[k].joint = Some(self.joints.insert(g, b, j, true));
        }
        self.pieces_hit_sled(true);
    }

    /// Put the exploded sled's parts back on its body (reset).
    fn unexplode(&mut self) {
        let Some(sb) = self.sled_body else { return };
        if !self.exploded {
            return;
        }
        self.exploded = false;
        for k in &mut self.skids {
            if let Some(j) = k.joint.take() {
                self.joints.remove(j, true);
            }
        }
        for i in 0..self.actors.len() {
            let Some(rel) = self.actors[i].merged_rel else {
                continue;
            };
            let old = self.actors[i].body;
            if old == sb {
                continue;
            }
            for c in self.actors[i].colliders.clone() {
                let local = rel * *self.colliders[c].position_wrt_parent().unwrap();
                self.colliders.set_parent(c, Some(sb), &mut self.bodies);
                self.colliders[c].set_position_wrt_parent(local);
            }
            self.bodies.remove(
                old,
                &mut self.islands,
                &mut self.colliders,
                &mut self.joints,
                &mut self.multibody,
                &mut self.soft,
                false,
            );
            self.actors[i].body = sb;
            self.actors[i].rel = rel;
        }
        // The slide comes back with the rest of the reset.
    }

    pub fn derailed(&self) -> bool {
        self.skids.iter().any(|k| k.broken)
    }

    /// Breakable pieces miss the sled while it rides the track (see `new`).
    fn pieces_hit_sled(&mut self, on: bool) {
        let filter = if on {
            Group::ALL
        } else {
            Group::ALL ^ Group::GROUP_2
        };
        for a in &self.actors {
            if a.piece.is_none() {
                continue;
            }
            for &c in self.bodies[a.body].colliders() {
                self.colliders[c].set_collision_groups(InteractionGroups::new(
                    Group::GROUP_5,
                    filter,
                    InteractionTestMode::And,
                ));
            }
        }
    }

    /// The C runtime's `rand()` (0 to 32767), sharing the controller's generator.
    pub fn crt_rand(&mut self) -> u32 {
        self.rng = self.rng.wrapping_mul(214013).wrapping_add(2531011);
        (self.rng >> 16) & 0x7fff
    }

    /// `0x422c60` setEnabled: off is kinematic where it stands (`0x691fb0`).
    pub fn set_enabled(&mut self, i: usize, on: bool) {
        let b = &mut self.bodies[self.actors[i].body];
        if on {
            b.set_body_type(RigidBodyType::Dynamic, true);
        } else {
            let p = *b.position();
            b.set_body_type(RigidBodyType::KinematicPositionBased, true);
            b.set_linvel(rm::Vector::ZERO, false);
            b.set_angvel(rm::Vector::ZERO, false);
            b.set_next_kinematic_position(p);
        }
    }

    pub fn enabled(&self, i: usize) -> bool {
        self.bodies[self.actors[i].body].is_dynamic()
    }

    /// NX_SMOOTH_IMPULSE (mode 3): a velocity change of impulse / mass.
    pub fn impulse(&mut self, i: usize, j: Vec3) {
        let b = &mut self.bodies[self.actors[i].body];
        let m = b.mass();
        if m > 0.0 {
            let v0 = gv(b.linvel());
            b.set_linvel(v(v0 + j / m), true);
        }
    }

    /// NX_FORCE (mode 0) for this frame's steps.
    pub fn force(&mut self, i: usize, f: Vec3) {
        self.bodies[self.actors[i].body].add_force(v(f), true);
    }

    pub fn position(&self, i: usize) -> Vec3 {
        gv(self.bodies[self.actors[i].body].translation())
    }

    pub fn linvel(&self, i: usize) -> Vec3 {
        gv(self.bodies[self.actors[i].body].linvel())
    }

    pub fn set_linvel(&mut self, i: usize, l: Vec3) {
        self.bodies[self.actors[i].body].set_linvel(v(l), true);
    }

    /// The SledController's random number in [lo, hi] (`0x46b4a0`).
    pub fn rand_range(&mut self, lo: f32, hi: f32) -> f32 {
        self.rand(lo, hi)
    }

    fn rand(&mut self, lo: f32, hi: f32) -> f32 {
        self.rng = self.rng.wrapping_mul(214013).wrapping_add(2531011);
        lo + (hi - lo) * (((self.rng >> 16) & 0x7fff) as f32 / 32767.0)
    }

    /// The SledController's per-frame forces (`0x497300`, thrust ramp `0x49ae80`).
    fn sled_forces(&mut self, dt: f32, input: &Input) {
        let Some(ci) = self.sled.chassis else { return };
        let body = self.actors[ci].body;
        let vel = gv(self.bodies[body].linvel());
        let s = &mut self.sled;
        s.speed = vel.length();
        // Thrust ramp.
        if s.speed < s.low_speed {
            let t = s.speed / s.low_speed;
            s.accel = (1.0 - t) * s.low_speed_accel * 0.2 + s.low_speed_accel * t;
        }
        s.max_thrust = s.low_speed_thrust;
        if s.speed > s.low_speed && s.speed < s.high_speed {
            let t = (s.speed - s.low_speed) / (s.high_speed - s.low_speed);
            s.accel = s.high_speed_accel * t + (1.0 - t) * s.low_speed_accel;
            s.max_thrust = s.high_speed_thrust * t + (1.0 - t) * s.low_speed_thrust;
        } else if s.speed > s.high_speed {
            s.accel = s.high_speed_accel;
            s.max_thrust = s.high_speed_thrust;
        }
        if input.thrust {
            s.thrust = (s.thrust + dt * s.accel).min(s.max_thrust);
        } else {
            s.thrust = (s.thrust - dt * s.accel).max(0.0);
        }
        if input.brake && !input.thrust {
            s.thrust = 0.0;
        }
        // Drag ∝ v², opposing the velocity.
        let mut drag = 0.0;
        if s.speed > s.high_speed {
            drag = s.drag * s.speed * s.speed;
        } else if s.speed > s.low_speed {
            let t = (s.speed - s.low_speed) / (s.high_speed - s.low_speed);
            drag = s.drag * s.speed * s.speed * t;
        }
        let thrust = s.thrust;
        // Drag and thrust act on the engine (`+0x38`) as local forces (`0x692290`, smooth
        // impulses of force · dt); drag's vector is the world one. Thrust is scaled by
        // min(1, run time / 5)^2.5.
        let engine = self.engine.unwrap_or(ci);
        let eb = self.actors[engine].body;
        let rot = gq(*self.bodies[eb].rotation()) * gq(self.actors[engine].rel.rotation);
        let ramp = (input.run_time as f32 / 5.0).min(1.0).max(0.0).powf(2.5);
        let b = &mut self.bodies[eb];
        if drag > 0.0 && s.speed > 0.0 {
            b.add_force(v(rot * (-vel / s.speed * drag)), true);
        }
        b.add_force(v(rot * Vec3::Z * (thrust * ramp)), true);
        let b = &mut self.bodies[body];
        // Brakes (`0x497300`): the value ramps at -300/s to -1000; each of the four
        // skids gets dt · value against its velocity, and stops below 0.5 m/s.
        if input.brake {
            s.brake = (s.brake - 300.0 * dt).clamp(-1000.0, 0.0);
            if s.speed <= 0.5 {
                b.set_linvel(rm::Vector::ZERO, true);
            } else {
                b.add_force(v(vel / s.speed * (4.0 * s.brake)), true);
            }
        } else {
            s.brake = 0.0;
        }
        let _ = self.rand(0.0, 1.0);
    }

    pub fn step(&mut self, dt: f32, input: &Input, h: &mut Hierarchy) {
        if dt > 0.0 {
            if self.destruct.explode {
                // `0x497300`: the explosion takes the controller's whole update.
                self.destruct.explode = false;
                self.explode();
            } else {
                self.sled_forces(dt, input);
                crate::destruct::update(self, dt);
            }
            self.accum += dt;
            let mut n = 0;
            while self.accum >= STEP && n < 12 {
                self.pipeline.step(
                    rm::Vector::new(0.0, -9.81, 0.0),
                    &self.params,
                    &mut self.islands,
                    &mut self.broad,
                    &mut self.narrow,
                    &mut self.bodies,
                    &mut self.colliders,
                    &mut self.joints,
                    &mut self.multibody,
                    &mut self.soft,
                    &mut self.ccd,
                    &(),
                    &(),
                );
                self.break_joints();
                self.accum -= STEP;
                n += 1;
            }
            if n == 12 {
                self.accum = 0.0;
            }
            for b in self.bodies.iter_mut() {
                b.1.reset_forces(true);
            }
        }
        // Actors drive their transforms.
        for a in &self.actors {
            let Some(xi) = a.xf else { continue };
            let b = &self.bodies[a.body];
            if b.is_fixed() {
                continue;
            }
            h.xf[xi].override_world = Some(mat(&(*b.position() * a.rel)) * a.offset);
        }
    }
}

fn find_nested<'a>(scene: &'a Scene, name: &str) -> Option<&'a Node> {
    fn rec<'a>(n: &'a Node, name: &str) -> Option<&'a Node> {
        if n.name == name {
            return Some(n);
        }
        n.nodes("children").into_iter().find_map(|c| rec(c, name))
    }
    scene.list("transforms").iter().find_map(|t| rec(t, name))
}

impl World {
    pub fn mass_report(&self) -> Vec<(String, f32)> {
        self.actors
            .iter()
            .filter(|a| !self.bodies[a.body].is_fixed())
            .map(|a| (a.name.clone(), self.bodies[a.body].mass()))
            .collect()
    }
}

impl World {
    /// Debug: sled/static contact pairs and their deepest penetration after one step.
    pub fn penetrations(&mut self, h: &mut Hierarchy) -> Vec<(String, String, f32)> {
        self.step(STEP, &Input::default(), h);
        let owner = |w: &World, c: ColliderHandle| -> String {
            let b = w.colliders[c].parent();
            w.actors
                .iter()
                .find(|a| Some(a.body) == b)
                .map(|a| a.name.clone())
                .unwrap_or("terrain".into())
        };
        let mut out = Vec::new();
        for p in self.narrow.contact_pairs() {
            let mut deepest = 0.0f32;
            for m in p.manifolds() {
                for pt in &m.points {
                    deepest = deepest.min(pt.dist);
                }
            }
            if deepest < -0.005 || std::env::var("SLED_ALLPAIRS").is_ok() {
                out.push((owner(self, p.collider1), owner(self, p.collider2), deepest));
            }
        }
        out
    }
}

impl World {
    /// Debug: the fastest dynamic actor.
    pub fn fastest(&self) -> (String, f32) {
        let mut best = (String::new(), 0.0f32);
        for a in &self.actors {
            let s = self.bodies[a.body].linvel().length();
            if s > best.1 {
                best = (a.name.clone(), s);
            }
        }
        best
    }
}

impl World {
    pub fn com_distance(&self, a: &str, b: &str) -> Option<f32> {
        let (ia, ib) = (*self.by_name.get(a)?, *self.by_name.get(b)?);
        let ca = self.bodies[self.actors[ia].body].center_of_mass();
        let cb = self.bodies[self.actors[ib].body].center_of_mass();
        Some((ca - cb).length())
    }
}

impl World {
    /// Debug: static actors whose collider AABBs overlap a box.
    pub fn statics_in(&self, lo: Vec3, hi: Vec3) -> Vec<String> {
        let mut out = Vec::new();
        for a in &self.actors {
            let b = &self.bodies[a.body];
            if !b.is_fixed() {
                continue;
            }
            for &c in b.colliders() {
                let bb = self.colliders[c].compute_aabb();
                if bb.mins.x < hi.x
                    && bb.maxs.x > lo.x
                    && bb.mins.y < hi.y
                    && bb.maxs.y > lo.y
                    && bb.mins.z < hi.z
                    && bb.maxs.z > lo.z
                {
                    out.push(format!(
                        "{} [{:.1},{:.1},{:.1}]-[{:.1},{:.1},{:.1}]",
                        a.name, bb.mins.x, bb.mins.y, bb.mins.z, bb.maxs.x, bb.maxs.y, bb.maxs.z
                    ));
                }
            }
        }
        out
    }
}
