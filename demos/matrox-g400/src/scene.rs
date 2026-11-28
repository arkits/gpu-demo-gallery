//! The scene as si_Scene builds it (0x4510c0): models, materials, textures, lights and the
//! camera from the Softimage database, tied together by the .dsc relations, and animated
//! every frame (models 0x449f10, lights 0x448160, camera 0x447160).
use std::collections::HashMap;

use crate::Error;
use crate::data::Files;
use crate::dk::{self, Fcurve};
use crate::dsc;

// Model flags (si_Model +0x10c).
/// Not drawn: hidden in the scene, a spline, or the water (drawn by si_Water).
pub const HIDDEN: u32 = 1;
pub const WATER: u32 = 2;
/// Casts stencil shadows (bumpstone).
pub const SHADOW: u32 = 4;
/// Drawn in the water's reflection ("_ref").
pub const REFLECTED: u32 = 8;
/// Lit by the scene's point lights ("_rl", or every model but the fairy when
/// force_lighting is on, as in the shipped configuration).
pub const LIT: u32 = 0x10;
/// Drawn clipped by Direct3D ("_cp").
pub const CLIPPED: u32 = 0x40;

// Material flags (si_Material +0x10c).
pub const BUMP: u32 = 1;
pub const BLEND: u32 = 2;
pub const TWO_SIDED: u32 = 4;
pub const ADDITIVE: u32 = 8;

/// What a texture is made of, as si_Texture class (+0x110) picks the surface format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// TGA and IFF pictures: RGB 565 (format 3), index 0 / magenta clear.
    Picture,
    /// A .pic without blending: ARGB 1555 (format 5), magenta clear.
    Opaque,
    /// A .pic that blends: ARGB 4444 (format 6).
    Alpha,
    /// A bump map: V8U8 differences of a height picture.
    Bump,
}

pub struct Texture {
    pub name: String,
    pub class: Class,
    /// U and V multipliers: repeats times scale of the first texture with this picture.
    pub scale: [f32; 2],
    /// U and V offset curves (TXT_U_OFF, TXT_V_OFF) of that first texture.
    pub anim: [Option<Fcurve>; 2],
    pub image: crate::image::Image,
    /// For bump maps: (du, dv) signed bytes per texel.
    pub bump: Option<Vec<[i8; 2]>>,
}

impl Texture {
    pub fn animated(&self) -> bool {
        self.anim.iter().any(Option::is_some)
    }
}

pub struct Material {
    pub name: String,
    pub flags: u32,
    pub texture: Option<usize>,
    pub bump: Option<usize>,
    pub envmap: Option<usize>,
}

/// A deduplicated vertex of the builder (0x448b30): position, normal, uv, colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub p: [f32; 3],
    pub n: [f32; 3],
    pub uv: [f32; 2],
    pub color: u32,
}

/// A mesh as si_Mesh holds it: vertices, triangles grouped by material.
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    /// (material slot, triangle indices).
    pub groups: Vec<(usize, Vec<u16>)>,
    pub center: [f32; 3],
    pub radius: f32,
    pub corners: [[f32; 3]; 8],
    /// Some group's material blends: drawn sorted with the transparent ones.
    pub transparent: bool,
}

#[derive(Default)]
pub struct Anim {
    pub scale: [Option<Fcurve>; 3],
    pub rot: [Option<Fcurve>; 3],
    pub path: Option<Fcurve>,
    pub shape: Option<Fcurve>,
    pub pos: [Option<Fcurve>; 3],
}

pub struct Model {
    pub name: String,
    pub flags: u32,
    pub mesh: Option<Mesh>,
    pub shapes: Vec<Mesh>,
    pub spline: Option<Spline>,
    /// Material per slot of the mesh (si_Model +0x194).
    pub materials: Vec<usize>,
    pub children: Vec<usize>,
    pub trans: [f32; 3],
    /// Degrees, negated as the exe keeps them.
    pub rot: [f32; 3],
    pub scale: [f32; 3],
    pub anim: Anim,
    /// Rows then translation: local times parent (+0x144).
    pub world: [[f32; 3]; 4],
    /// Model whose spline this one follows (+0x1a4).
    pub path: Option<usize>,
    /// Texture whose offsets move this model's uvs (+0x1a0), and the offsets.
    pub uv_texture: Option<usize>,
    pub uv: [f32; 2],
    /// Depth added for sorting ("kuliss": 300).
    pub bias: f32,
    /// Light that bump-lights this model, and its planar basis (+0x1a8, +0x1ac).
    pub bump_light: Option<usize>,
    pub bump_basis: [[f32; 3]; 4],
    pub element: Option<usize>,
}

/// A spline with its arc-length table (si_Spline 0x4521d0): Bezier segments between keys,
/// each key with its previous and next handle.
pub struct Spline {
    pub keys: Vec<[[f32; 3]; 3]>,
    pub segments: u32,
    pub step: f32,
    pub length: f32,
    pub table: Vec<f32>,
}

