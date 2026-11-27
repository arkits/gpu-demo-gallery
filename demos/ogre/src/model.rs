//! The demo's scene as `bin/Spellcraft.exe` merges it: transforms, meshes,
//! shapes with their programs' parameters, and the animations that move
//! them. Function names are the program's (Ghidra).
use std::collections::HashMap;

use glam::{Mat4, Quat, Vec3};

use crate::Error;
use crate::data::Files;
use crate::menu::Menu;
use crate::tree::Node;

/// A filed 3ds Max quaternion, (w, x, y, z). The viewer turns by
/// (-w, x, y, z) (`FUN_004bb5fc` negates w before `FUN_004851f8`).
fn quat(v: [f32; 4]) -> Quat {
    Quat::from_xyzw(v[1], v[2], v[3], -v[0]).normalize()
}

/// Max's Z up to the viewer's Y up, the first factor of every
/// `MaxTransform` (`FUN_004bb5fc`, rows (1 0 0) (0 0 1) (0 -1 0)).
const Z_UP: Mat4 = Mat4::from_cols_array(&[
    1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
]);

/// One `MaxTransform` state: a pose of a `TransformKeyframe` or the rest.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub time: f64,
    pub rotation: Quat,
    pub scale_rotation: Quat,
    pub scale: Vec3,
    pub translation: Vec3,
    /// The parity sign: -1 mirrors.
    pub extra: f32,
}

impl Pose {
    fn read(n: &Node, time: f64) -> Result<Self, Error> {
        let v4 = |f| -> Result<[f32; 4], Error> {
            Ok(n.floats(f).try_into().map_err(|_| format!("bad {f}"))?)
        };
        let v3 = |f| -> Result<[f32; 3], Error> {
            Ok(n.floats(f).try_into().map_err(|_| format!("bad {f}"))?)
        };
        Ok(Self {
            time,
            rotation: quat(v4("rotation")?),
            scale_rotation: quat(v4("scaleRotation")?),
            scale: Vec3::from(v3("scale")?),
            translation: Vec3::from(v3("translation")?),
            extra: n.float("extra"),
        })
    }

    /// `FUN_004bb5fc`: Z_UP · T · E · R · Q · S · Q⁻¹, E a uniform scale by
    /// the parity sign, Q the scale axes.
    pub fn matrix(&self) -> Mat4 {
        let q = Mat4::from_quat(self.scale_rotation);
        Z_UP * Mat4::from_translation(self.translation)
            * Mat4::from_scale(Vec3::splat(self.extra))
            * Mat4::from_quat(self.rotation)
            * q
            * Mat4::from_scale(self.scale)
            * q.transpose()
    }

    /// `FUN_004bb45c`: the turns and the sign jump half way, scale and
    /// position move evenly.
    fn between(a: &Self, b: &Self, f: f32) -> Self {
        let late = f >= 0.5;
        Self {
            time: a.time,
            rotation: if late { b.rotation } else { a.rotation },
            scale_rotation: if late {
                b.scale_rotation
            } else {
                a.scale_rotation
            },
            scale: a.scale.lerp(b.scale, f),
            translation: a.translation.lerp(b.translation, f),
            extra: if f > 0.5 { b.extra } else { a.extra },
        }
    }
}

pub enum Transform {
    /// `MatrixTransform`: a fixed matrix, filed row by row [V].
    Matrix(Mat4),
    Max(Pose),
}

impl Transform {
    fn read(n: &Node) -> Result<Self, Error> {
        Ok(match n.kind {
            "MatrixTransform" => {
                let (_, f) = n.matrix("matrix").ok_or("matrix without data")?;
                let f: [f32; 16] = f.try_into().map_err(|_| "matrix is not 4 by 4")?;
                Self::Matrix(Mat4::from_cols_array(&f).transpose())
            }
            "MaxTransform" => Self::Max(Pose::read(n, 0.0)?),
            // The scene's `identity` transform: every field at rest [V].
            "MayaTransform" => Self::Matrix(Mat4::IDENTITY),
            other => return Err(format!("transform {other}").into()),
        })
    }

