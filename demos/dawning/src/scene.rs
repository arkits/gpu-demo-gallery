//! The chapters as Dawning.exe loads them (0x4040f0, 0x405080): each [Animation] block
//! of atiscript.txt, the objects its folder's .kf lists (0x433d20), their geometry from
//! .3ds (0x43a980), mapping and materials from .rbs (0x440d30, 0x442750), and their
//! animations from .vft (0x43e3f0).
use std::collections::HashMap;
use std::rc::Rc;

use crate::Error;
use crate::data::Files;
use crate::formats::{self, Mesh3ds, Rbs, Vft};
use crate::image::Image;
use crate::script::{self, Block};

/// "a\\b\\..\\c" against a folder, as R_File resolves it.
pub fn join(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for p in rel.split(['\\', '/']) {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/").to_ascii_lowercase()
}

fn swap(v: [f32; 3]) -> [f32; 3] {
    [v[0], v[2], v[1]]
}

/// The script's wildcards: `*` and `?`, without regard to case.
pub fn glob(pat: &str, s: &str) -> bool {
    fn m(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(b'*'), _) => m(&p[1..], s) || (!s.is_empty() && m(p, &s[1..])),
            (Some(b'?'), Some(_)) => m(&p[1..], &s[1..]),
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && m(&p[1..], &s[1..]),
            _ => false,
        }
    }
    m(pat.as_bytes(), s.as_bytes())
}

// ---------------------------------------------------------------- materials

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primary {
    None,
    Solid,
    Texture,
    /// Point sampled.
    TexturePs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secondary {
    None,
    Environment,
    Phong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    None,
    Add,
    Mul,
    /// The texture's alpha.
    Alpha,
}

/// One [apply] block's settings over [default] (0x43f2c0 defaults, flags 0x43fba0).
#[derive(Debug, Clone)]
pub struct Params {
    pub primary: Primary,
    pub color: [u8; 3],
    pub secondary: Secondary,
    pub secondary_filtered: bool,
    pub texture2: String,
    pub combine_mul: bool,
    pub gouraud: bool,
    pub blend: Blend,
    pub vertex_alpha: bool,
    pub hide_object: bool,
    pub hide_polygons: bool,
    pub fogging: bool,
    pub culling: bool,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            primary: Primary::Texture,
            color: [0; 3],
            secondary: Secondary::None,
            secondary_filtered: true,
            texture2: String::new(),
            combine_mul: false,
            gouraud: true,
            blend: Blend::None,
            vertex_alpha: false,
            hide_object: false,
            hide_polygons: false,
            fogging: false,
            culling: true,
        }
    }
}

impl Params {
    fn apply(&mut self, b: &Block) -> Result<(), Error> {
        for (k, v) in &b.vars {
            let lv = v.to_ascii_lowercase();
            match k.as_str() {
                "primary" => {
                    self.primary = match lv.as_str() {
                        "none" => Primary::None,
                        "solid" => Primary::Solid,
                        "texture" => Primary::Texture,
                        "texture_ps" => Primary::TexturePs,
                        _ => return Err(format!("Primary {v}").into()),
                    }
                }
                "color" => {
                    let c = u32::from_str_radix(lv.trim(), 16).unwrap_or(0);
                    self.color = [(c >> 16) as u8, (c >> 8) as u8, c as u8];
                }
                "secondary" => {
                    (self.secondary, self.secondary_filtered) = match lv.as_str() {
                        "none" => (Secondary::None, true),
                        "environment" => (Secondary::Environment, true),
                        "environment_ps" => (Secondary::Environment, false),
                        "phong" => (Secondary::Phong, true),
                        "phong_ps" => (Secondary::Phong, false),
                        _ => return Err(format!("Secondary {v}").into()),
                    }
                }
                "texture2" => self.texture2 = lv,
                "surfacecombine" => self.combine_mul = lv.starts_with("mul"),
                "shading" => self.gouraud = lv == "gouraud",
                "alphamode" => {
                    self.blend = match lv.as_str() {
                        "none" => Blend::None,
                        "additive" => Blend::Add,
                        "multiplicative" => Blend::Mul,
                        "alpha" => Blend::Alpha,
                        _ => return Err(format!("AlphaMode {v}").into()),
                    }
                }
                "vertexalpha" => self.vertex_alpha = script::truth(v),
                "hideobject" => self.hide_object = script::truth(v),
                "hidepolygons" => self.hide_polygons = script::truth(v),
                "fogging" => self.fogging = script::truth(v),
                "culling" => self.culling = script::truth(v),
                _ => {}
            }
        }
        Ok(())
    }

