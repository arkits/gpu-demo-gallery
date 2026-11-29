//! The scene as NVDemoView holds it, built from `skin1.nmb` + `geo_Skin1.nmb` (+ `menu.nma`
//! for the logo's texture and the menus): transforms, cameras, lights, textures, sampler and
//! render states, programs with their parameters, shapes, render passes.
use std::collections::HashMap;

use nv_scene::{Node, Value};

use crate::math::{Mat4, Vec3, Vec4};

pub type Error = Box<dyn std::error::Error>;

#[derive(Debug, Clone)]
pub struct Transform {
    pub name: String,
    pub parent: Option<usize>,
    pub scale: Vec3,
    pub rotation: Vec3,
    pub translation: Vec3,
    pub order: u32,
    /// Pivots and orientation, all zero in this scene but kept for the full chain.
    pub scale_pivot: Vec3,
    pub scale_pivot_translate: Vec3,
    pub rotation_pivot: Vec3,
    pub rotation_pivot_translate: Vec3,
    pub rotation_orientation: Vec3,
}

impl Transform {
    /// T · RPT · RP · R · RA · RP⁻¹ · SPT · SP · S · SP⁻¹ (the MayaTransform chain).
    pub fn local(&self) -> Mat4 {
        let neg = |v: &Vec3| [-v[0], -v[1], -v[2]];
        Mat4::translation(self.translation)
            * Mat4::translation(self.rotation_pivot_translate)
            * Mat4::translation(self.rotation_pivot)
            * Mat4::euler(self.order, self.rotation)
            * Mat4::euler(self.order, self.rotation_orientation)
            * Mat4::translation(neg(&self.rotation_pivot))
            * Mat4::translation(self.scale_pivot_translate)
            * Mat4::translation(self.scale_pivot)
            * Mat4::scale(self.scale)
            * Mat4::translation(neg(&self.scale_pivot))
    }
}