impl Spline {
    fn new(s: &dk::Spline) -> Option<Self> {
        if s.points.is_empty() || s.kind != 1 {
            return None;
        }
        let n = s.points.len() as u32;
        let segments = if s.closed != 0 { n } else { n - 1 };
        let mut sp = Self {
            keys: s.points.iter().map(|p| [p.prev, p.p, p.next]).collect(),
            segments,
            step: 1.0e-4,
            length: 0.0,
            table: Vec::new(),
        };
        sp.length = sp.arc(0.0, 1.0);
        let parts = 256u32;
        let d = 1.0 / parts as f32;
        let mut sum = 0.0;
        for i in 0..parts {
            sum += sp.arc(i as f32 * d, (i + 1) as f32 * d);
            sp.table.push(sum);
        }
        if let Some(l) = sp.table.last_mut() {
            *l = sp.length;
        }
        Some(sp)
    }

    /// Length between two parameters, in steps of `step` (0x452390).
    fn arc(&self, from: f32, to: f32) -> f32 {
        let mut a = self.point(from);
        let mut sum = 0.0;
        let mut t = from + self.step;
        while t < to {
            let b = self.point(t);
            sum += ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
            a = b;
            t += self.step;
        }
        sum
    }

    /// The curve at parameter t in 0..1 (0x4524f0), z negated.
    pub fn point(&self, t: f32) -> [f32; 3] {
        let n = self.keys.len();
        let u = (t * self.segments as f32) % n as f32;
        let i = u.floor().max(0.0) as usize;
        let f = u - i as f32;
        let a = self.keys[i.min(n - 1)];
        let b = self.keys[(i + 1) % n];
        let g = 1.0 - f;
        let (w0, w1, w2, w3) = (g * g * g, f * g * g * 3.0, f * f * g * 3.0, f * f * f);
        let mut out = [0.0; 3];
        for c in 0..3 {
            out[c] = a[1][c] * w0 + a[2][c] * w1 + b[0][c] * w2 + b[1][c] * w3;
        }
        out[2] = -out[2];
        out
    }

    /// The point a fraction `t` of the length along (0x452450).
    pub fn along(&self, t: f32) -> [f32; 3] {
        let want = t * self.length;
        let d = 1.0 / self.table.len() as f32;
        let (i, prev) = if want <= self.table[0] {
            (0, 0.0)
        } else {
            let i = self
                .table
                .iter()
                .position(|&l| want <= l)
                .unwrap_or(self.table.len() - 1);
            (i, self.table[i - 1])
        };
        let a = i as f32 * d;
        let b = (i + 1) as f32 * d;
        self.point((want - prev) / (self.table[i] - prev) * (b - a) + a)
    }
}

pub struct Light {
    pub name: String,
    pub pos: [f32; 3],
    pub color: [f32; 3],
    pub inner: f32,
    pub outer: f32,
    pub inv_outer: f32,
    /// 1 bumpstone (stencil shadows), 2 fairy (flickers, lights the fairy area).
    pub flags: u32,
    pub anim_color: [Option<Fcurve>; 3],
    pub anim_pos: [Option<Fcurve>; 3],
    pub follow: Option<usize>,
    pub follow_name: Option<String>,
}

pub struct Camera {
    pub near: f32,
    pub far: f32,
    /// Horizontal, degrees.
    pub fov: f32,
    pub eye: [f32; 3],
    pub at: [f32; 3],
    pub pos_model: Option<usize>,
    pub int_model: Option<usize>,
    /// Rows: right, up, forward (0x447160), then the eye.
    pub basis: [[f32; 3]; 3],
}

#[derive(Debug, Clone)]
pub struct Config {
    pub fairy: [[f32; 3]; 3],
    pub fairy_radius: [f32; 3],
    pub force_lighting: bool,
    pub bumpmapping: bool,
    pub water_reflections: bool,
    pub stencil_shadows: bool,
    pub bump_water: bool,
    pub run_menu: bool,
    pub sound: bool,
}

impl Default for Config {
    fn default() -> Self {
        // The defaults of 0x443490.
        Self {
            fairy: [[0.0, 0.0, 0.4], [0.0, 0.0, 0.4], [0.0, 0.0, 1.2]],
            fairy_radius: [0.2, 1.5, 3.0],
            force_lighting: true,
            bumpmapping: true,
            water_reflections: true,
            stencil_shadows: true,
            bump_water: true,
            run_menu: true,
            sound: true,
        }
    }
}

impl Config {
    /// matrox.cfg as 0x443c60 reads it (the keys the show depends on).
    pub fn read(text: &str) -> Self {
        let mut c = Self::default();
        for line in text.lines() {
            let mut w = line.split_whitespace();
            let Some(key) = w.next() else { continue };
            let nums: Vec<f32> = w.filter_map(|x| x.parse().ok()).collect();
            let on = nums.first().is_some_and(|v| *v != 0.0);
            let three = |n: &[f32]| {
                [
                    n.first().copied().unwrap_or(0.0),
                    n.get(1).copied().unwrap_or(0.0),
                    n.get(2).copied().unwrap_or(0.0),
                ]
            };
            match key.to_ascii_lowercase().as_str() {
                "fairy_colour_r" => c.fairy[0] = three(&nums),
                "fairy_colour_g" => c.fairy[1] = three(&nums),
                "fairy_colour_b" => c.fairy[2] = three(&nums),
                "fairy_radius" => c.fairy_radius = three(&nums),
                "force_lighting" => c.force_lighting = on,
                "bumpmapping" => c.bumpmapping = on,
                "water_reflections" => c.water_reflections = on,
                "stencil_shadows" => c.stencil_shadows = on,
                "bump_water" => c.bump_water = on,
                "run_menu" => c.run_menu = on,
                "sound" => c.sound = on,
                _ => {}
            }
        }
        c
    }
}