    /// 0x4433b0: fog only without vertex alpha, and on blended surfaces only when lit.
    pub fn fog(&self) -> bool {
        self.fogging && !self.vertex_alpha && (self.blend == Blend::None || self.gouraud)
    }
}

#[derive(Debug, Clone)]
pub struct Material {
    pub p: Params,
    /// Index into Scene::textures.
    pub texture: Option<usize>,
    pub texture2: Option<usize>,
    pub mipmaps: u32,
    pub rbs_name: String,
}

// ---------------------------------------------------------------- geometry

/// One 3DS mesh made an object part: corners in the object's frame (y up), ready to
/// be placed by the animation's matrix.
#[derive(Debug, Clone, Default)]
pub struct Part {
    pub name: String,
    /// Three per face.
    pub pos: Vec<[f32; 3]>,
    pub normal: Vec<[f32; 3]>,
    pub uv: Vec<[f32; 2]>,
    pub face_material: Vec<u16>,
    pub face_hidden: Vec<bool>,
    /// The 3DS vertex index of each corner, for morphing and skinning.
    pub source: Vec<u16>,
    /// Each 3DS vertex in the part's frame.
    pub local: Vec<[f32; 3]>,
    pub mesh: usize,
}

/// A skeleton's skin (0x42f420, 0x42feb0): the skin object's mesh, moved by the
/// skeleton's parts as bones. Per weight: vertex, bone part, weight, and where the
/// vertex sat in the bone's frame when bound.
#[derive(Debug, Clone)]
pub struct Skin {
    pub object: usize,
    pub part: usize,
    pub weights: Vec<(u16, usize, f32, [f32; 3])>,
    /// The skin's normals in each weight's bone frame, per corner: (bone part, weight,
    /// normal) lists.
    pub normals: Vec<Vec<(usize, f32, [f32; 3])>>,
}

/// One [animation] of an object.
#[derive(Debug, Clone)]
pub struct Anim {
    pub vft: Rc<Vft>,
    pub fps: f32,
    pub looping: bool,
    pub linear: bool,
    /// Node of each part (None: the part keeps the first animation's place).
    pub nodes: Vec<Option<usize>>,
    pub scale: f32,
}

#[derive(Debug, Clone)]
pub struct Object {
    pub name: String,
    pub world: bool,
    pub scale: f32,
    pub parts: Vec<Part>,
    pub materials: Vec<Material>,
    /// By the animation's Index.
    pub anims: Vec<Option<Anim>>,
    pub hidden: bool,
    pub meshes: Vec<Mesh3ds>,
    /// CrossMode orthonormalized: interpolated matrices are made orthonormal again.
    pub orthonormal: bool,
    /// Every mesh of the 3DS file in its own frame, for morphing (0x438ca0 moves them
    /// all).
    pub morph_local: Vec<Vec<[f32; 3]>>,
    pub skin: Option<Skin>,
    pub skd: Option<formats::Skd>,
}

// ---------------------------------------------------------------- the chapter

#[derive(Debug, Clone)]
pub struct LightDef {
    pub target: String,
    pub hotspot: f32,
    pub falloff: f32,
    pub brightness: f32,
    pub flare: bool,
    pub flare_scale: f32,
}