#[derive(Debug, Clone)]
pub struct Camera {
    pub name: String,
    pub screen_aspect: bool,
    pub aspect: f32,
    pub near: f32,
    pub far: f32,
    pub fov: f32,
    pub transform: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Light {
    pub name: String,
    pub transform: Option<usize>,
    pub color: Vec3,
    pub intensity: f32,
    pub position: Vec3,
}

#[derive(Debug, Clone)]
pub enum Param {
    Float {
        name: String,
        value: Vec4,
    },
    Transform {
        name: String,
        transform: Option<usize>,
        pass: Option<String>,
        map: u32,
    },
    Light {
        name: String,
        light: usize,
        property: u32,
        space: u32,
    },
    Misc {
        name: String,
        param: u32,
    },
    Texture {
        name: String,
        texture: String,
        sampler: String,
    },
    Buffer {
        name: String,
        members: Vec<Param>,
    },
}

#[derive(Debug, Clone)]
pub struct Program {
    pub name: String,
    pub file: String,
    pub profile: String,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub name: String,
    pub cull: String,
    pub blend: String,
    pub depth: String,
    pub vs: String,
    pub fs: String,
}

#[derive(Debug, Clone)]
pub struct Shape {
    pub name: String,
    pub transform: Option<usize>,
    pub settings: String,
    pub geometry: String,
    pub vparams: Vec<Param>,
    pub fparams: Vec<Param>,
}

#[derive(Debug, Clone)]
pub enum ShapeNode {
    Shape(usize),
    Group(String, Vec<ShapeNode>),
}

#[derive(Debug, Clone)]
pub struct Pass {
    pub name: String,
    pub color: Vec<String>,
    pub depth: String,
    pub clear_color: Option<Vec4>,
    pub clear_depth: Option<f32>,
    pub camera: String,
    pub shapes: Vec<String>,
    pub backgrounds: bool,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct Background {
    pub name: String,
    pub settings: String,
    pub vparams: Vec<Param>,
    pub fparams: Vec<Param>,
    pub fov_scale: f32,
}

#[derive(Debug, Clone)]
pub enum TextureSource {
    File(String),
    Cross(String),
    /// Width, height, format (0x500470 enum), samples.
    Target(u32, u32, u32, u32),
}

#[derive(Debug, Clone)]
pub struct Texture {
    pub name: String,
    pub source: TextureSource,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sampler {
    pub min: u32,
    pub mag: u32,
    pub mip: u32,
    pub wrap: [u32; 3],
    pub compare: bool,
}

/// `_TextureDefault`, and what a texture parameter without a state gets: linear filters,
/// linear mip filter, clamp to edge (the NVSamplerState constructor's defaults).
pub const SAMPLER_DEFAULT: Sampler = Sampler {
    min: 2,
    mag: 2,
    mip: 2,
    wrap: [0; 3],
    compare: false,
};

#[derive(Debug, Clone)]
pub struct Array {
    pub channel: String,
    pub components: u32,
    pub data: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct Geometry {
    pub name: String,
    pub arrays: Vec<Array>,
    /// Triangle lists (strips are expanded).
    pub indices: Vec<u32>,
}

#[derive(Default, Debug, Clone)]
pub struct Scene {
    pub transforms: Vec<Transform>,
    pub cameras: Vec<Camera>,
    pub lights: Vec<Light>,
    pub programs: Vec<Program>,
    pub textures: Vec<Texture>,
    pub samplers: HashMap<String, Sampler>,
    pub settings: Vec<Settings>,
    pub passes: Vec<Pass>,
    pub shapes: Vec<Shape>,
    pub groups: HashMap<String, ShapeNode>,
    pub geometries: Vec<Geometry>,
    pub backgrounds: Vec<Background>,
}

fn v3(n: &Node, f: &str, d: Vec3) -> Vec3 {
    n.vector(f)
        .filter(|v| v.len() >= 3)
        .map_or(d, |v| [v[0], v[1], v[2]])
}

fn v4(n: &Node, f: &str) -> Vec4 {
    let mut o = [0.0; 4];
    if let Some(v) = n.vector(f) {
        for (i, x) in v.iter().take(4).enumerate() {
            o[i] = *x;
        }
    }
    o
}

impl Scene {
    pub fn transform(&self, name: &str) -> Option<usize> {
        self.transforms.iter().position(|t| t.name == name)
    }
    pub fn camera(&self, name: &str) -> Option<usize> {
        self.cameras.iter().position(|t| t.name == name)
    }
    pub fn light(&self, name: &str) -> Option<usize> {
        self.lights.iter().position(|t| t.name == name)
    }
    pub fn program(&self, name: &str) -> Option<usize> {
        self.programs.iter().position(|t| t.name == name)
    }
    pub fn texture(&self, name: &str) -> Option<usize> {
        self.textures.iter().position(|t| t.name == name)
    }
    pub fn pass(&self, name: &str) -> Option<usize> {
        self.passes.iter().position(|t| t.name == name)
    }
    pub fn shape(&self, name: &str) -> Option<usize> {
        self.shapes.iter().position(|t| t.name == name)
    }
    pub fn geometry(&self, name: &str) -> Option<usize> {
        self.geometries.iter().position(|t| t.name == name)
    }
    pub fn settings_index(&self, name: &str) -> Option<usize> {
        self.settings.iter().position(|t| t.name == name)
    }

    pub fn world(&self, t: usize) -> Mat4 {
        let tr = &self.transforms[t];
        match tr.parent {
            Some(p) => self.world(p) * tr.local(),
            None => tr.local(),
        }
    }

    fn add_transforms(&mut self, list: &[Node], parent: Option<usize>) -> Result<(), Error> {
        for n in list {
            if n.kind != "MayaTransform" {
                return Err(format!("transform kind {} not supported", n.kind).into());
            }
            let i = self.transforms.len();
            self.transforms.push(Transform {
                name: n.name.clone(),
                parent,
                scale: v3(n, "scale", [1.0; 3]),
                rotation: v3(n, "rotation", [0.0; 3]),
                translation: v3(n, "translation", [0.0; 3]),
                order: n.int("rotationOrder").unwrap_or(0),
                scale_pivot: v3(n, "scalePivot", [0.0; 3]),
                scale_pivot_translate: v3(n, "scalePivotTranslate", [0.0; 3]),
                rotation_pivot: v3(n, "rotationPivot", [0.0; 3]),
                rotation_pivot_translate: v3(n, "rotationPivotTranslate", [0.0; 3]),
                rotation_orientation: v3(n, "rotationOrientation", [0.0; 3]),
            });
            self.add_transforms(n.many("children"), Some(i))?;
        }
        Ok(())
    }