pub struct Scene {
    pub models: Vec<Model>,
    /// Draw list order (DAT_0051d044): the reverse of creation.
    pub list: Vec<usize>,
    /// Roots, for the hierarchy update (this+0x78), newest first.
    pub roots: Vec<usize>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    pub lights: Vec<Light>,
    pub camera: Camera,
    pub water: Option<usize>,
    pub fairy: Option<usize>,
    pub expanimnull: Option<usize>,
    pub bumpstone: Option<usize>,
    pub bumpchest: Option<usize>,
    pub config: Config,
    /// Shape curves (model index -> MDL_SHAPE of its shape element).
    pub time: f32,
}

fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// Curves of an element of an animation by DK parameter kind.
fn curves(a: &dk::Animation, element: usize) -> HashMap<i16, Fcurve> {
    a.curves
        .iter()
        .filter(|(e, _)| *e == element)
        .map(|(_, c)| (c.kind, c.clone()))
        .collect()
}

struct Loader<'a> {
    files: &'a Files,
    scene: &'a mut Scene,
    texture_by_picture: HashMap<String, usize>,
    material_by_name: HashMap<String, usize>,
    /// Per material element name: texture records from relation 401.
    mtr_textures: HashMap<String, Vec<dk::Texture>>,
    texture_anim: HashMap<String, [Option<Fcurve>; 2]>,
}

impl Loader<'_> {
    fn picture(&self, name: &str) -> Result<(crate::image::Image, bool), Error> {
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
        let file = format!("{base}.pic");
        crate::image::pic(self.files.get(&file)?)
    }

    /// si_Texture for a material's texture (0x4487f0, 0x4528d0), shared by picture name.
    fn texture(&mut self, t: &dk::Texture, bump: bool) -> Result<usize, Error> {
        let pic = if bump {
            format!("{}_bump", t.picture)
        } else {
            t.picture.clone()
        };
        if let Some(&i) = self.texture_by_picture.get(&key(&pic)) {
            return Ok(i);
        }
        let (image, _) = self.picture(&pic)?;
        let (class, image, bumpmap) = if bump {
            let b = bump_map(&image);
            (Class::Bump, image, Some(b))
        } else if t.blend == 0.0 {
            (Class::Opaque, crate::image::key_magenta(image), None)
        } else {
            (Class::Alpha, image, None)
        };
        let anim = self
            .texture_anim
            .get(&key(&t.name))
            .cloned()
            .unwrap_or_default();
        let tex = Texture {
            name: pic.clone(),
            class,
            scale: [
                f32::from(t.repeat[0]) * t.scale[0],
                f32::from(t.repeat[1]) * t.scale[1],
            ],
            anim: if bump { Default::default() } else { anim },
            image,
            bump: bumpmap,
        };
        self.scene.textures.push(tex);
        let i = self.scene.textures.len() - 1;
        self.texture_by_picture.insert(key(&pic), i);
        Ok(i)
    }

    fn tga(&mut self, name: &str) -> Result<usize, Error> {
        if let Some(&i) = self.texture_by_picture.get(&key(name)) {
            return Ok(i);
        }
        let image = crate::image::read(name, self.files.get(name)?)?;
        self.scene.textures.push(Texture {
            name: name.into(),
            class: Class::Picture,
            scale: [1.0, 1.0],
            anim: Default::default(),
            image,
            bump: None,
        });
        let i = self.scene.textures.len() - 1;
        self.texture_by_picture.insert(key(name), i);
        Ok(i)
    }

    /// si_Material (0x448590); returns its index and whether it was new.
    fn material(
        &mut self,
        m: &dk::Material,
        element: Option<&str>,
    ) -> Result<(usize, bool), Error> {
        if let Some(&i) = self.material_by_name.get(&m.name) {
            return Ok((i, false));
        }
        let mut textures = m.textures.clone();
        if let Some(e) = element
            && let Some(t) = self.mtr_textures.get(&key(e))
        {
            textures.extend(t.iter().cloned());
        }
        let mut mat = Material {
            name: m.name.clone(),
            flags: 0,
            texture: None,
            bump: None,
            envmap: None,
        };
        if let Some(t) = textures.first() {
            let ti = self.texture(t, false)?;
            if self.scene.textures[ti].class == Class::Alpha {
                mat.flags |= BLEND;
            }
            mat.texture = Some(ti);
            if self.scene.config.bumpmapping && t.picture.contains("_bump") {
                if let Ok(b) = self.texture(t, true) {
                    mat.bump = Some(b);
                    mat.envmap = Some(self.tga("envmap3.tga")?);
                    mat.flags |= BUMP;
                }
            }
        }
        if m.name.contains("_d") {
            mat.flags |= TWO_SIDED;
        }
        if m.name.contains("_at") {
            mat.flags |= BLEND | TWO_SIDED | ADDITIVE;
        }
        self.scene.materials.push(mat);
        let i = self.scene.materials.len() - 1;
        self.material_by_name.insert(m.name.clone(), i);
        Ok((i, true))
    }
}

/// Bump differences of a height picture (0x4527a0, format 0xe V8U8): from the red
/// channel, du = (h - right) / 2, dv = (h - below) / 2, edges repeat.
pub fn bump_map_of(i: &crate::image::Image) -> Vec<[i8; 2]> {
    bump_map(i)
}