#[derive(Debug, Clone)]
pub enum Event {
    Hide {
        frame: f32,
        target: Option<String>,
        mesh: Option<String>,
        visible: bool,
        tag: i32,
    },
    Fade {
        target: String,
        start: f32,
        end: f32,
        from: f32,
        to: f32,
    },
    Flash {
        start: f32,
        middle: f32,
        end: f32,
        color: [f32; 3],
    },
    Sync {
        frame: f32,
        target: String,
        index: usize,
        anim_frame: f32,
        camera: bool,
    },
    UvAnim {
        target: String,
        mesh: String,
        speed: [f32; 2],
    },
    Particle {
        name: String,
        /// Which of the scene's particle files.
        system: usize,
        target: Option<String>,
        position: [f32; 3],
        reset: f32,
        delay: f32,
        repeat: i32,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Transition {
    pub duration: f32,
    pub effect: u32,
}

pub struct Chapter {
    pub name: String,
    pub dir: String,
    pub ambient: [f32; 3],
    pub fog_color: [f32; 3],
    pub fogging: bool,
    pub fog_coeff: f32,
    pub clear: [f32; 3],
    pub front: f32,
    pub back: f32,
    pub fov: f32,
    pub start_frame: f32,
    pub end_frame: f32,
    pub start_camera: String,
    pub start_camera_index: usize,
    pub transition_in: Option<Transition>,
    pub transition_out: Option<Transition>,
    pub lights: Vec<LightDef>,
    pub events: Vec<Event>,
    pub objects: Vec<Object>,
    pub anim_textures: Vec<AnimTexture>,
}

#[derive(Debug, Clone)]
pub struct AnimTexture {
    /// The texture it replaces, and its frames.
    pub target: usize,
    pub frames: Vec<usize>,
    pub fps: f32,
}

#[derive(Default)]
pub struct Textures {
    pub images: Vec<Image>,
    pub mips: Vec<u32>,
    by_path: HashMap<String, usize>,
}

impl Textures {
    /// A picture by path, with "ALPHA_" + its name beside it as its alpha, as
    /// FUN_00440d30 builds maps. None when there is no such file.
    pub fn load(
        &mut self,
        files: &Files,
        path: &str,
        alpha: Option<&str>,
        mips: u32,
    ) -> Option<usize> {
        let key = format!("{path}|{}", alpha.unwrap_or(""));
        if let Some(&i) = self.by_path.get(&key) {
            self.mips[i] = self.mips[i].max(mips);
            return Some(i);
        }
        let data = files.get(path).ok()?;
        let mut img = crate::image::read(path, data).ok()?;
        let alpha_path = match alpha {
            Some(a) => Some(a.to_string()),
            None => {
                let (dir, leaf) = path.rsplit_once('/').unwrap_or(("", path));
                Some(join(dir, &format!("alpha_{leaf}")))
            }
        };
        if let Some(a) = alpha_path
            && let Ok(d) = files.get(&a)
            && let Ok(mask) = crate::image::read(&a, d)
        {
            img = img.with_alpha(&mask);
        }
        let i = self.images.len();
        self.images.push(img);
        self.mips.push(mips);
        self.by_path.insert(key, i);
        Some(i)
    }
}

pub struct Scene {
    pub chapters: Vec<Chapter>,
    pub textures: Textures,
    /// The particle files, each once, by name.
    pub particles: Vec<(String, crate::particles::Definition)>,
}

impl Scene {
    pub fn load(files: &Files) -> Result<Self, Error> {
        let open = |name: &str| -> Option<String> {
            let d = files.get(&name.to_ascii_lowercase()).ok()?;
            Some(d.iter().map(|&c| c as char).collect())
        };
        let text = open("atiscript.txt").ok_or("missing atiscript.txt")?;
        let blocks = script::parse(&text, &open)?;
        let mut textures = Textures::default();
        let mut chapters = Vec::new();
        let mut particles = Vec::new();
        let mut pictures = std::collections::HashMap::new();
        for b in blocks
            .iter()
            .filter(|b| b.kind().eq_ignore_ascii_case("animation"))
        {
            chapters.push(chapter(
                files,
                b,
                &mut textures,
                &mut particles,
                &mut pictures,
            )?);
        }
        Ok(Self {
            chapters,
            textures,
            particles,
        })
    }
}

fn color(b: &Block, key: &str, default: [f32; 3]) -> [f32; 3] {
    let d = default.map(|v| v * 255.0);
    b.triple(key, d).map(|v| v / 255.0)
}

fn chapter(
    files: &Files,
    b: &Block,
    textures: &mut Textures,
    particles: &mut Vec<(String, crate::particles::Definition)>,
    pictures: &mut std::collections::HashMap<String, crate::image::Image>,
) -> Result<Chapter, Error> {
    let props = b
        .child("properties")
        .ok_or("chapter without [Properties]")?;
    let dir = props.text("objectdirectory", "").to_ascii_lowercase();
    let trans = |kind: &str| {
        b.child(kind).map(|t| Transition {
            duration: t.float("duration", 0.0),
            effect: t.float("effect", 0.0) as u32,
        })
    };
    let mut lights = Vec::new();
    let mut events = Vec::new();
    let opt = |s: Option<&str>| s.map(|s| s.to_ascii_lowercase());
    for c in &b.children {
        let kind = c.kind().to_ascii_lowercase();
        match kind.as_str() {
            "light" => lights.push(LightDef {
                target: c.text("target", "").to_ascii_lowercase(),
                hotspot: c.float("hotspot", 0.0),
                falloff: c.float("falloff", 0.0),
                brightness: c.float("brightness", 1.0),
                flare: c.flag("flarereflection", false),
                flare_scale: c.float("flarereflectionscale", 1.0),
            }),
            "hide" => events.push(Event::Hide {
                frame: c.float("frame", 0.0),
                target: opt(c.get("target")),
                mesh: opt(c.get("meshname")),
                visible: c.flag("visible", true),
                tag: c.float("tag", 0.0) as i32,
            }),
            "fade" => events.push(Event::Fade {
                target: c.text("target", "").to_ascii_lowercase(),
                start: c.float("startframe", 0.0),
                end: c.float("endframe", 0.0),
                from: c.float("startvertexalpha", 0.0),
                to: c.float("endvertexalpha", 1.0),
            }),
            "flash" => events.push(Event::Flash {
                start: c.float("startframe", 0.0),
                middle: c.float("middleframe", 0.0),
                end: c.float("endframe", 0.0),
                color: color(c, "color", [1.0; 3]),
            }),
            "sync" => events.push(Event::Sync {
                frame: c.float("frame", 0.0),
                target: c.text("target", "").to_ascii_lowercase(),
                index: c.float("animindex", 0.0) as usize,
                anim_frame: c.float("animframe", 0.0),
                camera: c.flag("activatecamera", true),
            }),
            "uvanimation" => events.push(Event::UvAnim {
                target: c.text("target", "").to_ascii_lowercase(),
                mesh: c.text("meshname", "*").to_ascii_lowercase(),
                speed: [c.float("uspeed", 0.0), c.float("vspeed", 0.0)],
            }),
            "particle" => {
                let file = join("", &c.text("file", "")).to_ascii_lowercase();
                let system = match particles.iter().position(|(name, _)| *name == file) {
                    Some(i) => i,
                    None => {
                        let def = crate::particles::Definition::read(files.get(&file)?, pictures)
                            .map_err(|e| format!("{file}: {e}"))?;
                        particles.push((file.clone(), def));
                        particles.len() - 1
                    }
                };
                events.push(Event::Particle {
                    name: c.title().to_string(),
                    system,
                    target: opt(c.get("target")),
                    position: c.triple("position", [0.0; 3]),
                    // The script's defaults (`0x409f70`).
                    reset: c.float("resettimeout", 100_000.0),
                    delay: c.float("delay", 0.0),
                    repeat: c.float("repeat", 0.0) as i32,
                })
            }
            _ => {}
        }
    }
    // Every .kf in the chapter's folder (findFirst "*.kf").
    let mut objects = Vec::new();
    let mut anim_textures = Vec::new();
    let prefix = format!("{dir}/");
    for name in files.names() {
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        if rest.contains('/') || !rest.ends_with(".kf") {
            continue;
        }
        let text: String = files.get(&name)?.iter().map(|&c| c as char).collect();
        let blocks = script::parse(&text, &|_| None)?;
        for ob in &blocks {
            objects.push(object(files, &dir, ob, textures, &mut anim_textures)?);
        }
    }
    link_skins(&mut objects);
    Ok(Chapter {
        name: b.title().to_string(),
        dir,
        ambient: color(props, "ambientlight", [0.0; 3]),
        fog_color: color(props, "fogcolor", [0.0; 3]),
        fogging: props.flag("fogging", false),
        fog_coeff: props.float("fogcoeff", 0.0),
        clear: color(props, "clearingcolor", [0.0; 3]),
        front: props.float("frontplane", 1.0),
        back: props.float("backplane", 1000.0),
        fov: props.float("fov", 45.0),
        start_frame: props.float("startframe", 0.0),
        end_frame: props.float("endframe", 0.0),
        start_camera: props.text("startcamera", "camera").to_ascii_lowercase(),
        start_camera_index: props.float("startcameraindex", 0.0) as usize,
        transition_in: trans("transitionin"),
        transition_out: trans("transitionout"),
        lights,
        events,
        objects,
        anim_textures,
    })
}

/// Normals as P_VirtualObject::calculateNormals makes them from the smoothing groups:
/// normalized face normals summed over faces sharing a group at a vertex.
pub fn normals(verts: &[[f32; 3]], faces: &[[usize; 3]], groups: &[u32]) -> Vec<[[f32; 3]; 3]> {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let norm = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 {
            v.map(|c| c / l)
        } else {
            [0.0, 1.0, 0.0]
        }
    };
    let fnorm: Vec<[f32; 3]> = faces
        .iter()
        .map(|f| {
            norm(cross(
                sub(verts[f[1]], verts[f[0]]),
                sub(verts[f[2]], verts[f[0]]),
            ))
        })
        .collect();
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); verts.len()];
    for (i, f) in faces.iter().enumerate() {
        for &v in f {
            at[v].push(i);
        }
    }
    faces
        .iter()
        .enumerate()
        .map(|(i, f)| {
            f.map(|v| {
                if groups[i] == 0 {
                    return fnorm[i];
                }
                let mut s = [0.0f32; 3];
                for &j in &at[v] {
                    if j == i || groups[j] & groups[i] != 0 {
                        for c in 0..3 {
                            s[c] += fnorm[j][c];
                        }
                    }
                }
                norm(s)
            })
        })
        .collect()
}