    fn param(&self, n: &Node) -> Result<Param, Error> {
        let name = n.str("paramName").unwrap_or("").to_owned();
        Ok(match n.kind {
            "FloatParam" => Param::Float {
                name,
                value: v4(n, "value"),
            },
            "TransformParam" => {
                let t = n.str("transform").unwrap_or("");
                let p = n.str("renderPass").unwrap_or("");
                Param::Transform {
                    name,
                    transform: if t.is_empty() {
                        None
                    } else {
                        Some(self.transform(t).ok_or(format!("no transform {t}"))?)
                    },
                    pass: (!p.is_empty()).then(|| p.to_owned()),
                    map: n.int("map").ok_or("TransformParam without map")?,
                }
            }
            "LightParam" => {
                let l = n.str("light").unwrap_or("");
                Param::Light {
                    name,
                    light: self.light(l).ok_or(format!("no light {l}"))?,
                    property: n.int("property").unwrap_or(0),
                    space: n.int("space").unwrap_or(1),
                }
            }
            "MiscParam" => Param::Misc {
                name,
                param: n.int("param").unwrap_or(0),
            },
            "TextureParam" => Param::Texture {
                name,
                texture: n.str("texture").unwrap_or("").to_owned(),
                sampler: n.str("samplerState").unwrap_or("").to_owned(),
            },
            "ConstantBuffer" => Param::Buffer {
                name,
                members: n
                    .many("constants")
                    .iter()
                    .map(|c| self.param(c))
                    .collect::<Result<_, _>>()?,
            },
            k => return Err(format!("parameter kind {k} not supported").into()),
        })
    }

    fn params(&self, list: &[Node]) -> Result<Vec<Param>, Error> {
        list.iter().map(|p| self.param(p)).collect()
    }

    fn add_shapes(&mut self, list: &[Node]) -> Result<Vec<ShapeNode>, Error> {
        let mut out = Vec::new();
        for n in list {
            match n.kind {
                "ShapeGroup" => {
                    let kids = self.add_shapes(n.many("children"))?;
                    let g = ShapeNode::Group(n.name.clone(), kids);
                    self.groups.insert(n.name.clone(), g.clone());
                    out.push(g);
                }
                "Shape" => {
                    let t = n.str("transform").unwrap_or("");
                    let s = Shape {
                        name: n.name.clone(),
                        transform: self.transform(t),
                        settings: n.str("renderSettings").unwrap_or("").to_owned(),
                        geometry: n.str("geometry").unwrap_or("").to_owned(),
                        vparams: self.params(n.many("vShaderParams"))?,
                        fparams: self.params(n.many("fShaderParams"))?,
                    };
                    self.shapes.push(s);
                    let i = self.shapes.len() - 1;
                    self.groups.insert(n.name.clone(), ShapeNode::Shape(i));
                    out.push(ShapeNode::Shape(i));
                }
                k => return Err(format!("shape kind {k} not supported").into()),
            }
        }
        Ok(out)
    }

    fn add_geometry(&mut self, n: &Node) -> Result<(), Error> {
        if n.kind != "IndexedFaceSet" {
            return Err(format!("geometry kind {} not supported", n.kind).into());
        }
        let mut arrays = Vec::new();
        for a in n.many("data") {
            let (data, k) = match a.get("value") {
                Some(Value::Floats(v, k)) => (v.clone(), *k),
                _ => return Err(format!("{}: array {} not read", n.name, a.kind).into()),
            };
            arrays.push(Array {
                channel: a.str("channelName").unwrap_or("").to_owned(),
                components: k,
                data,
            });
        }
        let restart = n.bool("useRestartPrimIndex").unwrap_or(false);
        let mut indices = Vec::new();
        for l in n.many("indices") {
            let idx: Vec<u32> = match l.get("indices") {
                Some(Value::Shorts(v)) => v.iter().map(|&x| x as u32).collect(),
                _ => return Err(format!("{}: index list not read", n.name).into()),
            };
            match l.int("primType") {
                Some(3) => indices.extend(idx),
                Some(5) => {
                    // Strips, 0xffff restarting when asked.
                    for strip in idx.split(|&i| restart && i == 0xffff) {
                        for k in 2..strip.len() {
                            let (a, b, c) = (strip[k - 2], strip[k - 1], strip[k]);
                            if k % 2 == 0 {
                                indices.extend([a, b, c])
                            } else {
                                indices.extend([b, a, c])
                            }
                        }
                    }
                }
                p => return Err(format!("{}: primType {p:?} not supported", n.name).into()),
            }
        }
        self.geometries.push(Geometry {
            name: n.name.clone(),
            arrays,
            indices,
        });
        Ok(())
    }