fn bump_map(i: &crate::image::Image) -> Vec<[i8; 2]> {
    let (w, h) = (i.width as usize, i.height as usize);
    let at = |x: usize, y: usize| i32::from(i.rgba[(y * w + x) * 4]);
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let c = at(x, y);
            let r = if x + 1 < w { at(x + 1, y) } else { c };
            let b = if y + 1 < h { at(x, y + 1) } else { c };
            out.push([((c - r) >> 1) as i8, ((c - b) >> 1) as i8]);
        }
    }
    out
}

/// The mesh builder (0x448b30): one vertex per distinct (position, normal, uv, colour),
/// triangle fans per polygon, grouped by material slot.
fn build_mesh(m: &dk::Mesh, materials: &[usize], scene: &Scene) -> Mesh {
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut lookup: HashMap<[u32; 9], u16> = HashMap::new();
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    if let Some(v) = m.vertices.first() {
        lo = [v[0], v[1], -v[2]];
        hi = lo;
    }
    let count = materials.len();
    let mut uv = [0.0f32; 2];
    let mut polys: Vec<(usize, Vec<u16>)> = Vec::new();
    for p in &m.polygons {
        let mut slot = p.material.max(0) as usize;
        if slot > count + 1 || slot >= count {
            slot = 0;
        }
        let mat = &scene.materials[materials[slot]];
        let mut idx = Vec::new();
        for nd in &p.nodes {
            let v = m
                .vertices
                .get((nd.word & 0xffff) as usize)
                .copied()
                .unwrap_or_default();
            let pos = [v[0], v[1], -v[2]];
            let n = [nd.normal[0], nd.normal[1], -nd.normal[2]];
            if let Some(t) = mat.texture {
                let s = scene.textures[t].scale;
                uv = [s[0] * nd.uv[0], -(s[1] * nd.uv[1])];
            }
            // Nibbles A R G B, RGB halved for MODULATE2X (texture_modulate 2): 0x448c54.
            let nib = |k: u32| (nd.word >> k) & 0xf;
            let f = 0.5f32;
            let c = |k: u32, scaled: bool| -> u32 {
                let v = nib(k) as f32 * if scaled { f } else { 1.0 } * 17.0;
                v as u32
            };
            let color =
                ((c(28, false) << 24) | (c(24, true) << 16) | (c(20, true) << 8) | c(16, true))
                    & !1;
            let vx = Vertex {
                p: pos,
                n,
                uv,
                color,
            };
            let k = [
                pos[0].to_bits(),
                pos[1].to_bits(),
                pos[2].to_bits(),
                n[0].to_bits(),
                n[1].to_bits(),
                n[2].to_bits(),
                uv[0].to_bits(),
                uv[1].to_bits(),
                color,
            ];
            // The exe searches from the last vertex back; the first match is the same.
            let i = *lookup.entry(k).or_insert_with(|| {
                vertices.push(vx);
                (vertices.len() - 1) as u16
            });
            for c in 0..3 {
                hi[c] = hi[c].max(pos[c]);
                lo[c] = lo[c].min(pos[c]);
            }
            idx.push(i);
        }
        polys.push((slot, idx));
    }
    let mut groups: Vec<(usize, Vec<u16>)> = (0..count.max(1)).map(|s| (s, Vec::new())).collect();
    for (slot, idx) in polys {
        for k in 2..idx.len() {
            groups[slot].1.extend([idx[0], idx[k - 1], idx[k]]);
        }
    }
    let center = [
        (lo[0] + hi[0]) * 0.5,
        (lo[1] + hi[1]) * 0.5,
        (lo[2] + hi[2]) * 0.5,
    ];
    let d = [hi[0] - center[0], hi[1] - center[1], hi[2] - center[2]];
    let radius = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let signs = [
        [1.0, 1.0, 1.0],
        [1.0, -1.0, 1.0],
        [-1.0, 1.0, 1.0],
        [-1.0, -1.0, 1.0],
        [1.0, 1.0, -1.0],
        [1.0, -1.0, -1.0],
        [-1.0, 1.0, -1.0],
        [-1.0, -1.0, -1.0],
    ];
    let corners = signs.map(|s| {
        [
            d[0] * s[0] + center[0],
            d[1] * s[1] + center[1],
            d[2] * s[2] + center[2],
        ]
    });
    let transparent = groups.iter().any(|(s, _)| {
        materials
            .get(*s)
            .is_some_and(|&m| scene.materials[m].flags & BLEND != 0)
    });
    Mesh {
        vertices,
        groups,
        center,
        radius,
        corners,
        transparent,
    }
}

