//! Clear Sailing (NVIDIA, 2004): `PirateShip.exe` as decompiled, frame by frame.
//! Addresses refer to that program; docs/ENGINE.md explains the parts.
use std::collections::BTreeMap;

use glam::{Mat4, Quat, Vec2, Vec3, Vec4};

use crate::Error;
use crate::data::Files;
use crate::gl::{self, Depth, Gl, Gpu, Sampling, State, Surface, Vertex};
use crate::image::Image;
use crate::nma;
use crate::nmb::{self, Node};
use crate::ocean::{self, Ocean, Rand};
use crate::particles::{Kind, Particles};
use crate::scene;
use crate::ship::{Ship, Tuning};
use crate::{splinters, spray};

pub const PARTS: &[(&str, usize, usize)] = &[];
pub const SOUNDS: &[&str] = &["ambient.wav", "soundtrack.wav"];
include!("files.rs");

const SHADER: &str = include_str!("../shaders/demo.wgsl");
pub const PROGRAMS: &[&str] = &[
    "ship",
    "glow",
    "sail",
    "white",
    "sky",
    "ocean",
    "chop",
    "rope",
    "smoke",
    "spray",
    "splinters",
    "blurx",
    "blury",
    "comp",
    "copy",
    "ui",
];
pub const BUTTONS: &[(&str, &str)] = &[
    ("F", "Under attack"),
    ("f", "Return fire"),
    ("u", "Menus"),
    (" ", "Pause"),
];

const SHIP: usize = 0;
const GLOW: usize = 1;
const SAIL: usize = 2;
const WHITE: usize = 3;
const SKY: usize = 4;
const OCEAN: usize = 5;
const CHOP: usize = 6;
const ROPE: usize = 7;
const SMOKE: usize = 8;
const SPRAY: usize = 9;
const SPLINTERS: usize = 10;
const BLURX: usize = 11;
const BLURY: usize = 12;
const COMP: usize = 13;
const COPY: usize = 14;
const UI: usize = 15;

type OceanSpec = (f32, f32, (f32, f32), usize, (usize, usize));

pub fn shader(_files: &Files) -> Result<String, Error> {
    Ok(SHADER.to_string())
}

/// One shape of `nvPrimaryRenderPass_group` (and its twin in `shadowPass_group`).
struct Shape {
    mesh: usize,
    /// The shape's transform relative to the ship's `RootNode`.
    local: Mat4,
    program: usize,
    two_sided: bool,
    color: usize,
    bump: usize,
    ambient: usize,
    sail: Option<Morph>,
    /// Drawn into `reflectionTex` (reflection.nma's list).
    reflected: bool,
}

/// A morphing mesh (`GeometryChannel`): absolute targets.
struct Morph {
    times: Vec<f32>,
    pos: Vec<Vec<Vec3>>,
    nor: Vec<Vec<Vec3>>,
    base: scene::MeshData,
}

/// A slider of `menu.nma`, its value overridden by `sliders.txt`.
struct Slider {
    name: String,
    value: f32,
}

/// An orbiting camera (`FUN_0044db50`).
#[derive(Clone, Copy, Debug)]
struct Orbit {
    target: Vec3,
    min_dist: f32,
    max_dist: f32,
    min_el: f32,
    max_el: f32,
    el: f32,
    az: f32,
    dist: f32,
    /// +0x34, +0x38: the spin a left drag leaves behind, radians a second.
    spin: Vec2,
    /// +0x3c: zoom and pan speed, twice the farthest distance (`FUN_0044dcf0`).
    speed: f32,
}

/// The viewer's mouse (`FUN_004504d0`): positions as fractions of the window.
#[derive(Default)]
struct Mouse {
    at: Vec2,
    /// Where the left, middle and right buttons went down (+0x18, +0x20, +0x28).
    press: [Vec2; 3],
    held: [bool; 3],
    /// +0xc: the last press went to a menu.
    menu: bool,
    /// Movement with the left button down since the last frame.
    dragged: Vec2,
}

impl Orbit {
    fn wrap(a: f32) -> f32 {
        let t = std::f32::consts::TAU;
        if (-t..t).contains(&a) {
            a
        } else {
            a - (a / t).trunc() * t
        }
    }
    fn settle(&mut self) {
        self.el = Self::wrap(self.el).clamp(self.min_el, self.max_el);
        self.az = Self::wrap(self.az);
        self.dist = self.dist.clamp(self.min_dist, self.max_dist);
    }
    fn orientation(&self) -> Quat {
        Quat::from_axis_angle(Vec3::Y, self.az) * Quat::from_axis_angle(Vec3::X, self.el)
    }
    fn eye(&self) -> Vec3 {
        self.target + self.orientation() * Vec3::new(0.0, 0.0, self.dist)
    }
    fn view(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.orientation(), self.eye()).inverse()
    }

    /// `FUN_0044dcf0`: limits, and the speed twice the farthest distance.
    fn limits(mut self, min_el: f32, max_el: f32, min_dist: f32, max_dist: f32) -> Self {
        (self.min_el, self.max_el, self.min_dist, self.max_dist) =
            (min_el, max_el, min_dist, max_dist);
        self.speed = max_dist + max_dist;
        self.settle();
        self
    }

    /// `FUN_0044dd20`: a left drag turns by π a window's width (and height).
    fn drag(&mut self, d: Vec2) {
        self.el += d.y * -std::f32::consts::PI;
        self.az += d.x * -std::f32::consts::PI;
        self.settle();
    }

    /// `FUN_0044de00`, once a frame: the spin goes on while the left button is up;
    /// the right button zooms and the middle one pans, as fast as the pointer is
    /// from where they went down.
    fn update(&mut self, mouse: &mut Mouse, dt: f32) {
        let dt = dt.max(0.01);
        if mouse.held[0] && !mouse.menu && mouse.dragged != Vec2::ZERO {
            self.spin = Vec2::new(mouse.dragged.y, mouse.dragged.x) * -std::f32::consts::PI / dt;
        }
        mouse.dragged = Vec2::ZERO;
        if (!mouse.held[0] || mouse.menu) && self.spin != Vec2::ZERO {
            self.el += dt * self.spin.x;
            self.az += dt * self.spin.y;
        }
        if !mouse.menu {
            if mouse.held[2] {
                self.dist += (mouse.at.y - mouse.press[2].y) * self.speed * dt;
            }
            if mouse.held[1] {
                let d = (mouse.at - mouse.press[1]) * self.speed * dt;
                self.target += self.orientation() * Vec3::new(-d.x, d.y, 0.0);
            }
        }
        self.settle();
    }
}

/// A sound or an effect due at a time (`DAT_005bce24`, `DAT_005bce30`).
struct Due {
    at: f64,
    ship: bool,
    sound: String,
}

/// A menu picture: position and size in screen fractions from the top left.
struct Icon {
    texture: usize,
    at: Vec2,
    size: Vec2,
}