    pub fn matrix(&self) -> Mat4 {
        match self {
            Self::Matrix(m) => *m,
            Self::Max(p) => p.matrix(),
        }
    }
}

/// The streams of one geometry at one moment.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub time: f64,
    pub positions: Vec<[f32; 3]>,
    pub normals: Option<Vec<[f32; 3]>>,
    pub tangents: Option<Vec<[f32; 4]>>,
    pub occlusion: Option<Vec<f32>>,
}

impl Frame {
    /// The geometry channel's even blend (`0x50be98`).
    fn between(a: &Self, b: &Self, f: f32) -> Self {
        let mix = |x: &[f32], y: &[f32]| -> Vec<f32> {
            x.iter().zip(y).map(|(x, y)| x + (y - x) * f).collect()
        };
        fn flat<const N: usize>(v: &[[f32; N]]) -> &[f32] {
            v.as_flattened()
        }
        fn chunk<const N: usize>(v: Vec<f32>) -> Vec<[f32; N]> {
            v.chunks_exact(N).map(|c| c.try_into().unwrap()).collect()
        }
        Self {
            time: a.time,
            positions: chunk(mix(flat(&a.positions), flat(&b.positions))),
            normals: a
                .normals
                .as_ref()
                .zip(b.normals.as_ref())
                .map(|(x, y)| chunk(mix(flat(x), flat(y)))),
            tangents: a
                .tangents
                .as_ref()
                .zip(b.tangents.as_ref())
                .map(|(x, y)| chunk(mix(flat(x), flat(y)))),
            occlusion: a
                .occlusion
                .as_ref()
                .zip(b.occlusion.as_ref())
                .map(|(x, y)| mix(x, y)),
        }
    }
}

pub enum Geometry {
    /// `IndexedFaceSet`: triangles over its own vertices.
    Faces {
        rest: Frame,
        uvs: Vec<[f32; 2]>,
        indices: Vec<u32>,
    },
    /// `SubdivisionIFS`: a quad control mesh, with texture coordinates on
    /// their own faces (the second index set).
    Subdiv {
        rest: Frame,
        faces: Vec<Vec<u32>>,
        uvs: Vec<[f32; 2]>,
        uv_faces: Vec<Vec<u32>>,
        /// Catmull-Clark steps. The body is tessellated adaptively on
        /// screen; the port takes two steps for it, none for the clothes,
        /// which file level 0 and no adaptive tessellation [I].
        levels: u32,
    },
}

impl Geometry {
    pub fn rest(&self) -> &Frame {
        match self {
            Self::Faces { rest, .. } | Self::Subdiv { rest, .. } => rest,
        }
    }
}