impl Scene {
    pub fn load(files: &Files) -> Result<Self, Error> {
        let config = files
            .get("matrox.cfg")
            .map(|d| Config::read(&String::from_utf8_lossy(d)))
            .unwrap_or_default();
        let text = String::from_utf8_lossy(files.get("a.1-0.dsc")?).into_owned();
        let db = dsc::Scene::read(&text)?;
        let cam = dk::cam(files.get("matroxscens-cam_int1.1-0.cam")?)?;
        let mut scene = Scene {
            models: Vec::new(),
            list: Vec::new(),
            roots: Vec::new(),
            materials: Vec::new(),
            textures: Vec::new(),
            lights: Vec::new(),
            camera: Camera {
                near: cam.near,
                far: if cam.far > 32000.0 { 100.0 } else { cam.far },
                fov: cam.fov * 57.295_776,
                eye: [cam.position[0], cam.position[1], -cam.position[2]],
                at: [cam.interest[0], cam.interest[1], -cam.interest[2]],
                pos_model: None,
                int_model: None,
                basis: [[0.0; 3]; 3],
            },
            water: None,
            fairy: None,
            expanimnull: None,
            bumpstone: None,
            bumpchest: None,
            config,
            time: 0.0,
        };
        let elements = |c: &str| db.chapter(c).to_vec();
        let models_e = elements("MODELS");
        let anims_e = elements("ANIMATION");
        let mats_e = elements("MATERIALS");
        let tex_e = elements("TEXTURES2D");
        let shapes_e = elements("SHAPES");
        let lights_e = elements("LIGHTS");
        // Animations, by element index of the ANIMATION chapter.
        let anims: Vec<Option<dk::Animation>> = anims_e
            .iter()
            .map(|e| {
                files
                    .get(&format!("{}.ani", e.name))
                    .ok()
                    .and_then(|d| dk::ani(d).ok())
            })
            .collect();
        let anim_of = |from: &str, idx: usize| -> Option<&dk::Animation> {
            db.relation(from, "ANIMATION")
                .iter()
                .find(|r| r.0 == idx)
                .and_then(|r| anims.get(r.1)?.as_ref())
        };
        let mut loader = Loader {
            files,
            scene: &mut scene,
            texture_by_picture: HashMap::new(),
            material_by_name: HashMap::new(),
            mtr_textures: HashMap::new(),
            texture_anim: HashMap::new(),
        };
        // Texture offset animation (relation 15005), by texture name.
        for (ti, e) in tex_e.iter().enumerate() {
            if let Some(a) = anim_of("TEXTURES2D", ti) {
                let c = curves(a, 0);
                let t = dk::txt(files.get(&format!("{}.txt", e.name))?)?;
                loader
                    .texture_anim
                    .insert(key(&t.name), [c.get(&35).cloned(), c.get(&36).cloned()]);
            }
        }
        // Material files' textures (relation 401).
        for &(m, t, _) in db.relation("MATERIALS", "TEXTURES2D") {
            if let (Some(me), Some(te)) = (mats_e.get(m), tex_e.get(t)) {
                let tx = dk::txt(files.get(&format!("{}.txt", te.name))?)?;
                loader
                    .mtr_textures
                    .entry(key(&me.name))
                    .or_default()
                    .push(tx);
            }
        }
        // Model element index by "prefix-name", and display flags (ENVIRONMENT).
        let index: HashMap<String, usize> = models_e
            .iter()
            .enumerate()
            .map(|(i, e)| (key(dsc::unversioned(&e.name)), i))
            .collect();
        let hidden = hidden_models(&text);
        // Materials by relation 300 (model element -> material element), in order.
        let mut model_mats: HashMap<usize, Vec<usize>> = HashMap::new();
        for &(m, t, _) in db.relation("MODELS", "MATERIALS") {
            model_mats.entry(m).or_default().push(t);
        }
        let shape_of: HashMap<usize, usize> = db
            .relation("MODELS", "SHAPES")
            .iter()
            .map(|r| (r.0, r.1))
            .collect();
        // Roots in the order of the MODELS chapter.
        let mut created: Vec<usize> = Vec::new();
        for e in models_e.iter().filter(|e| e.root) {
            let Ok(d) = files.get(&format!("{}.hrc", e.name)) else {
                continue;
            };
            let root = dk::hrc(d)?;
            let prefix = e.name.split_once('-').map_or("", |p| p.0).to_string();
            let anim = files
                .get(&format!("{}.ani", e.name))
                .ok()
                .and_then(|d| dk::ani(d).ok());
            let ctx = Ctx {
                prefix: &prefix,
                index: &index,
                hidden: &hidden,
                model_mats: &model_mats,
                mats_e: &mats_e,
                shape_of: &shape_of,
                shapes_e: &shapes_e,
                anim: anim.as_ref(),
                db: &db,
                anims: &anims,
            };
            let r = loader.model(&root, &ctx, &mut created)?;
            loader.scene.roots.insert(0, r);
        }
        // DAT_0051d044: each model put first as it is made.
        scene.list = created.iter().rev().copied().collect();
        // Lights (only animated or tied ones; "light is static" otherwise).
        for (li, e) in lights_e.iter().enumerate() {
            let l = dk::lig(files.get(&format!("{}.lig", e.name))?)?;
            if e.name.contains("fog") || l.kind != 1 {
                continue;
            }
            let follow = db
                .relation("LIGHTS", "MODELS")
                .iter()
                .find(|r| r.0 == li && r.2 == 2111)
                .and_then(|r| models_e.get(r.1))
                .map(|m| key(dsc::unversioned(&m.name)));
            let a = anim_of("LIGHTS", li);
            if a.is_none() && follow.is_none() {
                continue;
            }
            let c = a.map(|a| curves(a, 0)).unwrap_or_default();
            let mut flags = 0;
            if l.name.contains("bumpstone") {
                flags |= 1;
            }
            if l.name.contains("fairy") {
                flags |= 2;
            }
            let light = Light {
                name: l.name.clone(),
                pos: [l.position[0], l.position[1], -l.position[2]],
                color: l.color,
                inner: l.falloff[0],
                outer: l.falloff[1],
                inv_outer: 1.0 / l.falloff[1],
                flags,
                anim_color: [
                    c.get(&22).cloned(),
                    c.get(&23).cloned(),
                    c.get(&24).cloned(),
                ],
                anim_pos: [
                    c.get(&148).cloned(),
                    c.get(&149).cloned(),
                    c.get(&150).cloned(),
                ],
                follow: None,
                follow_name: follow,
            };
            // The scene keeps lights newest first.
            scene.lights.insert(0, light);
        }
        let by_key: HashMap<String, usize> = scene
            .models
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                m.element
                    .map(|e| (key(dsc::unversioned(&models_e[e].name)), i))
            })
            .collect();
        for l in &mut scene.lights {
            l.follow = l.follow_name.as_ref().and_then(|n| by_key.get(n).copied());
        }
        for (i, l) in scene.lights.iter().enumerate() {
            if l.name.contains("bumpstone") {
                scene.bumpstone = Some(i);
            }
            if l.name.contains("bumpchest") {
                scene.bumpchest = Some(i);
            }
        }
        // Bump models take their light (0x4497e0).
        for m in &mut scene.models {
            if m.name.contains("bump") {
                if m.name.contains("bumpstone") {
                    m.bump_light = scene.bumpstone;
                    m.flags |= SHADOW;
                }
                if m.name.contains("bumpchest") {
                    m.bump_light = scene.bumpchest;
                }
                if let Some(mesh) = &m.mesh {
                    m.bump_basis = planar_basis(mesh);
                }
            }
        }
        // Camera position and interest models (relations 1111, 1116).
        for &(c, m, kind) in db.relation("CAMERAS", "MODELS") {
            if c != 0 {
                continue;
            }
            let model = models_e
                .get(m)
                .and_then(|e| by_key.get(&key(dsc::unversioned(&e.name))).copied());
            match kind {
                1111 => scene.camera.pos_model = model,
                1116 => scene.camera.int_model = model,
                _ => {}
            }
        }
        // Path relations (112): a model on a spline model.
        for &(m, s, kind) in db.relation("MODELS", "MODELS") {
            if kind != 112 {
                continue;
            }
            let a = models_e
                .get(m)
                .and_then(|e| by_key.get(&key(dsc::unversioned(&e.name))).copied());
            let b = models_e
                .get(s)
                .and_then(|e| by_key.get(&key(dsc::unversioned(&e.name))).copied());
            if let (Some(a), Some(b)) = (a, b)
                && scene.models[b].spline.is_some()
                && scene.models[a].anim.path.is_some()
            {
                scene.models[a].path = Some(b);
            }
        }
        Ok(scene)
    }
}