pub struct Demo {
    hdr: bool,
    scene_size: (u32, u32),
    refl_size: (u32, u32),
    sliders: Vec<Slider>,
    shapes: Vec<Shape>,
    ropes: usize,
    rope_count: usize,
    root_static: Mat4,
    cannons: Vec<Mat4>,
    // Pictures.
    sky_bg: usize,
    sky_spec: usize,
    sky_diffuse: usize,
    turbulence: usize,
    noise: usize,
    froth: usize,
    smoke_atlas: usize,
    icons: Vec<Icon>,
    about_box: Icon,
    // Targets.
    shadow: usize,
    reflection: usize,
    chop: [usize; 2],
    scene: usize,
    blurx: usize,
    blury: usize,
    // Meshes.
    cube_mesh: usize,
    quad: usize,
    ocean_mesh: usize,
    // State.
    rand: Rand,
    ocean: Ocean,
    /// The Ocean node's numbers, to make the waves again.
    ocean_spec: OceanSpec,
    ship: Ship,
    camera: Orbit,
    light: Orbit,
    light_view: bool,
    /// `DAT_005bcd50`: the camera met the water once and rides it since.
    camera_pinned: bool,
    mouse: Mouse,
    /// The program's clock (`FUN_0043bc20`), seconds of real time.
    clock: f64,
    spray_lines: Vec<spray::Line>,
    splinters: Vec<(usize, splinters::Body, Vec<u32>)>,
    prev_view_proj: Mat4,
    smoke: Particles,
    spray: Particles,
    splash: Particles,
    debris: Particles,
    pending: Vec<Due>,
    far_cannon: usize,
    near_cannon: usize,
    ship_impact: usize,
    water_impact: usize,
    time_scale: f64,
    /// `DAT_005bcd58`: scaled time; `DAT_005bcd60`: since the last recentring.
    time: f64,
    sailed: f64,
    paused: bool,
    menus: bool,
    about: bool,
    actions_open: bool,
    frames: u64,
    first: bool,
    buttons: u8,
    cues: Vec<String>,
    tris: usize,
}