/// A `TransformParam`: which matrix (`FUN_0044f8d8`'s property), of which
/// transform, seen by which pass's camera.
#[derive(Clone, Debug)]
pub struct MatrixParam {
    pub property: u32,
    pub transform: String,
    pub pass: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cull {
    None,
    /// Back faces, counter-clockwise or clockwise in front.
    Back {
        ccw_front: bool,
    },
    Front {
        ccw_front: bool,
    },
}

/// A shape and its one `RenderSettings`.
pub struct Shape {
    pub name: String,
    pub geometry: String,
    pub transform: String,
    pub vertex: String,
    pub fragment: String,
    pub textures: HashMap<String, String>,
    /// `ConstantParam` values by name, padded to four.
    pub constants: HashMap<String, [f32; 4]>,
    /// `LightParam` properties by parameter name.
    pub lights: HashMap<String, u32>,
    pub matrices: HashMap<String, MatrixParam>,
    pub cull: Cull,
    /// The ground's inverted alpha blend (`alpha`: srcBlend 5, destBlend 4).
    pub blend: bool,
    pub alpha_kill: bool,
    /// 1 draws after 2 [I].
    pub sort: u32,
}

/// A texture by name: its file and how it repeats (`FUN_0051a780`: 0 clamps
/// to the edge, 1 repeats, 2 clamps to the border).
#[derive(Clone, Debug)]
pub struct Texture {
    pub file: String,
    pub wrap: [u32; 2],
    pub mips: bool,
}

pub enum Channel {
    Transform { target: String, poses: Vec<Pose> },
    Geometry { target: String, frames: Vec<Frame> },
}

impl Channel {
    fn times(&self) -> (f64, f64) {
        match self {
            Self::Transform { poses, .. } => (poses[0].time, poses[poses.len() - 1].time),
            Self::Geometry { frames, .. } => (frames[0].time, frames[frames.len() - 1].time),
        }
    }
}

/// Where a channel is at a moment: before its first key, between two, or
/// past its last.
enum Place {
    Before,
    Between(usize, f32),
    After,
}

/// `0x50c138` and `0x50be98`: the first key at or after `t`.
fn place(times: impl ExactSizeIterator<Item = f64> + Clone, t: f64) -> Place {
    let n = times.len();
    let mut it = times.clone();
    let first = it.next().unwrap_or(0.0);
    if t < first {
        return Place::Before;
    }
    let mut a = first;
    for (i, b) in times.skip(1).enumerate() {
        if b >= t {
            return Place::Between(i, ((t - a) / (b - a)) as f32);
        }
        if i + 2 == n {
            break;
        }
        a = b;
    }
    Place::After
}

/// When the first pass of the animations is evaluated: the program steps
/// them to 0.4 s on its first frame (`FUN_0040863c(0.4)`), so channels that
/// start by then already show their first key.
const FIRST_STEP: f64 = 0.4;

pub struct Model {
    pub transforms: HashMap<String, Transform>,
    pub geometries: HashMap<String, Geometry>,
    /// The first scene's shapes, in its order.
    pub shapes: Vec<Shape>,
    pub textures: HashMap<String, Texture>,
    pub channels: Vec<Channel>,
    /// Shapes the shadow pass draws.
    pub casters: Vec<String>,
    /// The key light's diffuse colour.
    pub light_diffuse: [f32; 4],
    pub menu: Menu,
    /// When the last channel passes its last key.
    pub length: f64,
}

/// Vertex arrays of an `IndexedFaceSet` or `SubdivisionIFS` (`a2v.coord`,
/// `a2v.normal`, `a2v.tangent`, `a2v.texture`, `a2v.occlusion`).
fn streams(nodes: &[Node], time: f64) -> (Frame, Vec<[f32; 2]>) {
    let mut f = Frame {
        time,
        ..Default::default()
    };
    let mut uvs = Vec::new();
    for n in nodes {
        let v = n.floats("value");
        let name = n.text("paramName");
        match name.strip_prefix("a2v.").unwrap_or(name) {
            "coord" => f.positions = v.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
            "normal" => f.normals = Some(v.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()),
            "tangent" => {
                f.tangents = Some(
                    v.chunks_exact(4)
                        .map(|c| [c[0], c[1], c[2], c[3]])
                        .collect(),
                )
            }
            "texture" | "texcoord" => uvs = v.chunks_exact(2).map(|c| [c[0], c[1]]).collect(),
            "occlusion" => f.occlusion = Some(v.to_vec()),
            _ => {}
        }
    }
    (f, uvs)
}

/// Corner groups separated by restarts.
fn groups(indices: &[u32]) -> Vec<Vec<u32>> {
    indices
        .split(|i| *i == 0xffff)
        .filter(|g| !g.is_empty())
        .map(<[u32]>::to_vec)
        .collect()
}

/// Triangle lists (3) and strips (5) with restarts, as triangles.
fn triangles(kind: u32, indices: &[u32], out: &mut Vec<u32>) -> Result<(), Error> {
    match kind {
        3 => out.extend(indices.iter().filter(|&&i| i != 0xffff)),
        5 => {
            for strip in indices.split(|i| *i == 0xffff) {
                for (k, t) in strip.windows(3).enumerate() {
                    if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                        out.extend(if k % 2 == 0 {
                            [t[0], t[1], t[2]]
                        } else {
                            [t[1], t[0], t[2]]
                        });
                    }
                }
            }
        }
        other => return Err(format!("unknown primitive {other}").into()),
    }
    Ok(())
}

fn padded(v: &[f32]) -> [f32; 4] {
    let mut out = [0.0; 4];
    for (o, x) in out.iter_mut().zip(v) {
        *o = *x;
    }
    out
}