struct Ctx<'a> {
    prefix: &'a str,
    index: &'a HashMap<String, usize>,
    hidden: &'a std::collections::HashSet<usize>,
    model_mats: &'a HashMap<usize, Vec<usize>>,
    mats_e: &'a [dsc::Element],
    shape_of: &'a HashMap<usize, usize>,
    shapes_e: &'a [dsc::Element],
    anim: Option<&'a dk::Animation>,
    db: &'a dsc::Scene,
    anims: &'a [Option<dk::Animation>],
}

impl Loader<'_> {
    /// si_Model init (0x4497e0) for a model and, depth first, its children.
    fn model(
        &mut self,
        m: &dk::Model,
        ctx: &Ctx,
        created: &mut Vec<usize>,
    ) -> Result<usize, Error> {
        let element = ctx
            .index
            .get(&key(&format!("{}-{}", ctx.prefix, m.name)))
            .copied();
        // Materials: inline ones, then named ones by relation 300.
        let mut mats = Vec::new();
        let mut uv_texture = None;
        let mut add = |me: &mut Self, mat: &dk::Material, el: Option<&str>| -> Result<(), Error> {
            let (i, new) = me.material(mat, el)?;
            if new
                && let Some(t) = me.scene.materials[i].texture
                && me.scene.textures[t].animated()
            {
                uv_texture = Some(t);
            }
            mats.push(i);
            Ok(())
        };
        for mat in &m.materials {
            add(self, mat, None)?;
        }
        if let Some(e) = element
            && !m.material_names.is_empty()
            && let Some(list) = ctx.model_mats.get(&e)
        {
            for &mi in list {
                if let Some(me) = ctx.mats_e.get(mi) {
                    let mat = dk::mtr(self.files.get(&format!("{}.mtr", me.name))?)?;
                    add(self, &mat, Some(&me.name))?;
                }
            }
        }
        if mats.is_empty() {
            // The default material (DAT_004b9bf8).
            let d = dk::Material {
                name: String::new(),
                ..Default::default()
            };
            mats.push(self.material(&d, None)?.0);
        }
        let mut flags = 0;
        let mesh = m.mesh.as_ref().map(|me| build_mesh(me, &mats, self.scene));
        if let Some(me) = &mesh
            && me.transparent
        {
            // si_Mesh +8 bit 0: drawn with the transparent ones.
        }
        let spline = m.spline.as_ref().and_then(Spline::new);
        if m.spline.is_some() {
            flags |= HIDDEN;
        }
        if element.is_some_and(|e| ctx.hidden.contains(&e)) {
            flags |= HIDDEN;
        }
        let name = m.name.clone();
        if name.contains("_w") {
            flags |= WATER;
        }
        if name.contains("_ref") {
            flags |= REFLECTED;
        }
        if name.contains("_cp") {
            flags |= CLIPPED;
        }
        if name.contains("_rl") {
            flags |= LIT;
        }
        if self.scene.config.force_lighting && !name.contains("fairy") {
            flags |= LIT;
        }
        let bias = if name.contains("kuliss") { 300.0 } else { 0.0 };
        // Shapes: the shape element's keys and its MDL_SHAPE curve (relations 200, 15010).
        let mut shapes = Vec::new();
        let mut shape_curve = None;
        if let Some(e) = element
            && let Some(&s) = ctx.shape_of.get(&e)
            && let Some(se) = ctx.shapes_e.get(s)
        {
            let keys = dk::shp(self.files.get(&format!("{}.shp", se.name))?)?;
            shapes = keys
                .iter()
                .map(|k| build_mesh(k, &mats, self.scene))
                .collect();
            if let Some(r) = ctx
                .db
                .relation("SHAPES", "ANIMATION")
                .iter()
                .find(|r| r.0 == s)
                && let Some(Some(a)) = ctx.anims.get(r.1)
            {
                shape_curve = curves(a, 0).get(&8).cloned();
            }
        }
        // The model's curves in its root's .ani, by element name.
        let mut anim = Anim::default();
        if let Some(a) = ctx.anim
            && let Some(ei) = a.elements.iter().position(|(n, _)| {
                key(dsc::unversioned(n)) == key(&format!("{}-{}", ctx.prefix, m.name))
            })
        {
            let c = curves(a, ei);
            anim.scale = [c.get(&1).cloned(), c.get(&2).cloned(), c.get(&3).cloned()];
            anim.rot = [c.get(&4).cloned(), c.get(&5).cloned(), c.get(&6).cloned()];
            anim.path = c.get(&7).cloned();
            anim.pos = [
                c.get(&139).cloned(),
                c.get(&140).cloned(),
                c.get(&141).cloned(),
            ];
        }
        anim.shape = shape_curve;
        let model = Model {
            name,
            flags,
            mesh,
            shapes,
            spline,
            materials: mats,
            children: Vec::new(),
            trans: [m.translation[0], m.translation[1], -m.translation[2]],
            // si_Model treats the stored angle as radians (x 1/pi x -180), but DKit keeps the
            // file's degrees: static poses turn by -57.3 times their angle, as in the exe.
            rot: m.rotation.map(|r| r * 0.318_309_87 * -180.0),
            scale: m.scale,
            anim,
            world: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]],
            path: None,
            uv_texture,
            uv: [0.0; 2],
            bias,
            bump_light: None,
            bump_basis: [[0.0; 3]; 4],
            element,
        };
        self.scene.models.push(model);
        let me = self.scene.models.len() - 1;
        let mut children = Vec::new();
        for c in &m.children {
            children.push(self.model(c, ctx, created)?);
        }
        self.scene.models[me].children = children;
        if me_is(&self.scene.models[me].name, "fairy") {
            self.scene.fairy = Some(me);
        }
        if self.scene.models[me].name.contains("expanimnull") {
            self.scene.expanimnull = Some(me);
        }
        if self.scene.models[me].flags & WATER != 0 {
            self.scene.water = Some(me);
        }
        created.push(me);
        Ok(me)
    }
}