fn invert3(m: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let a = m;
    let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
        - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
    let d = if det.abs() > 1e-12 { 1.0 / det } else { 0.0 };
    [
        [
            (a[1][1] * a[2][2] - a[1][2] * a[2][1]) * d,
            (a[0][2] * a[2][1] - a[0][1] * a[2][2]) * d,
            (a[0][1] * a[1][2] - a[0][2] * a[1][1]) * d,
        ],
        [
            (a[1][2] * a[2][0] - a[1][0] * a[2][2]) * d,
            (a[0][0] * a[2][2] - a[0][2] * a[2][0]) * d,
            (a[0][2] * a[1][0] - a[0][0] * a[1][2]) * d,
        ],
        [
            (a[1][0] * a[2][1] - a[1][1] * a[2][0]) * d,
            (a[0][1] * a[2][0] - a[0][0] * a[2][1]) * d,
            (a[0][0] * a[1][1] - a[0][1] * a[1][0]) * d,
        ],
    ]
}

/// v * m for a row vector.
pub fn mul3(v: [f32; 3], m: &[[f32; 3]; 3]) -> [f32; 3] {
    [0, 1, 2].map(|c| v[0] * m[0][c] + v[1] * m[1][c] + v[2] * m[2][c])
}

fn object(
    files: &Files,
    dir: &str,
    b: &Block,
    textures: &mut Textures,
    anim_textures: &mut Vec<AnimTexture>,
) -> Result<Object, Error> {
    let name = b.name.to_ascii_lowercase();
    let geo = b
        .child("geometry")
        .ok_or_else(|| format!("{name}: no [geometry]"))?;
    let path = join(dir, &geo.text("3ds", ""));
    let meshes = formats::read_3ds(files.get(&path)?)?;
    let scale = geo.float("scale", 1.0);
    let translate = geo.flag("translate", true);
    let transform = geo.flag("transform", true);
    // Animations by their index.
    let mut anims: Vec<Option<Anim>> = Vec::new();
    for a in b.of("animation") {
        let index = a.float("index", 0.0) as usize;
        let vue = join(dir, &a.text("vue", ""));
        let vft_path = vue
            .strip_suffix(".vue")
            .map(|s| format!("{s}.vft"))
            .unwrap_or(vue);
        let vft = Rc::new(formats::read_vft(files.get(&vft_path)?)?);
        let nodes = Vec::new();
        if anims.len() <= index {
            anims.resize(index + 1, None);
        }
        anims[index] = Some(Anim {
            vft,
            fps: a.float("fps", 35.0),
            looping: a.flag("looping", true),
            linear: !a
                .text("interpolation", "linear")
                .eq_ignore_ascii_case("none"),
            nodes,
            scale,
        });
    }
    // The parts: the meshes the first animation names, as FUN_00438a70 builds them.
    let first = anims
        .iter()
        .flatten()
        .next()
        .ok_or_else(|| format!("{name}: no animation"))?;
    let mut names: Vec<String> = first.vft.nodes.clone();
    names.extend(first.vft.morphs.iter().cloned());
    let mut parts = Vec::new();
    for node in &names {
        let Some(mi) = meshes
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(node))
        else {
            continue;
        };
        let m = &meshes[mi];
        let t = if translate { m.matrix[3] } else { [0.0; 3] };
        let r = if transform {
            invert3([m.matrix[0], m.matrix[1], m.matrix[2]])
        } else {
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        };
        let local: Vec<[f32; 3]> = m
            .verts
            .iter()
            .map(|v| {
                let d = [
                    (v[0] - t[0]) * scale,
                    (v[1] - t[1]) * scale,
                    (v[2] - t[2]) * scale,
                ];
                swap(mul3(d, &r))
            })
            .collect();
        // Winding reversed by the change of hand.
        let faces: Vec<[usize; 3]> = m
            .faces
            .iter()
            .map(|f| [f[0] as usize, f[2] as usize, f[1] as usize])
            .collect();
        let n = normals(&local, &faces, &m.smoothing);
        let mut p = Part {
            name: m.name.clone(),
            mesh: mi,
            local: local.clone(),
            ..Default::default()
        };
        for (fi, f) in faces.iter().enumerate() {
            for k in 0..3 {
                p.pos.push(local[f[k]]);
                p.normal.push(n[fi][k]);
                p.uv.push(
                    m.uv.get(f[k])
                        .copied()
                        .map(|u| [u[0], 1.0 - u[1]])
                        .unwrap_or([0.0; 2]),
                );
                p.source.push(f[k] as u16);
            }
            p.face_material.push(u16::MAX);
            p.face_hidden.push(false);
        }
        parts.push(p);
    }
    for a in anims.iter_mut().flatten() {
        a.nodes = parts
            .iter()
            .map(|p| {
                let n = a
                    .vft
                    .nodes
                    .iter()
                    .position(|n| n.eq_ignore_ascii_case(&p.name));
                n.or_else(|| {
                    a.vft
                        .morphs
                        .iter()
                        .position(|n| n.eq_ignore_ascii_case(&p.name))
                        .map(|i| 0x1000 + i)
                })
            })
            .collect();
    }
    let morph_local: Vec<Vec<[f32; 3]>> =
        if anims.iter().flatten().any(|a| !a.vft.morphs.is_empty()) {
            meshes
                .iter()
                .map(|m| {
                    let t = if translate { m.matrix[3] } else { [0.0; 3] };
                    let r = if transform {
                        invert3([m.matrix[0], m.matrix[1], m.matrix[2]])
                    } else {
                        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
                    };
                    m.verts
                        .iter()
                        .map(|v| {
                            swap(mul3(
                                [
                                    (v[0] - t[0]) * scale,
                                    (v[1] - t[1]) * scale,
                                    (v[2] - t[2]) * scale,
                                ],
                                &r,
                            ))
                        })
                        .collect()
                })
                .collect()
        } else {
            Vec::new()
        };
    let mut o = Object {
        name: name.clone(),
        world: name.starts_with("world_"),
        scale,
        parts,
        materials: Vec::new(),
        anims,
        hidden: false,
        meshes,
        orthonormal: geo
            .text("crossmode", "normalized")
            .eq_ignore_ascii_case("orthonormalized"),
        morph_local,
        skin: None,
        skd: match geo.get("skindata") {
            Some(f) if !f.is_empty() => Some(formats::read_skd(files.get(&join(dir, f))?)?),
            _ => None,
        },
    };
    if let Some(mb) = b.child("materials") {
        materials(files, dir, mb, &mut o, textures, anim_textures)?;
    } else {
        // No [materials]: P_Material defaults (FUN_00440d00), white and lit.
        o.materials.push(Material {
            p: Params::default(),
            texture: None,
            texture2: None,
            mipmaps: 1,
            rbs_name: String::new(),
        });
        for p in &mut o.parts {
            p.face_material.fill(0);
        }
    }
    Ok(o)
}