    /// Reads the scene and geometry files and the menu scene's textures.
    pub fn build(scene: &Node, geo: &Node, menu: &Node) -> Result<Scene, Error> {
        let mut s = Scene::default();
        s.add_transforms(scene.many("transforms"), None)?;
        for n in scene.many("lights") {
            if n.kind != "PointLight" {
                return Err(format!("light kind {} not supported", n.kind).into());
            }
            s.lights.push(Light {
                name: n.name.clone(),
                transform: s.transform(n.str("transform").unwrap_or("")),
                color: v3(n, "color", [1.0; 3]),
                intensity: n.float("intensity").unwrap_or(1.0),
                position: v3(n, "position", [0.0; 3]),
            });
        }
        for n in scene.many("cameras") {
            if n.kind != "Camera" {
                return Err(format!("camera kind {} not supported", n.kind).into());
            }
            s.cameras.push(Camera {
                name: n.name.clone(),
                screen_aspect: n.bool("useScreenAspectRatio").unwrap_or(true),
                aspect: n.float("aspectRatio").unwrap_or(1.0),
                near: n.float("near").unwrap_or(1.0),
                far: n.float("far").unwrap_or(1000.0),
                fov: n.float("fieldOfView").unwrap_or(0.8),
                transform: s.transform(n.str("transform").unwrap_or("")),
            });
        }
        for n in scene.many("textures").iter().chain(menu.many("textures")) {
            let source = match n.kind {
                "2DTexture" => TextureSource::File(n.str("filename").unwrap_or("").to_owned()),
                "CubicCrossTexture" => {
                    TextureSource::Cross(n.str("filename").unwrap_or("").to_owned())
                }
                "Proc2DTexture" => {
                    let d = n
                        .ivec("dimensions")
                        .ok_or("Proc2DTexture without dimensions")?;
                    TextureSource::Target(
                        d[0] as u32,
                        d[1] as u32,
                        n.int("format").unwrap_or(33),
                        n.int("numSamples").unwrap_or(1),
                    )
                }
                k => return Err(format!("texture kind {k} not supported").into()),
            };
            s.textures.push(Texture {
                name: n.name.clone(),
                source,
            });
        }
        for n in scene.many("renderParams") {
            if n.kind == "SamplerState" {
                let w = |f: &str| n.int(f).unwrap_or(0);
                s.samplers.insert(
                    n.name.clone(),
                    Sampler {
                        min: w("minFilter"),
                        mag: w("magFilter"),
                        mip: w("mipFilter"),
                        wrap: [w("wrapU"), w("wrapV"), w("wrapW")],
                        compare: n.bool("enableShadowCompare").unwrap_or(false),
                    },
                );
            }
        }
        for n in scene.many("shaders").iter().chain(menu.many("shaders")) {
            let p = n.int("profile").unwrap_or_else(|| match n.word("profile") {
                Some("vs_4_0") => 5,
                _ => 17,
            });
            let e = n.str("entryFunc").unwrap_or("");
            let mut prog = Program {
                name: n.name.clone(),
                file: n.str("filename").unwrap_or("").to_owned(),
                profile: format!(
                    "{}|{}",
                    if e.is_empty() { "main" } else { e },
                    if p <= 6 { "gp4vp" } else { "gp4fp" }
                ),
                params: vec![],
            };
            prog.params = s.params(n.many("shaderParams"))?;
            s.programs.push(prog);
        }
        for n in scene
            .many("renderSettings")
            .iter()
            .chain(menu.many("renderSettings"))
        {
            s.settings.push(Settings {
                name: n.name.clone(),
                cull: n.str("cullParams").unwrap_or("").to_owned(),
                blend: n.str("blendParams").unwrap_or("").to_owned(),
                depth: n.str("depthParams").unwrap_or("").to_owned(),
                vs: n.str("vertexShader").unwrap_or("").to_owned(),
                fs: n.str("fragmentShader").unwrap_or("").to_owned(),
            });
        }
        for n in scene.many("backgrounds") {
            s.backgrounds.push(Background {
                name: n.name.clone(),
                settings: n.str("renderSettings").unwrap_or("").to_owned(),
                vparams: s.params(n.many("vShaderParams"))?,
                fparams: s.params(n.many("fShaderParams"))?,
                fov_scale: n.float("fovScale").unwrap_or(1.0),
            });
        }
        for n in scene.many("renderPasses") {
            s.passes.push(Pass {
                name: n.name.clone(),
                color: n.strs("colorTargets").to_vec(),
                depth: n.str("depthTarget").unwrap_or("").to_owned(),
                clear_color: n
                    .bool("clearsColor")
                    .unwrap_or(false)
                    .then(|| v4(n, "clearColor")),
                clear_depth: n
                    .bool("clearsDepth")
                    .unwrap_or(false)
                    .then(|| n.float("clearDepth").unwrap_or(1.0)),
                camera: n.str("camera").unwrap_or("").to_owned(),
                shapes: n.strs("shapes").to_vec(),
                backgrounds: n.bool("useSceneBackgrounds").unwrap_or(false),
                active: n.bool("active").unwrap_or(true),
            });
        }
        s.add_shapes(scene.many("shapes"))?;
        for n in geo.many("geometries") {
            s.add_geometry(n)?;
        }
        Ok(s)
    }