fn find<'a>(n: &'a Node, kind: &str, name: &str) -> Option<&'a Node> {
    if n.kind == kind && n.name == name {
        return Some(n);
    }
    for f in n.fields.values() {
        match f {
            nmb::Value::Node(m) => {
                if let Some(r) = find(m, kind, name) {
                    return Some(r);
                }
            }
            nmb::Value::Nodes(ms) => {
                for m in ms {
                    if let Some(r) = find(m, kind, name) {
                        return Some(r);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn base_name(name: &str) -> String {
    name.rsplit(['\\', '/'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase()
}

/// The bump maps hold signed bytes in file order (x, y, z): recentred on 128 so that
/// filtering and mipmaps average them as numbers. The shader undoes it.
fn signed_map(image: Image) -> Image {
    image.map(|[r, g, b, a]| {
        let s = |v: u8| (v as i8 as i16 + 128) as u8;
        [s(r), s(g), s(b), a]
    })
}

/// A vertical cross (`CubicCrossTexture`, cut by `FUN_0042ce80`). Rows are taken in
/// the file's order, `s` the face size: the strip of three at rows s..2s gives +X
/// (left), -Z (middle) and -X (right) as they are; the middle column's blocks at rows
/// 0..s, 2s..3s and 3s..4s give +Y, -Y and +Z turned half round. Faces in the order
/// +x -x +y -y +z -z.
fn cross(image: &Image) -> Result<[Image; 6], Error> {
    let s = image.width / 3;
    if image.height != s * 4 {
        return Err("cube cross is not 3 by 4".into());
    }
    let face = |at: &dyn Fn(u32, u32) -> (u32, u32)| {
        let mut rgba = Vec::with_capacity((s * s * 4) as usize);
        for i in 0..s {
            for j in 0..s {
                let (row, col) = at(i, j);
                let k = ((row * image.width + col) * 4) as usize;
                rgba.extend_from_slice(&image.rgba[k..k + 4]);
            }
        }
        Image {
            width: s,
            height: s,
            rgba,
        }
    };
    let turned = |block: u32| move |i: u32, j: u32| (block * s + s - 1 - i, 2 * s - 1 - j);
    let strip = |col: u32| move |i: u32, j: u32| (s + i, col * s + j);
    Ok([
        face(&strip(0)),
        face(&strip(2)),
        face(&turned(0)),
        face(&turned(2)),
        face(&turned(3)),
        face(&strip(1)),
    ])
}

/// A splinter's triangles at its particles.
fn splinter_vertices(body: &splinters::Body, idx: &[u32]) -> Vec<Vertex> {
    idx.iter()
        .map(|i| Vertex::new(body.pos[*i as usize].extend(1.0), [1.0; 4]))
        .collect()
}

/// OpenGL's window transform for textures: x, y to 0..1 with v down, z to 0..1.
fn window() -> Mat4 {
    Mat4::from_cols_array_2d(&[
        [0.5, 0.0, 0.0, 0.0],
        [0.0, -0.5, 0.0, 0.0],
        [0.0, 0.0, 0.5, 0.0],
        [0.5, 0.5, 0.5, 1.0],
    ])
}

/// A perspective camera of the viewer: `fieldOfView` is the vertical angle.
fn projection(fov: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let top = (fov * 0.5).tan() * near;
    let right = top * aspect;
    let _ = right;
    gl::perspective(fov.to_degrees(), aspect, near, far)
}

fn rows(s: &mut Surface, at: usize, m: Mat4) {
    for i in 0..4 {
        s.params[at + i] = m.row(i).to_array();
    }
}

/// wgpu's clip space from OpenGL's: z from -1..1 to 0..1.
fn clip(m: Mat4) -> Mat4 {
    gl::from_opengl(Mat4::IDENTITY) * m
}

impl Demo {
    pub fn new(gpu: &Gpu, gl: &mut Gl, files: &Files) -> Result<Self, Error> {
        // args.txt: window, full screen, HDR, scene and reflection target sizes.
        let args = std::str::from_utf8(files.get("args.txt")?)?;
        let lines: Vec<&str> = args
            .lines()
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect();
        let nums = |i: usize| -> Vec<u32> {
            lines.get(i).map_or(vec![], |l| {
                l.split_whitespace()
                    .filter_map(|w| w.parse().ok())
                    .collect()
            })
        };
        let hdr = lines.get(2).is_some_and(|l| l.contains("true"));
        let sz = |v: Vec<u32>, d: (u32, u32)| {
            (
                v.first().copied().unwrap_or(d.0),
                v.get(1).copied().unwrap_or(d.1),
            )
        };
        let scene_size = sz(nums(3), (1024, 512));
        let refl_size = sz(nums(4), (512, 256));

        // Sliders: menu.nma's, then sliders.txt's values (read at the end of FUN_00424580).
        let menu = nma::read_text(files.get("menu.nma")?)?;
        let mut sliders = Vec::new();
        fn walk(n: &nma::Node, out: &mut Vec<Slider>) {
            if n.kind == "Slider" {
                out.push(Slider {
                    name: n.name.clone(),
                    value: n.num("value", 0) as f32,
                });
            }
            for v in n.map().values() {
                if let nma::Value::Nodes(ns) = v {
                    for c in ns {
                        walk(c, out);
                    }
                }
            }
        }
        walk(&menu, &mut sliders);
        for line in std::str::from_utf8(files.get("sliders.txt")?)?.lines() {
            let mut w = line.split_whitespace();
            if let (Some(name), Some(Ok(v))) = (w.next(), w.next().map(str::parse::<f32>))
                && let Some(s) = sliders.iter_mut().find(|s| s.name == name)
            {
                s.value = v;
            }
        }

        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        let mut picture = |gl: &mut Gl, name: &str, s: Sampling, signed: bool| -> usize {
            let key = base_name(name);
            if let Some(id) = seen.get(&key) {
                return *id;
            }
            let id = files
                .image(&key)
                .ok()
                .map(|i| if signed { signed_map(i) } else { i })
                .map(|i| gl.texture(gpu, &i, s))
                .unwrap_or(gl::WHITE);
            seen.insert(key, id);
            id
        };

        // The ship (PS_03_19.nmb) and its sail morphs.
        let ship_file = nmb::read_binary(files.get("ps_03_19.nmb")?)?;
        let mut worlds = BTreeMap::new();
        scene::worlds(&ship_file, &mut worlds)?;
        let root_static = worlds.get("RootNode").copied().unwrap_or(Mat4::IDENTITY);
        let to_root = root_static.inverse();
        let mut meshes = BTreeMap::new();
        for m in ship_file.nodes("geometries") {
            if m.kind == "IndexedFaceSet" {
                meshes.insert(m.name.clone(), scene::mesh(m)?);
            }
        }
        let sail_file = nmb::read_binary(files.get("sail_animation.nmb")?)?;
        type Keys = (Vec<f32>, Vec<Vec<Vec3>>, Vec<Vec<Vec3>>);
        let mut morphs: BTreeMap<String, Keys> = BTreeMap::new();
        for a in sail_file.nodes("animations") {
            for c in a.nodes("channels") {
                if c.kind != "GeometryChannel" {
                    continue;
                }
                let mut entry = (vec![], vec![], vec![]);
                for k in c.nodes("keyframes") {
                    entry.0.push(k.float("time"));
                    let v3 = |n: Option<&Node>| -> Vec<Vec3> {
                        n.map_or(vec![], |n| {
                            n.floats("value")
                                .chunks_exact(3)
                                .map(|p| Vec3::new(p[0], p[1], p[2]))
                                .collect()
                        })
                    };
                    entry.1.push(v3(k.node("coord")));
                    entry.2.push(v3(k.node("normal")));
                }
                morphs.insert(c.text("target").to_owned(), entry);
            }
        }
        let reflection_scene = nma::read_text(files.get("reflection.nma")?)?;
        let reflected: Vec<String> = reflection_scene
            .nodes("renderPasses")
            .first()
            .map(|p| p.strs("shapes").iter().map(|s| s.to_string()).collect())
            .unwrap_or_default();
        let group =
            find(&ship_file, "Group", "nvPrimaryRenderPass_group").ok_or("no main group")?;
        let mut shapes = Vec::new();
        for shape in group.nodes("children") {
            let transform = shape.text("transform");
            let local = to_root * worlds.get(transform).copied().unwrap_or(Mat4::IDENTITY);
            let rs = shape
                .nodes("renderSettings")
                .first()
                .ok_or("shape without settings")?;
            let program = match rs.text("fragmentShader") {
                "sails_f" => SAIL,
                "blinnAmbientBumpCubemapShadowGlow_f" => GLOW,
                _ => SHIP,
            };
            let mut color = gl::WHITE;
            let mut bump = gl::WHITE;
            for p in rs.nodes("fragmentShaderParams") {
                let tex = p.text("texture");
                let file =
                    find(&ship_file, "2DTexture", tex).map(|t| t.text("filename").to_owned());
                match (p.text("paramName"), file) {
                    ("colorTex", Some(f)) => color = picture(gl, &f, gl::REPEAT, false),
                    ("bumpTex", Some(f)) => bump = picture(gl, &f, gl::REPEAT, true),
                    _ => {}
                }
            }
            // FUN_00420aa0: ../textures/ambient/<transform>_ambient.tga for every shape.
            let ambient = picture(
                gl,
                &format!("{}_ambient.tga", transform.to_ascii_lowercase()),
                gl::REPEAT,
                false,
            );
            for g in shape.texts("geometries") {
                let base = meshes.remove(g.as_str()).ok_or(format!("no mesh {g}"))?;
                let vertices = expand(&base, None);
                let mesh = gl.mesh(gpu, &vertices);
                let sail = morphs.remove(g).map(|(times, pos, nor)| Morph {
                    times,
                    pos,
                    nor,
                    base,
                });
                shapes.push(Shape {
                    mesh,
                    local,
                    program,
                    two_sided: rs.text("cullParams") == "_CullNoCull",
                    color,
                    bump,
                    ambient,
                    sail,
                    reflected: reflected.contains(&shape.name),
                });
            }
        }

        // Ropes (ropes.nma): line strips under the ship's RootNode.
        let ropes_nma = nma::read_text(files.get("ropes.nma")?)?;
        let mut rworlds = BTreeMap::new();
        scene::tworlds(&ropes_nma, &mut rworlds)?;
        let rope_root = rworlds
            .get("RootNode")
            .copied()
            .unwrap_or(Mat4::IDENTITY)
            .inverse();
        let mut rope_verts = Vec::new();
        fn shapes_of(n: &nma::Node, out: &mut Vec<nma::Node>) {
            if n.kind == "Shape" {
                out.push(n.clone());
            }
            for v in n.map().values() {
                if let nma::Value::Nodes(ns) = v {
                    for c in ns {
                        shapes_of(c, out);
                    }
                }
            }
        }
        let mut rope_shapes = Vec::new();
        for s in ropes_nma.nodes("shapes") {
            shapes_of(s, &mut rope_shapes);
        }
        for shape in &rope_shapes {
            let world = rope_root
                * rworlds
                    .get(shape.text("transform"))
                    .copied()
                    .unwrap_or(Mat4::IDENTITY);
            for g in shape.strs("geometries") {
                let Some(mesh) = ropes_nma.nodes("geometries").iter().find(|m| m.name == g) else {
                    continue;
                };
                let data = scene::tmesh(mesh)?;
                for w in data.idx.chunks_exact(2) {
                    for i in w {
                        let p = world.transform_point3(data.pos[*i as usize]);
                        rope_verts.push(Vertex::new(p.extend(1.0), [1.0; 4]));
                    }
                }
            }
        }
        let rope_count = rope_verts.len();
        let ropes = gl.mesh(gpu, &rope_verts);

        // Cannons: smoke.nma's pCube transforms, moved under the ship's Fbx_Root.
        let smoke_nma = nma::read_text(files.get("smoke.nma")?)?;
        let mut sworlds = BTreeMap::new();
        scene::tworlds(&smoke_nma, &mut sworlds)?;
        let cannons = (0..=40)
            .map(|i| {
                sworlds
                    .get(&format!("pCube{i}"))
                    .map(|m| {
                        let parent = sworlds
                            .get("SmokeFbx_Root")
                            .copied()
                            .unwrap_or(Mat4::IDENTITY);
                        parent.inverse() * *m
                    })
                    .unwrap_or(Mat4::IDENTITY)
            })
            .collect();

        // The hull's splinters (pirates.nma's Splinters, drawn with splinters.fp30),
        // made into cloths by FUN_0042a120.
        let pirates = nma::read_text(files.get("pirates.nma")?)?;
        let mut splinter_meshes = Vec::new();
        for g in pirates.nodes("geometries") {
            if g.name.starts_with("Splinters") {
                splinter_meshes.push(scene::tmesh(g)?);
            }
        }

        // Pictures of the ocean scene and the lighting crosses.
        let ocean_scene = nma::read_text(files.get("foamy_ocean.nma")?)?;
        let bg = ocean_scene
            .nodes("textures")
            .iter()
            .find(|t| t.name == "bgTex")
            .ok_or("no bgTex")?;
        let faces = ["xpos", "xneg", "ypos", "yneg", "zpos", "zneg"]
            .map(|f| files.image(&base_name(bg.text(f))));
        let faces: Vec<Image> = faces.into_iter().collect::<Result<_, _>>()?;
        let sky_bg = gl.cube(gpu, &faces.try_into().map_err(|_| "six faces")?);
        let sky_spec = gl.cube(
            gpu,
            &cross(&files.image("cloudy_sunset_vcross_spec100.tga")?)?,
        );
        let sky_diffuse = gl.cube(
            gpu,
            &cross(&files.image("cloudy_sunset_vcross_diffuse.tga")?)?,
        );
        let turbulence = picture(gl, "clouds.tga", gl::REPEAT, false);
        let noise = picture(
            gl,
            "clouds_norm.tga",
            Sampling {
                linear: true,
                ..gl::REPEAT
            },
            false,
        );
        let froth = picture(gl, "froth3.tga", gl::CLAMP, false);
        // smoke.vol: the 128 slices of a 3D picture, laid 16 across.
        let vol = std::str::from_utf8(files.get("smoke.vol")?)?;
        let slices: Vec<&str> = vol.split_whitespace().collect();
        let first = files.image(&base_name(slices.first().ok_or("empty smoke.vol")?))?;
        let (w, h) = (first.width, first.height);
        let mut atlas = Image {
            width: w * 16,
            height: h * 8,
            rgba: vec![0; (w * 16 * h * 8 * 4) as usize],
        };
        for (k, s) in slices.iter().enumerate().take(128) {
            let img = files.image(&base_name(s))?;
            let (ox, oy) = ((k as u32 % 16) * w, (k as u32 / 16) * h);
            for y in 0..h {
                for x in 0..w {
                    let src = ((y * w + x) * 4) as usize;
                    let dst = (((oy + y) * atlas.width + ox + x) * 4) as usize;
                    atlas.rgba[dst..dst + 4].copy_from_slice(&img.rgba[src..src + 4]);
                }
            }
        }
        let smoke_atlas = gl.texture(
            gpu,
            &atlas,
            Sampling {
                mips: false,
                ..gl::CLAMP
            },
        );

        // Menus (menu.nma): main_menu's icons and buttons.
        let mut icons = Vec::new();
        let mut about_box = None;
        let tex_of = |name: &str| -> String {
            menu.nodes("textures")
                .iter()
                .find(|t| t.name == name)
                .map(|t| t.text("filename").to_owned())
                .unwrap_or_default()
        };
        let mut items = Vec::new();
        fn items_of(n: &nma::Node, out: &mut Vec<nma::Node>) {
            if matches!(n.kind.as_str(), "Icon" | "OnOffButton" | "DropDownMenu") {
                out.push(n.clone());
            }
            if n.name == "dev_menu" || n.kind == "DropDownMenu" {
                return;
            }
            for v in n.map().values() {
                if let nma::Value::Nodes(ns) = v {
                    for c in ns {
                        items_of(c, out);
                    }
                }
            }
        }
        items_of(&menu, &mut items);
        for it in &items {
            let image = match it.kind.as_str() {
                "Icon" => it.text("image").to_owned(),
                _ => it.text("buttonImage").to_owned(),
            };
            let (at, size) = match it.kind.as_str() {
                "DropDownMenu" => ("openPosition", "openSize"),
                _ => ("position", "size"),
            };
            let icon = Icon {
                texture: picture(gl, &tex_of(&image), gl::CLAMP, false),
                at: Vec2::new(it.num(at, 0) as f32, it.num(at, 1) as f32),
                size: Vec2::new(it.num(size, 0) as f32, it.num(size, 1) as f32),
            };
            if it.name == "about_box" {
                about_box = Some(icon);
            } else {
                icons.push(icon);
            }
        }
        let quit = Icon {
            texture: picture(gl, &tex_of("quit_texture"), gl::CLAMP, false),
            at: Vec2::new(0.01, 0.86),
            size: Vec2::new(0.09, 0.06),
        };
        icons.push(quit);

        // Targets: the shadow map (spotLightShape1's 1024 square), reflection, chop,
        // scene and the HDR chain (FUN_00421ea0).
        let shadow = gl.target_samples(
            gpu,
            (1024, 1024),
            Sampling {
                linear: false,
                ..gl::CLAMP
            },
            1,
        );
        let reflection = gl.target_samples(gpu, refl_size, gl::CLAMP, 1);
        let chop = [0, 1].map(|_| gl.target_samples(gpu, (256, 256), gl::CLAMP, 1));
        let scene = gl.target_samples(gpu, scene_size, gl::CLAMP, 4);
        let blurx = gl.target_samples(gpu, (scene_size.0 / 2, scene_size.1 / 2), gl::CLAMP, 1);
        let blury = gl.target_samples(gpu, (scene_size.0 / 4, scene_size.1 / 4), gl::CLAMP, 1);

        // Background cube: corners carry their own direction.
        let mut cube_verts = Vec::new();
        let corner = |i: u32| {
            Vec3::new(
                if i & 1 == 0 { -1.0 } else { 1.0 },
                if i & 2 == 0 { -1.0 } else { 1.0 },
                if i & 4 == 0 { -1.0 } else { 1.0 },
            )
        };
        for f in [
            [0, 1, 3, 2],
            [4, 6, 7, 5],
            [0, 4, 5, 1],
            [2, 3, 7, 6],
            [0, 2, 6, 4],
            [1, 5, 7, 3],
        ] {
            for k in [0, 1, 2, 0, 2, 3] {
                // [I: the background's texture coordinate is minus its corner, so that
                // _texcube.fp30's own minus looks along the view]
                let p = corner(f[k]) * 100.0;
                cube_verts
                    .push(Vertex::new(p.extend(1.0), [1.0; 4]).uvw(0, (-p).extend(0.0).to_array()));
            }
        }
        let cube_mesh = gl.mesh(gpu, &cube_verts);
        let quad_verts: Vec<Vertex> = [
            (0.0, 0.0),
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
        ]
        .iter()
        .map(|&(x, y)| Vertex::new(Vec4::new(0.0, 0.0, 0.0, 1.0), [x, y, 0.0, 1.0]))
        .collect();
        let quad = gl.mesh(gpu, &quad_verts);
        // The ocean grid: rows of triangle pairs, as FUN_0040dbf0's strips with restarts.
        let (gw, gh) = {
            let o = ocean_scene
                .nodes("geometries")
                .iter()
                .find(|g| g.kind == "Ocean")
                .ok_or("no ocean")?;
            (
                o.num("tesselation", 0) as usize,
                o.num("tesselation", 1) as usize,
            )
        };
        let mut idx = Vec::with_capacity((gw - 1) * (gh - 1) * 6);
        for r in 0..gh - 1 {
            for c in 0..gw - 1 {
                let a = (r * gw + c) as u32;
                let (b, d) = (a + 1, a + gw as u32);
                idx.extend([d, a, d + 1, d + 1, a, b]);
            }
        }
        let ocean_mesh =
            gl.indexed_mesh(gpu, &vec![Vertex::new(Vec4::ZERO, [0.0; 4]); gw * gh], &idx);

        // The ocean (foamy_ocean.nma's Ocean): random waves from the clock, as srand(GetTickCount()).
        let o = ocean_scene
            .nodes("geometries")
            .iter()
            .find(|g| g.kind == "Ocean")
            .ok_or("no ocean")?;
        let seed = std::env::var("CLEAR_SAILING_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or_else(seed);
        let mut rand = Rand::new(seed);
        let ocean_spec = (
            o.num("amplitude", 0) as f32,
            o.num("displacement", 0) as f32,
            (
                o.num("minWavelength", 0) as f32,
                o.num("maxWavelength", 0) as f32,
            ),
            o.num("wavenum", 0) as usize,
            (
                o.num("tesselation", 0) as usize,
                o.num("tesselation", 1) as usize,
            ),
        );
        let (a, d, r, n, t) = ocean_spec;
        let ocean = Ocean::new(&mut rand, a, d, r, n, t);
        let splinters = splinter_meshes
            .iter()
            .map(|data| {
                let body = splinters::Body::new(&data.pos, &data.idx, &mut rand);
                let verts = splinter_vertices(&body, &data.idx);
                (gl.mesh(gpu, &verts), body, data.idx.clone())
            })
            .collect();
        let particle = |name: &str, kind: Kind| -> Particles {
            let n = [&ocean_scene, &smoke_nma]
                .iter()
                .flat_map(|s| s.nodes("geometries").iter())
                .find(|g| g.name == name);
            let max = n.map_or(1000, |n| n.num("maxParticles", 0) as usize);
            let force = n.map_or(Vec3::ZERO, |n| {
                Vec3::new(
                    n.num("force", 0) as f32,
                    n.num("force", 1) as f32,
                    n.num("force", 2) as f32,
                )
            });
            Particles::new(kind, max, force)
        };
        let mut demo = Self {
            hdr,
            scene_size,
            refl_size,
            sliders,
            shapes,
            ropes,
            rope_count,
            root_static,
            cannons,
            splinters,
            sky_bg,
            sky_spec,
            sky_diffuse,
            turbulence,
            noise,
            froth,
            smoke_atlas,
            icons,
            about_box: about_box.ok_or("no about box")?,
            shadow,
            reflection,
            chop,
            scene,
            blurx,
            blury,
            cube_mesh,
            quad,
            ocean_mesh,
            rand,
            ocean,
            ocean_spec,
            ship: Ship::default(),
            // FUN_00424580: the viewer's camera and the light's.
            camera: Orbit {
                target: Vec3::new(0.0, 100.0, -200.0),
                min_dist: 0.0,
                max_dist: 1e9,
                min_el: -std::f32::consts::FRAC_PI_2,
                max_el: std::f32::consts::FRAC_PI_2,
                el: -0.05,
                az: -2.984_513,
                dist: 2000.0,
                spin: Vec2::ZERO,
                speed: 2000.0,
            }
            .limits(
                -std::f32::consts::FRAC_PI_4,
                std::f32::consts::FRAC_PI_4,
                100.0,
                10000.0,
            ),
            light: Orbit {
                target: Vec3::ZERO,
                min_dist: 0.0,
                max_dist: 1e9,
                min_el: -std::f32::consts::FRAC_PI_2,
                max_el: std::f32::consts::FRAC_PI_2,
                el: -0.1,
                az: 0.3,
                dist: 5000.0,
                spin: Vec2::ZERO,
                speed: 2000.0,
            }
            .limits(-std::f32::consts::FRAC_PI_6, 0.0, 5000.0, 5000.0),
            light_view: false,
            camera_pinned: false,
            mouse: Mouse::default(),
            clock: 0.0,
            spray_lines: spray::lines(),
            prev_view_proj: Mat4::IDENTITY,
            smoke: particle("smoke", Kind::Smoke),
            spray: particle("spray", Kind::Spray),
            splash: particle("splash", Kind::Splash),
            debris: particle("debris", Kind::Debris),
            pending: Vec::new(),
            far_cannon: 0,
            near_cannon: 0,
            ship_impact: 0,
            water_impact: 0,
            time_scale: 4.0,
            time: 0.0,
            sailed: 0.0,
            paused: false,
            menus: true,
            about: false,
            actions_open: false,
            frames: 0,
            first: true,
            buttons: 0,
            cues: vec!["ambient*".into(), "soundtrack*".into()],
            tris: 0,
        };
        demo.apply_sliders();
        // The ship starts resting on the water (FUN_00424580 after FUN_00426d60).
        demo.ship.pos.y =
            demo.ocean.height_at(demo.ship.com.x, demo.ship.com.z) + demo.ship.depth - 10.0;
        demo.camera.settle();
        demo.light.settle();
        Ok(demo)
    }

    fn slider(&self, name: &str) -> f32 {
        self.sliders
            .iter()
            .find(|s| s.name == name)
            .map_or(0.0, |s| s.value)
    }

    /// The sliders' callbacks (FUN_00423830's table).
    fn apply_sliders(&mut self) {
        let v: BTreeMap<String, f32> = self
            .sliders
            .iter()
            .map(|s| (s.name.clone(), s.value))
            .collect();
        let s = |n: &str| v.get(n).copied().unwrap_or(0.0);
        self.ocean.amplitude = s("amplitude_slider");
        self.ocean.displacement = s("displacement_slider") * 4.0;
        self.ocean.foaminess = s("foaminess_slider");
        let t = 4.0 * s("time_slider") as f64;
        self.time_scale = self.time_scale.signum() * t * t;
        if self.time_scale == 0.0 {
            self.time_scale = t * t;
        }
        let tuning = Tuning {
            universe_scale: s("universe_scale_slider"),
            water_dampening: s("water_dampening_slider"),
            com_y: s("center_of_mass_y_slider"),
            com_z: s("center_of_mass_z_slider"),
            depth: s("depth_slider"),
            mass: s("mass_slider"),
            rot_damp: s("RotDamp_slider"),
        };
        self.ship.tune(&tuning);
        self.smoke.tune_smoke(
            s("smoke_speed_slider") * 1000.0,
            s("smoke_damping_slider") * 10.0,
            s("smoke_forward_damping_slider") * 10.0,
            s("smoke_spread_slider") * 100.0,
            s("smoke_noise_slider") * 10.0,
            s("smoke_wind_slider") * 10.0,
            s("smoke_age_slider") * 100.0,
        );
    }

    fn fog_near_far(&self) -> [f32; 4] {
        [
            1.0 - (-10.0 * self.slider("fog_near")).exp(),
            1.0 + (-10.0 * self.slider("fog_far")).exp(),
            0.0,
            0.0,
        ]
    }

    fn water_fog(&self) -> [f32; 4] {
        let s = |n| self.slider(n);
        [
            s("water_fog_red"),
            s("water_fog_green"),
            s("water_fog_blue"),
            s("water_fog_amount"),
        ]
    }

    fn lighting(&self, sails: bool) -> [f32; 4] {
        let s = |n: &str| {
            let v = self.slider(n);
            v * v
        };
        let p = if sails { "sails" } else { "" };
        let name = |b: &str| {
            if sails {
                format!("{p}{}{}", b[..1].to_uppercase(), &b[1..])
            } else {
                b.to_string()
            }
        };
        [
            s(&name("sunLight")) * 6.0,
            s(&name("cubemapLight")) * 4.0,
            s(&name("waterLight")) * 4.0,
            s(&name("ambientLight")) * 8.0,
        ]
    }

    /// The ship's RootNode: translation, rotation (yxz) about the center of mass.
    fn ship_matrix(&self) -> Mat4 {
        let s = &self.ship;
        let r = Mat4::from_rotation_z(s.angle.z)
            * Mat4::from_rotation_x(s.angle.x)
            * Mat4::from_rotation_y(s.angle.y);
        Mat4::from_translation(s.pos + s.com)
            * r
            * Mat4::from_translation(-s.com)
            * self.root_static
    }

    pub fn step(&mut self, dt: f64) {
        // FUN_00422e00
        let dt = if self.first { 0.1 } else { dt };
        self.first = false;
        self.frames += 1;
        self.clock += dt;
        if self.paused {
            self.manipulate(dt as f32);
            return;
        }
        self.apply_sliders();
        let sdt = self.time_scale * dt;
        self.time += sdt;
        self.sailed += sdt;
        let mut dz = (sdt * 30.0) as f32;
        if self.sailed > 100.0 {
            let back = Vec3::new(0.0, 0.0, -(self.sailed * 30.0) as f32);
            self.ocean.reset(-(self.sailed as f32), back);
            for p in [
                &mut self.smoke,
                &mut self.spray,
                &mut self.splash,
                &mut self.debris,
            ] {
                p.shift(back);
            }
            for l in &mut self.spray_lines {
                l.shift(back);
            }
            dz = ((sdt - self.sailed) * 30.0) as f32;
            self.sailed = 0.0;
        }
        self.ocean.time = self.sailed;
        let ship_z = (self.sailed * 30.0) as f32;
        // FUN_00417670: the camera keeps up with the ship and stays above the water.
        self.camera.target.z += dz;
        self.camera.settle();
        let eye = self.camera.eye();
        let h = self.ocean.height_at(eye.x, eye.z) + 20.0;
        if self.camera_pinned || eye.y < h {
            self.camera_pinned = true;
            self.camera.spin.x = 0.0;
            let d = eye - self.camera.target;
            let up = self.camera.target.y - h;
            let flat = Vec2::new(d.x, d.z).length();
            self.camera.el = up.atan2(flat);
            self.camera.dist = (up * up + flat * flat).sqrt();
            self.camera.settle();
        }
        // FUN_0041a1a0: the ship, then the light follows it.
        self.ship.step(&self.ocean, ship_z, dt as f32);
        self.light.target = self.ship.pos + Vec3::new(0.0, 250.0, -200.0);
        self.light.settle();
        // FUN_0041a1a0's spray lines.
        self.emit_spray(dt as f32);
        // FUN_0041f960, FUN_004180b0, FUN_00418260: sounds and hits.
        self.events();
        // FUN_004297c0, FUN_00429850: splinters in flight.
        for (_, body, _) in &mut self.splinters {
            if body.active {
                body.step(dt as f32);
                body.settle();
            }
        }
        // The viewer's turn (its update after FUN_00417670): the mouse.
        self.manipulate(dt as f32);
        // The particle systems (FUN_004105b0), on the scaled clock.
        let sdt = sdt as f32;
        for p in [
            &mut self.smoke,
            &mut self.spray,
            &mut self.splash,
            &mut self.debris,
        ] {
            p.update(sdt, &mut self.rand);
        }
    }

    /// The active camera's manipulator (`FUN_00450070` picks it, `L` swaps them).
    fn manipulate(&mut self, dt: f32) {
        let orbit = if self.light_view {
            &mut self.light
        } else {
            &mut self.camera
        };
        orbit.update(&mut self.mouse, dt);
    }

    /// FUN_0041f960, FUN_004180b0, FUN_00418260: impacts whose time has come.
    fn events(&mut self) {
        let now = self.time;
        let due: Vec<Due> = {
            let (ready, wait): (Vec<Due>, Vec<Due>) =
                self.pending.drain(..).partition(|d| d.at <= now);
            self.pending = wait;
            ready
        };
        for d in due {
            self.cues.push(d.sound);
            if d.ship {
                self.ship_hit();
            } else {
                self.water_hit();
            }
        }
    }

    /// FUN_004180b0: a ball lands in the water beside the ship.
    fn water_hit(&mut self) {
        let z0 = self.ship.pos.z - 1000.0;
        let dz = self.rand.next() as f32 * 0.048_829_615;
        let mut x = self.rand.next() as f32 * 0.030_518_51;
        if dz > 300.0 && dz < 1300.0 && x > 350.0 {
            x = self.rand.next() as f32 * 0.010_681_478;
        }
        let (x, z) = (x - 500.0, dz + z0);
        let y = self.ocean.height_at(x, z);
        self.splash
            .emit(Vec3::new(x, y, z), Vec3::new(0.0, 100.0, 0.0), 20.0, 1000.0);
    }

    /// FUN_00418260: a ball hits the hull: debris from a random point of its side.
    fn ship_hit(&mut self) {
        let m = self.ship_matrix();
        let a = m.transform_point3(Vec3::new(-50.0, 15.0, -100.0));
        let b = m.transform_point3(Vec3::new(50.0, 15.0, -100.0));
        // Both far corners are (-60, 30, -370) in the program.
        let c = m.transform_point3(Vec3::new(-60.0, 30.0, -370.0));
        let d = c;
        let u = self.rand.unit();
        let p0 = a + (b - a) * u;
        let p1 = c + (d - c) * u;
        let v = self.rand.unit();
        let p = p0 + (p1 - p0) * v;
        self.debris.emit(p, Vec3::new(0.0, 10.0, 0.0), 25.0, 1000.0);
        // FUN_00429760: the first splinter at rest is blown out from there.
        if let Some(i) = self.splinters.iter().position(|(_, b, _)| !b.active) {
            self.splinters[i].1.hit(p, &mut self.rand);
        }
    }

    /// The ship's spray (FUN_0041a1a0, FUN_004166e0): each waterline line emits where
    /// the water crosses it.
    fn emit_spray(&mut self, dt: f32) {
        let m = self.ship_matrix();
        spray::wander(&mut self.spray_lines, self.clock as f32);
        for l in &mut self.spray_lines {
            if let Some(e) = l.update(&m, &self.ocean, dt) {
                self.spray
                    .emit_line(e.pos, e.vel, 0.0, e.rate, e.dir, e.prev_pos, e.prev_vel);
            }
        }
    }

    /// FUN_0041fec0: a cannon fires (`ReturnFireCB` picks pCube 10 to 22).
    fn fire(&mut self, index: usize) {
        let m = self.ship_matrix() * self.cannons.get(index).copied().unwrap_or(Mat4::IDENTITY);
        let p = m.transform_point3(Vec3::ZERO);
        let side = if p.x <= 0.0 { -1.0 } else { 1.0 };
        self.ship.spin.z += (p.y - self.ship.com.y) * side * 0.0005;
        let speed = self.slider("smoke_speed_slider") * 1000.0;
        let spread = self.slider("smoke_spread_slider") * 100.0;
        self.smoke
            .emit(p, Vec3::new(side * speed, 0.0, 0.0), spread, 100.0);
        self.cues.push(format!("near_cannon{}", self.near_cannon));
        self.near_cannon = (self.near_cannon + 1) % 4;
    }

    /// FUN_004201d0 (`UnderAttackCB`): a far cannon, and a ball due in three seconds.
    fn under_attack(&mut self) {
        self.far_cannon = (self.far_cannon + 1) % 4;
        self.cues.push(format!("far_cannon{}", self.far_cannon));
        self.rand.next();
        let hit = self.rand.unit() >= 0.5;
        if hit {
            self.ship_impact = (self.ship_impact + 1) % 7;
        }
        let sound = match hit {
            true => format!("ship_impact{}", self.ship_impact),
            false => {
                self.water_impact = (self.water_impact + 1) % 4;
                format!("water_impact{}", self.water_impact)
            }
        };
        // FUN_0041c940 queues the impact three seconds of demo time later; FUN_0041f960
        // plays it and the effect when the time comes.
        self.pending.push(Due {
            at: self.time + 3.0,
            ship: hit,
            sound,
        });
    }

    fn return_fire(&mut self) {
        let i = (self.rand.next() % 13 + 10) as usize;
        self.fire(i);
    }

    /// Turns the viewer's camera, for checking frames from other sides.
    pub fn orbit(&mut self, az: f32, el: f32, dist: f32) {
        self.camera.az = az;
        self.camera.el = el;
        self.camera.dist = dist;
        self.camera.settle();
    }

    /// Goes to `seconds` after the start, with the keys pressed first.
    pub fn freeze(&mut self, seconds: f64, keys: &str) {
        // Frames for checking are the same everywhere: the waves of seed 1.
        if std::env::var("CLEAR_SAILING_SEED").is_err() {
            self.rand = Rand::new(1);
            let (a, d, r, n, t) = self.ocean_spec;
            self.ocean = Ocean::new(&mut self.rand, a, d, r, n, t);
            self.ship = Ship::default();
            self.apply_sliders();
            self.ship.pos.y =
                self.ocean.height_at(self.ship.com.x, self.ship.com.z) + self.ship.depth - 10.0;
        }
        for c in keys.chars() {
            self.key(&c.to_string(), true);
        }
        let mut t = 0.0;
        while t < seconds {
            self.step(1.0 / 30.0);
            t += 1.0 / 30.0;
        }
    }

    /// FUN_004204d0's keys.
    pub fn key(&mut self, key: &str, down: bool) -> bool {
        let known = matches!(
            key,
            " " | "f"
                | "F"
                | "u"
                | "a"
                | "A"
                | "c"
                | "C"
                | "d"
                | "D"
                | "*"
                | "8"
                | "/"
                | "?"
                | "-"
                | "_"
                | "l"
                | "L"
                | "h"
                | "Escape"
        );
        if !down {
            return known;
        }
        let bump = |s: &mut Vec<Slider>, n: &str, f: &dyn Fn(f32) -> f32| {
            if let Some(s) = s.iter_mut().find(|s| s.name == n) {
                s.value = f(s.value).clamp(0.0, 1.0);
            }
        };
        match key {
            " " => self.paused = !self.paused,
            "f" => self.return_fire(),
            "F" => self.under_attack(),
            "u" => self.menus = !self.menus,
            "h" => self.hdr = !self.hdr,
            "a" => bump(&mut self.sliders, "amplitude_slider", &|v| {
                v * std::f32::consts::SQRT_2
            }),
            "A" => bump(&mut self.sliders, "amplitude_slider", &|v| {
                v / std::f32::consts::SQRT_2
            }),
            "c" => bump(&mut self.sliders, "foaminess_slider", &|v| v + 0.05),
            "C" => bump(&mut self.sliders, "foaminess_slider", &|v| v - 0.05),
            "d" => bump(&mut self.sliders, "displacement_slider", &|v| v * 1.1),
            "D" => bump(&mut self.sliders, "displacement_slider", &|v| v / 1.1),
            "*" | "8" => bump(&mut self.sliders, "time_slider", &|v| v * 1.5f32.sqrt()),
            "/" | "?" => bump(&mut self.sliders, "time_slider", &|v| v / 1.5f32.sqrt()),
            "-" | "_" => self.time_scale = -self.time_scale,
            "l" | "L" => self.light_view = !self.light_view,
            _ => return false,
        }
        true
    }

    /// Mouse: the viewer's orbit (left drag turns, right drag zooms) and the menus.
    /// The mouse (`FUN_004504d0` and the manipulator's handlers): `buttons` 1 left,
    /// 2 right, 4 middle. A left press on a menu goes to the menu.
    pub fn pointer(&mut self, x: f64, y: f64, buttons: u8) {
        let at = Vec2::new(x as f32, y as f32);
        let pressed = buttons & !self.buttons;
        let changed = buttons ^ self.buttons;
        self.buttons = buttons;
        let from = self.mouse.at;
        self.mouse.at = at;
        if changed != 0 {
            self.mouse.menu = false;
        }
        for (i, bit) in [1u8, 4, 2].into_iter().enumerate() {
            let down = buttons & bit != 0;
            if pressed & bit != 0 {
                self.mouse.press[i] = at;
                if i == 0 {
                    if self.menus && self.click(at) {
                        self.mouse.menu = true;
                    } else {
                        // FUN_0044d380: a left press stops the spin.
                        let orbit = if self.light_view {
                            &mut self.light
                        } else {
                            &mut self.camera
                        };
                        orbit.spin = Vec2::ZERO;
                    }
                }
            }
            self.mouse.held[i] = down;
        }
        if pressed & 1 == 0 && self.mouse.held[0] && !self.mouse.menu && at != from {
            let orbit = if self.light_view {
                &mut self.light
            } else {
                &mut self.camera
            };
            orbit.drag(at - from);
            self.mouse.dragged += at - from;
        }
    }

    /// The wheel zooms (the program has none; `FUN_0044de00`'s right-drag rate for a
    /// tenth of a second a notch).
    pub fn wheel(&mut self, amount: f64) {
        let orbit = if self.light_view {
            &mut self.light
        } else {
            &mut self.camera
        };
        orbit.dist -= amount as f32 * orbit.speed * 0.1 * 0.1;
        orbit.settle();
    }

    fn click(&mut self, p: Vec2) -> bool {
        let hit = |at: Vec2, size: Vec2| {
            p.x >= at.x && p.y >= at.y && p.x <= at.x + size.x && p.y <= at.y + size.y
        };
        if self.about {
            self.about = false;
            return true;
        }
        if hit(Vec2::new(0.01, 0.93), Vec2::new(0.09, 0.06)) {
            self.actions_open = !self.actions_open;
            return true;
        }
        if self.actions_open && hit(Vec2::new(0.01, 0.86), Vec2::new(0.09, 0.06)) {
            self.cues.push("quit".into());
            return true;
        }
        if hit(Vec2::new(0.11, 0.93), Vec2::new(0.09, 0.06)) {
            self.about = true;
            return true;
        }
        if hit(Vec2::new(0.8, 0.93), Vec2::new(0.09, 0.06)) {
            self.under_attack();
            return true;
        }
        if hit(Vec2::new(0.9, 0.93), Vec2::new(0.09, 0.06)) {
            self.return_fire();
            return true;
        }
        false
    }

    /// Sounds to start: a name, "*" if it repeats; "quit" when the menu's Quit is chosen.
    pub fn cues(&mut self) -> Vec<String> {
        std::mem::take(&mut self.cues)
    }

    pub fn report(&self) -> String {
        format!(
            "t {:.1} ship y {:.1} pitch {:.3} roll {:.3} smoke {} spray {} splash {} debris {} triangles {}{}",
            self.time,
            self.ship.pos.y,
            self.ship.angle.x,
            self.ship.angle.z,
            self.smoke.len(),
            self.spray.len(),
            self.splash.len(),
            self.debris.len(),
            self.tris,
            if self.paused { " paused" } else { "" },
        )
    }
}

/// Non-indexed triangles of a ship mesh in its own space: position, uv in color, normal,
/// tangent, binormal. `morph` replaces positions and normals.
fn expand(m: &scene::MeshData, morph: Option<(&[Vec3], &[Vec3])>) -> Vec<Vertex> {
    m.idx
        .iter()
        .map(|&i| {
            let i = i as usize;
            let (p, n) = match morph {
                Some((p, n)) => (
                    p.get(i).copied().unwrap_or(m.pos[i]),
                    n.get(i).copied().unwrap_or(m.nor[i]),
                ),
                None => (m.pos[i], m.nor[i]),
            };
            let uv = m.uv.get(i).copied().unwrap_or_default();
            Vertex::new(p.extend(1.0), [uv.x, uv.y, 0.0, 0.0])
                .uvw(0, n.extend(0.0).to_array())
                .uvw(1, m.tan[i].extend(0.0).to_array())
                .uvw(2, m.bin[i].extend(0.0).to_array())
        })
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn seed() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_millis() as u32)
}

#[cfg(target_arch = "wasm32")]
fn seed() -> u32 {
    (js_sys::Date::now() as u64) as u32
}

include!("draw.rs");

#[cfg(test)]
mod tests {
    use super::*;

    fn orbit() -> Orbit {
        Orbit {
            target: Vec3::ZERO,
            min_dist: 0.0,
            max_dist: 1e9,
            min_el: -1.5,
            max_el: 1.5,
            el: 0.0,
            az: 0.0,
            dist: 2000.0,
            spin: Vec2::ZERO,
            speed: 0.0,
        }
        .limits(
            -std::f32::consts::FRAC_PI_4,
            std::f32::consts::FRAC_PI_4,
            100.0,
            10000.0,
        )
    }

    #[test]
    fn a_left_drag_turns_and_spins_on() {
        let mut o = orbit();
        let mut m = Mouse::default();
        m.held[0] = true;
        o.drag(Vec2::new(0.1, 0.0));
        m.dragged = Vec2::new(0.1, 0.0);
        assert!((o.az + 0.1 * std::f32::consts::PI).abs() < 1e-5);
        o.update(&mut m, 0.02);
        assert!((o.spin.y + 0.1 * std::f32::consts::PI / 0.02).abs() < 1e-3);
        let held = o.az;
        o.update(&mut m, 0.02);
        assert_eq!(o.az, held, "no spin while held");
        m.held[0] = false;
        o.update(&mut m, 0.02);
        assert!(o.az < held, "spins on after release");
    }

    #[test]
    fn right_zooms_and_middle_pans_by_rate() {
        let mut o = orbit();
        let mut m = Mouse::default();
        m.held[2] = true;
        m.press[2] = Vec2::new(0.5, 0.5);
        m.at = Vec2::new(0.5, 0.6);
        o.update(&mut m, 0.05);
        assert!((o.dist - (2000.0 + 0.1 * 20000.0 * 0.05)).abs() < 0.5);
        m.held[2] = false;
        m.held[1] = true;
        m.press[1] = Vec2::new(0.5, 0.5);
        m.at = Vec2::new(0.6, 0.5);
        o.update(&mut m, 0.05);
        let moved = o.orientation().inverse() * o.target;
        assert!(
            (moved.x + 100.0).abs() < 0.5 && moved.y.abs() < 0.5,
            "{moved}"
        );
    }
}