/// FUN_00440d30: the [source] .rbs gives every 3DS face its material and mapping, found
/// by the face's corners (FUN_00442750), and the [apply] blocks set what each becomes.
fn materials(
    files: &Files,
    dir: &str,
    mb: &Block,
    o: &mut Object,
    textures: &mut Textures,
    anim_textures: &mut Vec<AnimTexture>,
) -> Result<(), Error> {
    let src = mb.child("source").ok_or("[materials] without [source]")?;
    let rbs_path = join(dir, &src.text("rbs", ""));
    let rbs: Rbs = formats::read_rbs(files.get(&rbs_path)?)?;
    let tex_dir = join(dir, &src.text("textures", ".\\"));
    let shared_dir = join(dir, &src.text("sharedtextures", ".\\"));
    let mipmaps = src.float("mipmaps", 1.0).max(1.0) as u32;
    let find = |name: &str| -> String {
        let a = join(&tex_dir, name);
        if files.get(&a).is_ok() {
            a
        } else {
            join(&shared_dir, name)
        }
    };
    // Per part, per face: the RBS material id and the corners' mapping.
    let mut face_rbs: Vec<Vec<i32>> = Vec::new();
    for p in &mut o.parts {
        let mut ids = vec![-1; p.face_material.len()];
        let Some(ro) = rbs
            .objects
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(&p.name))
            .or_else(|| {
                // Morph targets share the base mesh's mapping.
                rbs.objects.first().filter(|_| rbs.objects.len() <= 2)
            })
        else {
            face_rbs.push(ids);
            continue;
        };
        let key = |v: [f32; 3]| v.map(f32::to_bits);
        let mut index: HashMap<[[u32; 3]; 3], usize> = HashMap::new();
        for (fi, f) in ro.faces.iter().enumerate() {
            if f.corners.len() == 3 {
                let k = [0, 1, 2].map(|c| key(ro.verts[f.corners[c].0 as usize]));
                index.entry(k).or_insert(fi);
            }
        }
        let m = &o.meshes[p.mesh];
        for fi in 0..ids.len() {
            // The RBS keeps 3DS coordinates with y and z swapped, unscaled.
            let k = [0, 1, 2].map(|c| key(swap(m.verts[p.source[fi * 3 + c] as usize])));
            if let Some(&rf) = index.get(&k) {
                let f = &ro.faces[rf];
                ids[fi] = f.material;
                for c in 0..3 {
                    p.uv[fi * 3 + c] = f.corners[c].2;
                }
            }
        }
        face_rbs.push(ids);
    }
    // [default], then each [apply] in order.
    let mut base = Params::default();
    if let Some(d) = mb.child("default") {
        base.apply(d)?;
    }
    // Per part, per face: the settings it ends with.
    let mut chosen: Vec<Vec<Option<Params>>> = o
        .parts
        .iter()
        .map(|p| vec![None; p.face_material.len()])
        .collect();
    let mut claimed = vec![false; o.parts.len()];
    for ap in mb.of("apply") {
        let mut p = base.clone();
        p.apply(ap)?;
        let filter = ap.text("object", "*");
        let material = ap.get("material").map(|m| m.to_string());
        for (pi, part) in o.parts.iter().enumerate() {
            if !glob(&filter, &part.name) {
                continue;
            }
            if material.is_none() && claimed[pi] {
                continue;
            }
            for fi in 0..part.face_material.len() {
                let id = face_rbs[pi][fi];
                let mname = rbs.material(id).map(|m| m.name.as_str()).unwrap_or("");
                if let Some(want) = &material
                    && !want.eq_ignore_ascii_case(mname)
                {
                    continue;
                }
                chosen[pi][fi] = Some(p.clone());
            }
            if material.is_none() {
                claimed[pi] = true;
            }
        }
    }
    // One Material per distinct (rbs material, settings).
    let mut table: Vec<(i32, String)> = Vec::new();
    for (pi, part) in o.parts.iter_mut().enumerate() {
        for fi in 0..part.face_material.len() {
            let id = face_rbs[pi][fi];
            let Some(p) = chosen[pi][fi].clone() else {
                continue;
            };
            let sig = format!("{p:?}");
            let mi = match table.iter().position(|(i, s)| *i == id && *s == sig) {
                Some(i) => i,
                None => {
                    let rm = rbs.material(id);
                    let image = rm.and_then(|m| rbs.image(m.image));
                    let texture = match (p.primary, image) {
                        (Primary::Texture | Primary::TexturePs, Some(img)) => {
                            textures.load(files, &find(&img.to_ascii_lowercase()), None, mipmaps)
                        }
                        _ => None,
                    };
                    let texture2 = if p.secondary != Secondary::None && !p.texture2.is_empty() {
                        textures.load(files, &find(&p.texture2), None, mipmaps)
                    } else {
                        None
                    };
                    o.materials.push(Material {
                        p,
                        texture,
                        texture2,
                        mipmaps,
                        rbs_name: rm.map(|m| m.name.clone()).unwrap_or_default(),
                    });
                    table.push((id, sig));
                    o.materials.len() - 1
                }
            };
            part.face_material[fi] = mi as u16;
            part.face_hidden[fi] = o.materials[mi].p.hide_polygons;
        }
    }
    if o.parts
        .iter()
        .any(|p| p.face_material.iter().any(|&m| m != u16::MAX))
        && o.materials.iter().all(|m| m.p.hide_object)
    {
        o.hidden = true;
    }
    // [animtexture]: the frames replace the target picture in turn.
    for at in mb.of("animtexture") {
        let target = at.text("target", "").to_ascii_lowercase();
        let source = at.text("source", "").to_ascii_lowercase();
        let alpha = at.get("sourcealpha").map(|s| s.to_ascii_lowercase());
        let start = at.float("start", 0.0) as usize;
        let count = at.float("frames", 0.0) as usize;
        let fps = at.float("fps", 10.0);
        let Some(t) = textures
            .by_path
            .iter()
            .find(|(k, _)| {
                k.split('|')
                    .next()
                    .is_some_and(|p| p.ends_with(&format!("/{target}")))
            })
            .map(|(_, &i)| i)
        else {
            continue;
        };
        let mut frames = Vec::new();
        for i in start..start + count {
            let name = printf(&source, i);
            let alpha = alpha.as_ref().map(|a| find(&printf(a, i)));
            if let Some(f) = textures.load(files, &find(&name), alpha.as_deref(), mipmaps) {
                frames.push(f);
            }
        }
        anim_textures.push(AnimTexture {
            target: t,
            frames,
            fps,
        });
    }
    Ok(())
}