impl Model {
    /// The scene, then the eight files `args.txt` merges after it. Only their
    /// animations are merged (`FUN_00469ddc(.., 0x800, ..)`); the channels
    /// find their targets in the first scene by name.
    pub fn new(files: &Files) -> Result<Self, Error> {
        let mut model = Self {
            transforms: HashMap::new(),
            geometries: HashMap::new(),
            shapes: Vec::new(),
            textures: HashMap::new(),
            channels: Vec::new(),
            casters: Vec::new(),
            light_diffuse: [1.0; 4],
            menu: Menu::default(),
            length: 0.0,
        };
        for (i, file) in crate::demo::MODELS.iter().enumerate() {
            let root =
                crate::tree::read_binary(files.get(file)?).map_err(|e| format!("{file}: {e}"))?;
            if i == 0 {
                model.scene(&root)?;
            }
            for a in root.nodes("animations") {
                for c in a.nodes("channels") {
                    model.channel(c)?;
                }
            }
        }
        model.length = model
            .channels
            .iter()
            .map(|c| c.times().1)
            .fold(0.0, f64::max);
        Ok(model)
    }

    fn scene(&mut self, root: &Node) -> Result<(), Error> {
        for n in root.nodes("transforms") {
            let t = Transform::read(n).map_err(|e| format!("{}: {e}", n.name))?;
            self.transforms.insert(n.name.clone(), t);
        }
        for n in root.nodes("textures") {
            if n.kind == "2DTexture" {
                self.textures.insert(
                    n.name.clone(),
                    Texture {
                        file: n.text("filename").replace('\\', "/").replace("../", ""),
                        wrap: [n.int("wrapU"), n.int("wrapV")],
                        mips: n.int("mipFilter") != 0,
                    },
                );
            }
        }
        for n in root.nodes("lights") {
            if n.kind == "DirectionalLight" {
                self.light_diffuse = padded(n.floats("diffuse"));
            }
        }
        for n in root.nodes("geometries") {
            let g = Self::geometry(n).map_err(|e| format!("{}: {e}", n.name))?;
            self.geometries.insert(n.name.clone(), g);
        }
        let params: HashMap<&str, &Node> = root
            .nodes("renderParams")
            .iter()
            .map(|n| (n.name.as_str(), n))
            .collect();
        // Programs carry defaults of their own (`shadowAmbient` 0.5, 0.5).
        let programs: HashMap<&str, &Node> = root
            .nodes("shaders")
            .iter()
            .map(|n| (n.name.as_str(), n))
            .collect();
        for n in root.nodes("shapes") {
            let s = Self::shape(n, &params, &programs).map_err(|e| format!("{}: {e}", n.name))?;
            self.shapes.push(s);
        }
        for pass in root.nodes("renderPasses") {
            if pass.name == "shadowPass" {
                self.casters = pass.texts("shapes").to_vec();
            }
        }
        self.menu = Menu::read(root)?;
        Ok(())
    }

    fn geometry(n: &Node) -> Result<Geometry, Error> {
        let (rest, uvs) = streams(n.nodes("vertices"), 0.0);
        let count = rest.positions.len();
        match n.kind {
            "IndexedFaceSet" => {
                let mut indices = Vec::new();
                for index in n.nodes("indices") {
                    triangles(index.int("primType"), index.ints("indices"), &mut indices)?;
                }
                if indices.iter().any(|i| *i as usize >= count) || uvs.len() != count {
                    return Err("bad vertex index".into());
                }
                Ok(Geometry::Faces { rest, uvs, indices })
            }
            "SubdivisionIFS" => {
                let [pos, tex] = n.nodes("indices") else {
                    return Err("expected position and texture faces".into());
                };
                let (faces, uv_faces) = (groups(pos.ints("indices")), groups(tex.ints("indices")));
                let bad = |f: &[Vec<u32>], n: usize| f.iter().flatten().any(|&i| i as usize >= n);
                if faces.len() != uv_faces.len()
                    || faces.iter().zip(&uv_faces).any(|(a, b)| a.len() != b.len())
                    || bad(&faces, count)
                    || bad(&uv_faces, uvs.len())
                {
                    return Err("faces do not match".into());
                }
                let levels = if n.bool("adaptiveTessellation", false) {
                    2
                } else {
                    n.int("staticSubdivisionLevel")
                };
                Ok(Geometry::Subdiv {
                    rest,
                    faces,
                    uvs,
                    uv_faces,
                    levels,
                })
            }
            other => Err(format!("bad geometry {other}").into()),
        }
    }