fn me_is(name: &str, part: &str) -> bool {
    name.contains(part)
}

/// Element indices of MODELS shown with "DISPLAY 0" in the ENVIRONMENT section.
fn hidden_models(text: &str) -> std::collections::HashSet<usize> {
    let mut out = std::collections::HashSet::new();
    let Some(env) = text.split("ENVIRONMENT").nth(1) else {
        return out;
    };
    let Some(models) = env.split("CHAPTER MODELS").nth(1) else {
        return out;
    };
    let models = models.split("EndOfCHAPTER").next().unwrap_or("");
    for entry in models.split(';') {
        let w: Vec<&str> = entry.split_whitespace().collect();
        if let (Some(i), Some(d)) = (w.first(), w.iter().position(|x| *x == "DISPLAY"))
            && w.get(d + 1) == Some(&"0")
            && let Ok(i) = i.parse()
        {
            out.insert(i);
        }
    }
    out
}

/// The bump models' tangent frame from their first triangle (0x4492a0).
fn planar_basis(m: &Mesh) -> [[f32; 3]; 4] {
    let v = |i: usize| m.vertices.get(i).map_or([0.0; 3], |v| v.p);
    let (p0, p1, p2) = (v(0), v(1), v(2));
    let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
    let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
    let n = [
        e2[1] * e1[2] - e2[2] * e1[1],
        e2[2] * e1[0] - e1[2] * e2[0],
        e1[1] * e2[0] - e2[1] * e1[0],
    ];
    let a = [
        n[1] * e1[2] - n[2] * e1[1],
        n[2] * e1[0] - e1[2] * n[0],
        e1[1] * n[0] - n[1] * e1[0],
    ];
    let b = [
        a[1] * n[2] - a[2] * n[1],
        a[2] * n[0] - n[2] * a[0],
        n[1] * a[0] - a[1] * n[0],
    ];
    let norm = |x: [f32; 3]| {
        let l = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        if l.to_bits() < 0x38d1_b718 {
            [0.0; 3]
        } else {
            [x[0] / l, x[1] / l, x[2] / l]
        }
    };
    [norm(a), norm(n), norm(b), p0]
}