/// "%03d" and "%02d" in a name.
fn printf(pat: &str, n: usize) -> String {
    let Some(i) = pat.find('%') else {
        return pat.to_string();
    };
    let rest = &pat[i + 1..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let width: usize = digits.trim_start_matches('0').parse().unwrap_or(0);
    let after = &rest[digits.len() + 1..];
    format!("{}{:0width$}{}", &pat[..i], n, after, width = width)
}

/// Binds each "skeleton_X" to "skin_X" (0x405080, 0x42feb0) at both objects' first
/// animation frame.
fn link_skins(objects: &mut [Object]) {
    for si in 0..objects.len() {
        let Some(rest) = objects[si]
            .name
            .strip_prefix("skeleton_")
            .map(str::to_string)
        else {
            continue;
        };
        let Some(ki) = objects
            .iter()
            .position(|o| o.name == format!("skin_{rest}"))
        else {
            continue;
        };
        let Some(skd) = objects[ki].skd.clone() else {
            continue;
        };
        let skin = &objects[ki];
        let sk = &objects[si];
        let Some(part) = skin
            .parts
            .iter()
            .position(|p| skd.skins.iter().any(|n| n.eq_ignore_ascii_case(&p.name)))
        else {
            continue;
        };
        let (Some(sa), Some(ka)) = (
            skin.anims.iter().flatten().next(),
            sk.anims.iter().flatten().next(),
        ) else {
            continue;
        };
        let Some(Some(snode)) = sa.nodes.get(part).copied() else {
            continue;
        };
        let (rs, ts) = crate::prism::node_transform(sa, snode, 0.0);
        let sp = &skin.parts[part];
        let world: Vec<[f32; 3]> = sp
            .local
            .iter()
            .enumerate()
            .map(|(v, l)| {
                let o = skd
                    .offsets
                    .get(v)
                    .map_or([0.0; 3], |o| crate::prism::swap(*o).map(|c| c * skin.scale));
                let w = crate::prism::mul(*l, &rs);
                [
                    w[0] + ts[0] + o[0],
                    w[1] + ts[1] + o[1],
                    w[2] + ts[2] + o[2],
                ]
            })
            .collect();
        let bone_part: Vec<Option<usize>> = skd
            .bones
            .iter()
            .map(|b| sk.parts.iter().position(|p| p.name.eq_ignore_ascii_case(b)))
            .collect();
        let bind = |bp: usize| -> Option<(crate::prism::M3, [f32; 3])> {
            let node = ka.nodes.get(bp).copied().flatten()?;
            let (r, t) = crate::prism::node_transform(ka, node, 0.0);
            let r = if sk.orthonormal {
                crate::prism::orthonormal(r)
            } else {
                r
            };
            Some((r, t))
        };
        let mut weights = Vec::new();
        let mut per_vertex: Vec<Vec<(usize, f32, crate::prism::M3)>> =
            vec![Vec::new(); world.len()];
        for &(v, b, w) in &skd.records {
            let (Some(Some(bp)), Some(pos)) = (bone_part.get(b as usize), world.get(v as usize))
            else {
                continue;
            };
            let Some((r, t)) = bind(*bp) else { continue };
            let inv = invert3(r);
            let d = [pos[0] - t[0], pos[1] - t[1], pos[2] - t[2]];
            weights.push((v, *bp, w, crate::prism::mul(d, &inv)));
            per_vertex[v as usize].push((*bp, w, inv));
        }
        let normals = sp
            .normal
            .iter()
            .enumerate()
            .map(|(k, n)| {
                let n = crate::prism::mul(*n, &rs);
                per_vertex[sp.source[k] as usize]
                    .iter()
                    .map(|(bp, w, inv)| (*bp, *w, crate::prism::mul(n, inv)))
                    .collect()
            })
            .collect();
        objects[si].skin = Some(Skin {
            object: ki,
            part,
            weights,
            normals,
        });
    }
}