    fn shape(
        n: &Node,
        params: &HashMap<&str, &Node>,
        programs: &HashMap<&str, &Node>,
    ) -> Result<Shape, Error> {
        let [settings] = n.nodes("renderSettings") else {
            return Err("expected one render setting".into());
        };
        let [geometry] = n.texts("geometries") else {
            return Err("expected one geometry".into());
        };
        let [transform] = n.texts("transforms") else {
            return Err("expected one transform".into());
        };
        let mut s = Shape {
            name: n.name.clone(),
            geometry: geometry.clone(),
            transform: transform.clone(),
            vertex: settings.text("vertexShader").to_owned(),
            fragment: settings.text("fragmentShader").to_owned(),
            textures: HashMap::new(),
            constants: HashMap::new(),
            lights: HashMap::new(),
            matrices: HashMap::new(),
            cull: Cull::Back { ccw_front: true },
            blend: false,
            alpha_kill: false,
            sort: settings.int("sortType"),
        };
        let own = |name: &str| programs.get(name).map_or(&[][..], |p| p.nodes("params"));
        for p in own(&s.vertex)
            .iter()
            .chain(own(&s.fragment))
            .chain(settings.nodes("vertexShaderParams"))
            .chain(settings.nodes("fragmentShaderParams"))
        {
            let name = p.text("paramName").to_owned();
            match p.kind {
                "TextureParam" => _ = s.textures.insert(name, p.text("texture").to_owned()),
                "ConstantParam" => _ = s.constants.insert(name, padded(p.floats("value"))),
                "LightParam" => _ = s.lights.insert(name, p.int("property")),
                "TransformParam" => {
                    s.matrices.insert(
                        name,
                        MatrixParam {
                            property: p.int("property"),
                            transform: p.text("transform").to_owned(),
                            pass: p.text("renderPass").to_owned(),
                        },
                    );
                }
                other => return Err(format!("parameter {other}").into()),
            }
        }
        // `_CullDefault` culls back faces, counter-clockwise in front [I].
        if let Some(c) = params.get(settings.text("cullParams")) {
            let ccw_front = c.bool("ccwIsFront", true);
            s.cull = match c.int("cullFace") {
                0 => Cull::Front { ccw_front },
                1 => Cull::Back { ccw_front },
                _ => Cull::None,
            };
        }
        if let Some(b) = params.get(settings.text("blendParams")) {
            // srcBlend 5 is GL_ONE_MINUS_SRC_ALPHA, destBlend 4 GL_SRC_ALPHA
            // (`FUN_005183b4`); the ground is the only blended shape [V].
            if (b.int("srcBlend"), b.int("destBlend")) != (5, 4) {
                return Err("unexpected blend".into());
            }
            s.blend = true;
        }
        if let Some(a) = params.get(settings.text("alphaParams")) {
            // alphaKill: GL_GREATER 128 [I].
            s.alpha_kill = a.bool("enabled", false);
        }
        Ok(s)
    }