    /// Every FloatParam reachable from a node (a shader or a shape), for `slider_params.txt`.
    pub fn float_param_mut(&mut self, owner: &str, name: &str) -> Option<&mut Vec4> {
        fn find<'a>(ps: &'a mut [Param], name: &str) -> Option<&'a mut Vec4> {
            for p in ps {
                match p {
                    Param::Float { name: n, value } if n == name => return Some(value),
                    Param::Buffer { members, .. } => {
                        if let Some(v) = find(members, name) {
                            return Some(v);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        if let Some(i) = self.program(owner) {
            return find(&mut self.programs[i].params, name);
        }
        if let Some(i) = self.shape(owner) {
            let s = &mut self.shapes[i];
            if let Some(v) = find(&mut s.vparams, name) {
                return Some(v);
            }
            return find(&mut s.fparams, name);
        }
        if let Some(b) = self.backgrounds.iter_mut().find(|b| b.name == owner) {
            if let Some(v) = find(&mut b.vparams, name) {
                return Some(v);
            }
            return find(&mut b.fparams, name);
        }
        None
    }

    /// `slider_params.txt` (NVSliderManager::LoadValues, 0x416710): `owner/param_c value`,
    /// one component a line, onto the FloatParams.
    pub fn load_slider_params(&mut self, text: &str) {
        for line in text.lines() {
            let mut it = line.split_whitespace();
            let (Some(key), Some(val)) = (it.next(), it.next()) else {
                continue;
            };
            let Ok(v) = val.parse::<f32>() else { continue };
            let Some((owner, rest)) = key.split_once('/') else {
                continue;
            };
            let Some((param, comp)) = rest.rsplit_once('_') else {
                continue;
            };
            let c = match comp {
                "x" => 0,
                "y" => 1,
                "z" => 2,
                "w" => 3,
                _ => continue,
            };
            if let Some(p) = self.float_param_mut(owner, param) {
                p[c] = v;
            }
        }
    }

    /// Sets a FloatParam of a shader (`0x40c810`).
    pub fn set_float(&mut self, owner: &str, name: &str, v: Vec4) {
        if let Some(p) = self.float_param_mut(owner, name) {
            *p = v;
        }
    }
}