/// Rotation rows of si_Model's update (0x449f10), angles in degrees, scale per row.
pub fn srt_rows(rot: [f32; 3], scale: [f32; 3]) -> [[f32; 3]; 3] {
    let d = 0.017_453_292_f32;
    let (sa, ca) = (rot[0] * d).sin_cos();
    let (sb, cb) = (rot[1] * d).sin_cos();
    let (sc, cc) = (rot[2] * d).sin_cos();
    [
        [
            scale[0] * cb * cc,
            (sa * sb * cc + ca * sc) * scale[0],
            (-ca * sb * cc + sa * sc) * scale[0],
        ],
        [
            -cb * sc * scale[1],
            (ca * cc - sa * sb * sc) * scale[1],
            (sa * cc + ca * sb * sc) * scale[1],
        ],
        [sb * scale[2], -sa * cb * scale[2], ca * cb * scale[2]],
    ]
}

impl Scene {
    /// Sets the animation time (DAT_0051d0a4) and updates models, lights and camera.
    pub fn update(&mut self, time: f32) {
        self.time = time;
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]];
        for r in self.roots.clone() {
            self.update_model(r, identity);
        }
        self.update_lights();
        self.update_camera();
    }

    fn update_model(&mut self, i: usize, parent: [[f32; 3]; 4]) {
        let t = self.time;
        let m = &mut self.models[i];
        for k in 0..3 {
            if let Some(c) = &m.anim.pos[k] {
                m.trans[k] = if k == 2 { -c.at(t) } else { c.at(t) };
            }
            if let Some(c) = &m.anim.rot[k] {
                m.rot[k] = -c.at(t);
            }
            if let Some(c) = &m.anim.scale[k] {
                m.scale[k] = c.at(t);
            }
        }
        if let (Some(s), Some(c)) = (m.path, &m.anim.path) {
            let pct = c.at(t) * 0.01;
            let sm = &self.models[s];
            if let Some(sp) = &sm.spline {
                let p = sp.along(pct);
                let w = sm.world;
                let m = &mut self.models[i];
                for k in 0..3 {
                    m.trans[k] = p[0] * w[0][k] + p[1] * w[1][k] + p[2] * w[2][k] + w[3][k];
                }
            }
        }
        let m = &mut self.models[i];
        let local = srt_rows(m.rot, m.scale);
        let mut w = [[0.0f32; 3]; 4];
        for r in 0..3 {
            for c in 0..3 {
                w[r][c] = local[r][0] * parent[0][c]
                    + local[r][1] * parent[1][c]
                    + local[r][2] * parent[2][c];
            }
        }
        for c in 0..3 {
            w[3][c] = m.trans[0] * parent[0][c]
                + m.trans[1] * parent[1][c]
                + m.trans[2] * parent[2][c]
                + parent[3][c];
        }
        m.world = w;
        if let Some(tx) = m.uv_texture {
            let tex = &self.textures[tx];
            let m = &mut self.models[i];
            if let Some(c) = &tex.anim[0] {
                m.uv[0] = c.at(t);
            }
            if let Some(c) = &tex.anim[1] {
                m.uv[1] = c.at(t);
            }
        }
        for c in self.models[i].children.clone() {
            self.update_model(c, w);
        }
    }

    fn update_lights(&mut self) {
        let t = self.time;
        let cfg = self.config.clone();
        for l in &mut self.lights {
            for k in 0..3 {
                if let Some(c) = &l.anim_pos[k] {
                    l.pos[k] = if k == 2 { -c.at(t) } else { c.at(t) };
                }
                if let Some(c) = &l.anim_color[k] {
                    l.color[k] = c.at(t);
                }
            }
            if let Some(f) = l.follow {
                l.pos = self.models[f].world[3];
            }
            if l.flags & 2 != 0 {
                // The fairy light flickers (0x448160).
                let r = cfg.fairy_radius;
                let o = ((r[1] * t).sin() * (r[0] * t).sin() * 0.5 + 1.0) * r[2] + 3.0;
                l.outer = o;
                l.inv_outer = 1.0 / o;
                for k in 0..3 {
                    let f = cfg.fairy[k];
                    l.color[k] = ((t * f[1]).sin() * (t * f[0]).sin() * 0.5 + 1.0) * f[2];
                }
            }
        }
    }

    fn update_camera(&mut self) {
        let c = &mut self.camera;
        if let Some(p) = c.pos_model {
            c.eye = self.models[p].world[3];
        }
        if let Some(p) = c.int_model {
            c.at = self.models[p].world[3];
        }
        let norm = |x: [f32; 3]| {
            let l = (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
            if l.to_bits() < 0x38d1_b718 {
                [0.0; 3]
            } else {
                [x[0] / l, x[1] / l, x[2] / l]
            }
        };
        let f = norm([c.at[0] - c.eye[0], c.at[1] - c.eye[1], c.at[2] - c.eye[2]]);
        let r = norm([f[2], 0.0, -f[0]]);
        let u = norm([
            r[2] * f[1] - f[2] * r[1],
            f[2] * r[0] - f[0] * r[2],
            f[0] * r[1] - f[1] * r[0],
        ]);
        c.basis = [r, u, f];
    }
}