    fn channel(&mut self, c: &Node) -> Result<(), Error> {
        match c.kind {
            "TransformChannel" => {
                let target = c.text("target").to_owned();
                if !matches!(self.transforms.get(&target), Some(Transform::Max(_))) {
                    return Err(format!("{target} is not a MaxTransform").into());
                }
                let mut poses = Vec::new();
                for k in c.nodes("keyframes") {
                    let t = k.node("transform").ok_or("keyframe without transform")?;
                    poses.push(Pose::read(t, k.double("time"))?);
                }
                if poses.is_empty() {
                    return Err(format!("{target}: no keys").into());
                }
                self.channels.push(Channel::Transform { target, poses });
            }
            "GeometryChannel" => {
                let target = c.text("targetNode").to_owned();
                let count = self
                    .geometries
                    .get(&target)
                    .ok_or_else(|| format!("no geometry {target}"))?
                    .rest()
                    .positions
                    .len();
                let mut frames = Vec::new();
                for k in c.nodes("frames") {
                    let (f, _) = streams(k.nodes("arrays"), k.double("time"));
                    if f.positions.len() != count {
                        return Err(format!("{target}: frame size").into());
                    }
                    frames.push(f);
                }
                if frames.is_empty() {
                    return Err(format!("{target}: no frames").into());
                }
                self.channels.push(Channel::Geometry { target, frames });
            }
            other => return Err(format!("channel {other}").into()),
        }
        Ok(())
    }

    /// Every animated transform's matrix and geometry's streams at `t`
    /// seconds into the animations. `again` is false on the first pass, when
    /// channels that have not begun show their file state (or their first
    /// key if it is due by 0.4 s); later passes hold the last pass's end.
    pub fn sample(&self, t: f64, again: bool) -> Sample {
        let mut s = Sample::default();
        for c in &self.channels {
            match c {
                Channel::Transform { target, poses } => {
                    let pose = match place(poses.iter().map(|p| p.time), t) {
                        Place::Before if again => poses[poses.len() - 1],
                        Place::Before if poses[0].time <= FIRST_STEP => poses[0],
                        Place::Before => continue,
                        Place::Between(i, f) => Pose::between(&poses[i], &poses[i + 1], f),
                        Place::After => poses[poses.len() - 1],
                    };
                    s.matrices.insert(target.clone(), pose.matrix());
                }
                Channel::Geometry { target, frames } => {
                    let frame = match place(frames.iter().map(|f| f.time), t) {
                        Place::Before if again => frames[frames.len() - 1].clone(),
                        Place::Before if frames[0].time <= FIRST_STEP => frames[0].clone(),
                        Place::Before => continue,
                        Place::Between(i, f) => Frame::between(&frames[i], &frames[i + 1], f),
                        Place::After => frames[frames.len() - 1].clone(),
                    };
                    s.frames.insert(target.clone(), frame);
                }
            }
        }
        s
    }

    pub fn matrix(&self, sample: &Sample, name: &str) -> Mat4 {
        sample
            .matrices
            .get(name)
            .copied()
            .or_else(|| self.transforms.get(name).map(Transform::matrix))
            .unwrap_or(Mat4::IDENTITY)
    }
}

/// Animated state at one moment.
#[derive(Default)]
pub struct Sample {
    pub matrices: HashMap<String, Mat4>,
    pub frames: HashMap<String, Frame>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_transforms_turn_the_conjugate_and_stand_up() {
        // string_xform: (w, x) = (0.707, -0.707) and the Z up turn cancel.
        let p = Pose {
            time: 0.0,
            rotation: quat([
                std::f32::consts::FRAC_1_SQRT_2,
                -std::f32::consts::FRAC_1_SQRT_2,
                0.0,
                0.0,
            ]),
            scale_rotation: quat([1.0, 0.0, 0.0, 0.0]),
            scale: Vec3::ONE,
            translation: Vec3::new(1.0, 2.0, 3.0),
            extra: 1.0,
        };
        let m = p.matrix();
        assert!((m.transform_point3(Vec3::ZERO) - Vec3::new(1.0, 3.0, -2.0)).length() < 1e-5);
        assert!((m.transform_vector3(Vec3::Z) - Vec3::Z).length() < 1e-5);
    }

    #[test]
    fn keys_are_found_like_the_program() {
        let t = [0.4, 0.44, 0.48];
        assert!(matches!(place(t.iter().copied(), 0.3), Place::Before));
        assert!(matches!(place(t.iter().copied(), 0.4), Place::Between(0, f) if f == 0.0));
        assert!(matches!(
            place(t.iter().copied(), 0.46),
            Place::Between(1, _)
        ));
        assert!(matches!(place(t.iter().copied(), 0.48), Place::Between(1, f) if f == 1.0));
        assert!(matches!(place(t.iter().copied(), 0.5), Place::After));
    }
}
