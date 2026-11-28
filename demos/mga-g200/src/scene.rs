//! ALIBI's scene graph (Matrox.exe) and the geometry pipeline of Matrox.vd
//! (vtable 0x10049810): per-face culling, camera transform, lighting,
//! sphere mapping, clipping and projection into screen polygons.

use crate::math::{M34, Quat, V3};
use crate::render::{PVert, Renderer};
use crate::tds;

pub type Id = usize;

/// Material (FUN_0040cfd0, 0x4c bytes).
#[derive(Clone, Debug)]
pub struct Mtl {
    pub name: String,
    /// +0xc (FUN_0040d150), +0x10 source and +0x14 destination blend codes.
    pub mode: i32,
    pub src: u32,
    pub dst: u32,
    pub diffuse: [f32; 3],
    /// +0x24: 0 constant colour, 1 flat, 2 Gouraud.
    pub shading: i32,
    pub tex1: Option<usize>,
    pub tex2: Option<usize>,
    /// +0x48: 1 transparent, 2 two-sided, 4 sphere-map tex1, 8 sphere-map tex2.
    pub flags: u32,
}

impl Default for Mtl {
    fn default() -> Self {
        let mut m = Mtl {
            name: String::new(),
            mode: 0,
            src: 1,
            dst: 0,
            diffuse: [0.5, 0.5, 0.6],
            shading: 2,
            tex1: None,
            tex2: None,
            flags: 0,
        };
        m.update();
        m
    }
}

impl Mtl {
    /// FUN_0040d110.
    pub fn update(&mut self) {
        if self.dst == 0 && self.src == 1 && self.mode < 1 {
            self.flags &= !1;
        } else {
            self.flags |= 1;
        }
    }
    pub fn set_mode(&mut self, v: i32) {
        self.mode = v;
        self.update();
    }
    pub fn set_src(&mut self, v: u32) {
        self.src = v;
        self.update();
    }
    pub fn set_dst(&mut self, v: u32) {
        self.dst = v;
        self.update();
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Vert {
    pub p: V3,
    pub n: V3,
    /// +0x18: added to the light (emissive).
    pub e: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Face {
    pub v: Vec<usize>,
    pub mtl: Option<usize>,
    pub uv: Vec<[f32; 2]>,
    pub uv2: Vec<[f32; 2]>,
    /// +0x18.
    pub alpha: f32,
    /// +0x2c.
    pub emis: [f32; 3],
}

#[derive(Clone, Debug, Default)]
pub struct MeshData {
    pub verts: Vec<Vert>,
    pub faces: Vec<Face>,
    /// +0x2c largest vertex distance from the origin, +0x14 / +0x20 box.
    pub radius: f32,
    pub bmin: V3,
    pub bmax: V3,
}

impl MeshData {
    /// FUN_00410990: unit face normals summed into the vertices.
    pub fn normals(&mut self) {
        for v in &mut self.verts {
            v.n = V3::ZERO;
        }
        for f in &self.faces {
            let p0 = self.verts[f.v[0]].p;
            let e1 = self.verts[f.v[1]].p - p0;
            let e2 = self.verts[f.v[2]].p - p0;
            let n = e2.cross(e1);
            let n = n.scale(1.0 / n.dot(n).sqrt());
            for &i in &f.v {
                self.verts[i].n = self.verts[i].n + n;
            }
        }
        for v in &mut self.verts {
            let k = 1.0 / v.n.dot(v.n).sqrt();
            v.n = v.n.scale(k);
        }
    }
    /// FUN_00410fb0.
    pub fn bounds(&mut self) {
        self.radius = 0.0;
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN_POSITIVE; 3];
        for v in &self.verts {
            let d = v.p.len();
            if self.radius < d {
                self.radius = d;
            }
            for i in 0..3 {
                lo[i] = lo[i].min(v.p.get(i));
                hi[i] = hi[i].max(v.p.get(i));
            }
        }
        self.bmin = V3(lo[0], lo[1], lo[2]);
        self.bmax = V3(hi[0], hi[1], hi[2]);
    }
}

#[derive(Clone, Debug)]
pub struct Cam {
    pub near: f32,
    /// +0xcc, near / far as the exe last set it (a fresh camera leaves it 0).
    pub ratio: f32,
    pub far: f32,
    /// +0x274.
    pub zoom: f32,
    /// +0x250 viewport x0, y0, x1, y1 (0..1), +0x270 aspect.
    pub vp: [f32; 4],
    pub aspect: f32,
}

impl Default for Cam {
    fn default() -> Self {
        Cam { near: 1.0, ratio: 0.0, far: 100.0, zoom: 1.0, vp: [0.0, 0.0, 1.0, 1.0], aspect: 1.0 }
    }
}

impl Cam {
    /// FUN_00412170.
    pub fn viewport(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let (mut a, mut b, mut c, mut d) = (x0, y0, x1, y1);
        if c < a {
            std::mem::swap(&mut a, &mut c);
        }
        if d < b {
            std::mem::swap(&mut b, &mut d);
        }
        self.vp = [a, b, c, d].map(|v| v.clamp(0.0, 1.0));
    }
    pub fn half_pub(&self) -> (f32, f32, f32, f32) {
        self.half()
    }
    fn half(&self) -> (f32, f32, f32, f32) {
        let hw = (self.vp[2] - self.vp[0]) * 0.5;
        let hh = (self.vp[3] - self.vp[1]) * 0.5;
        (self.vp[0] + hw, self.vp[1] + hh, hw, hh)
    }
}

#[derive(Clone, Debug)]
pub struct Lamp {
    /// +0xc4: 0 directional, 1 point, 2 off.
    pub kind: i32,
    /// +200, +0xcc range, +0xd0 multiplier, +0xd4 = mult / range.
    pub inner: f32,
    pub range: f32,
    pub mult: f32,
    pub color: [f32; 3],
}

impl Default for Lamp {
    fn default() -> Self {
        // FUN_00412e20
        Lamp { kind: 1, inner: 10.0, range: 100.0, mult: 1.0, color: [1.0; 3] }
    }
}

impl Lamp {
    pub fn set_range(&mut self, r: f32) {
        self.range = r;
    }
    pub fn set_mult(&mut self, m: f32) {
        self.mult = m;
    }
}

#[derive(Clone, Debug)]
pub struct SceneP {
    /// +200: fog colour, mode (+0xd4), start (+0xd8), end (+0xdc).
    pub fog: [f32; 3],
    pub fog_mode: i32,
    pub fog_start: f32,
    pub fog_end: f32,
    /// +0xe4.
    pub ambient: [f32; 3],
}

impl Default for SceneP {
    fn default() -> Self {
        SceneP { fog: [0.5; 3], fog_mode: 0, fog_start: 0.4, fog_end: 1.0, ambient: [0.1; 3] }
    }
}

#[derive(Clone, Debug)]
pub enum Kind {
    Dummy,
    Scene(SceneP),
    Mesh(usize),
    Camera(Cam),
    Light(Lamp),
    /// A cloud of screen-facing sprites (FUN_0040da4e, type 5).
    Sprites(usize),
    /// The logo's leaf flare (FUN_00401930), drawn by its owner.
    LineFlare,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub kind: Kind,
    /// +8 bit 0: drawn.
    pub flags: u32,
    pub parent: Option<Id>,
    /// In the exe's sibling order (new children go first).
    pub children: Vec<Id>,
    pub local: M34,
    pub world: M34,
    /// +0xcc on meshes: bit 0 skips the visibility test.
    pub mesh_flags: u32,
}

impl Node {
    fn new(name: &str, kind: Kind) -> Self {
        Node {
            name: name.into(),
            kind,
            flags: 1,
            parent: None,
            children: vec![],
            local: M34::IDENTITY,
            world: M34::IDENTITY,
            mesh_flags: 0,
        }
    }
}

/// A loaded 3DS file: its scene and how its records drive nodes.
pub struct Model {
    pub scene: Id,
    pub file: tds::File,
    /// Node of each record (None for unlisted ones).
    pub rec_node: Vec<Option<Id>>,
    /// Newest first, as the exe lists them (+0x20, +0x14).
    pub meshes: Vec<Id>,
    pub cameras: Vec<Id>,
    pub mtls: Vec<usize>,
}

/// One sprite (FUN_0040d5f4, 0x104 bytes).
#[derive(Clone, Debug)]
pub struct Sprite {
    pub pos: V3,
    pub mtl: usize,
    /// +0x100.
    pub alpha: f32,
}

#[derive(Clone, Debug, Default)]
pub struct SpriteCloud {
    pub sprites: Vec<Sprite>,
    /// +0xcc sizes.
    pub sizes: Vec<f32>,
}

#[derive(Default)]
pub struct World {
    pub clouds: Vec<SpriteCloud>,
    pub nodes: Vec<Node>,
    pub meshes: Vec<MeshData>,
    pub mtls: Vec<Mtl>,
    /// Texture names by id; the demo resolves them to GPU textures.
    pub textures: Vec<String>,
}

impl World {
    pub fn add(&mut self, name: &str, kind: Kind) -> Id {
        self.nodes.push(Node::new(name, kind));
        self.nodes.len() - 1
    }
    pub fn scene(&mut self) -> Id {
        self.add("scene", Kind::Scene(SceneP::default()))
    }
    pub fn camera(&mut self) -> Id {
        self.add("", Kind::Camera(Cam::default()))
    }
    pub fn light(&mut self) -> Id {
        self.add("", Kind::Light(Lamp::default()))
    }
    pub fn mtl(&mut self, m: Mtl) -> usize {
        self.mtls.push(m);
        self.mtls.len() - 1
    }
    /// A texture of its own (FUN_0040ea10 / FUN_0040e980 called directly).
    pub fn new_texture(&mut self, name: &str) -> usize {
        self.textures.push(name.into());
        self.textures.len() - 1
    }
    /// FUN_0040eee0: one texture per name.
    pub fn texture(&mut self, name: &str) -> usize {
        if let Some(i) = self.textures.iter().position(|t| t.eq_ignore_ascii_case(name)) {
            return i;
        }
        self.textures.push(name.into());
        self.textures.len() - 1
    }
    /// FUN_0040fd90: becomes the first child of `parent`.
    pub fn attach(&mut self, n: Id, parent: Id) {
        self.detach(n);
        self.nodes[parent].children.insert(0, n);
        self.nodes[n].parent = Some(parent);
    }
    /// FUN_0040fe00.
    pub fn detach(&mut self, n: Id) {
        if let Some(p) = self.nodes[n].parent.take() {
            self.nodes[p].children.retain(|&c| c != n);
        }
    }
    pub fn cam(&mut self, n: Id) -> &mut Cam {
        match &mut self.nodes[n].kind {
            Kind::Camera(c) => c,
            _ => panic!("not a camera"),
        }
    }
    pub fn lamp(&mut self, n: Id) -> &mut Lamp {
        match &mut self.nodes[n].kind {
            Kind::Light(l) => l,
            _ => panic!("not a light"),
        }
    }
    pub fn scene_p(&mut self, n: Id) -> &mut SceneP {
        match &mut self.nodes[n].kind {
            Kind::Scene(s) => s,
            _ => panic!("not a scene"),
        }
    }
    pub fn mesh_of(&self, n: Id) -> usize {
        match self.nodes[n].kind {
            Kind::Mesh(m) => m,
            _ => panic!("not a mesh"),
        }
    }
    /// FUN_00411580: a new mesh node with a copy of the mesh, identity
    /// transform, same name.
    pub fn clone_mesh(&mut self, n: Id) -> Id {
        let m = self.meshes[self.mesh_of(n)].clone();
        self.meshes.push(m);
        let mi = self.meshes.len() - 1;
        let mut nn = Node::new(&self.nodes[n].name.clone(), Kind::Mesh(mi));
        nn.mesh_flags = self.nodes[n].mesh_flags;
        self.nodes.push(nn);
        self.meshes[mi].normals();
        self.meshes[mi].bounds();
        self.nodes.len() - 1
    }
    /// The scene a node belongs to (+0xc).
    pub fn scene_of(&self, mut n: Id) -> Id {
        while let Some(p) = self.nodes[n].parent {
            n = p;
        }
        n
    }

    /// FUN_00448060: a 3DS file becomes a scene. `dir` prefixes texture
    /// names ("matrox.dat/").
    pub fn load_3ds(&mut self, file: tds::File, dir: &str) -> Model {
        let scene = self.scene();
        if let Some(c) = file.fog {
            self.scene_p(scene).fog = c;
        }
        if file.fog_on {
            self.scene_p(scene).fog_mode = 1;
        }
        let mut mtls = vec![];
        for m in &file.materials {
            let mut o = Mtl { name: m.name.clone(), ..Default::default() };
            o.diffuse = m.diffuse;
            o.shading = m.shading;
            o.flags = m.flags;
            o.tex1 = m.tex1.as_ref().map(|t| self.texture(&format!("{dir}{t}")));
            o.tex2 = m.tex2.as_ref().map(|t| self.texture(&format!("{dir}{t}")));
            o.update();
            mtls.push(self.mtl(o));
        }
        // DAT_00488d48: faces without a material.
        let default_mtl = self.mtl(Mtl::default());
        let mut rec_node = vec![None; file.recs.len()];
        let mut meshes = vec![];
        let mut cameras = vec![];
        for (ri, r) in file.recs.iter().enumerate() {
            if !r.listed {
                continue;
            }
            let id = match r.obj {
                tds::Obj::None => continue,
                tds::Obj::Dummy => self.add(&r.name, Kind::Dummy),
                tds::Obj::Mesh(mi) => {
                    let m = &file.meshes[mi];
                    let md = mesh_from(m, &mtls, default_mtl);
                    self.meshes.push(md);
                    let k = self.meshes.len() - 1;
                    let n = self.add(&r.name, Kind::Mesh(k));
                    meshes.push(n);
                    n
                }
                tds::Obj::Camera(ci) => {
                    let c = &file.cameras[ci];
                    let cam = Cam {
                        near: 1.0,
                        ratio: 1.0 / c.far,
                        far: c.far,
                        zoom: 1.0 / ((c.lens as f64 * 0.017_453_292_384_743_69 * 0.5).tan()) as f32,
                        ..Default::default()
                    };
                    let n = self.add(&r.name, Kind::Camera(cam));
                    cameras.push(n);
                    n
                }
                tds::Obj::Light(li) => {
                    let l = &file.lights[li];
                    let lamp = Lamp {
                        kind: 1,
                        inner: 10.0,
                        range: l.range,
                        mult: l.mult,
                        color: l.color,
                    };
                    let n = self.add(&r.name, Kind::Light(lamp));
                    self.nodes[n].local.t = l.pos;
                    n
                }
            };
            rec_node[ri] = Some(id);
        }
        meshes.reverse();
        cameras.reverse();
        for mi in &meshes {
            let k = self.mesh_of(*mi);
            self.meshes[k].normals();
            self.meshes[k].bounds();
        }
        // Linking, newest record first; each attach goes to the front.
        for ri in (0..file.recs.len()).rev() {
            let Some(n) = rec_node[ri] else { continue };
            let r = &file.recs[ri];
            let parent = if r.parent == 0xffff {
                scene
            } else {
                file.rec_by_id(r.parent).and_then(|p| rec_node[p]).unwrap_or(scene)
            };
            self.attach(n, parent);
        }
        let model = Model { scene, file, rec_node, meshes, cameras, mtls };
        self.animate(&model, 0);
        model
    }

    /// FUN_00448400: keyframes at an integer frame.
    pub fn animate(&mut self, m: &Model, frame: i32) {
        for ri in (0..m.file.recs.len()).rev() {
            let r = &m.file.recs[ri];
            let Some(n) = m.rec_node[ri] else { continue };
            if let Some(t) = &r.pos {
                let v = t.eval(frame);
                self.nodes[n].local.t = V3(v[0], v[1], v[2]);
            }
            if let Some(t) = &r.rot {
                let v = t.eval(frame);
                let rm = Quat(v[0], v[1], v[2], v[3]).matrix();
                self.nodes[n].local.r = rm.r;
            }
            if r.target != 0xffff && frame > 0 {
                let tgt = m.file.rec_by_id(r.target).and_then(|i| m.rec_node[i]);
                if let Some(tg) = tgt {
                    let tp = self.nodes[tg].world.t;
                    look_at(&mut self.nodes[n], tp, V3(0.0, -1.0, 0.0));
                }
            }
            if let Some(t) = &r.roll {
                let v = t.eval(frame);
                let rz = M34::euler(0.0, 0.0, v[0]);
                self.nodes[n].local.pre_rotate(&rz);
            }
            if let Some(t) = &r.fov
                && let Kind::Camera(c) = &mut self.nodes[n].kind
            {
                let v = t.eval(frame);
                c.zoom = 1.0 / ((v[0] as f64 * 0.017_453_292_384_743_69 * 0.5).tan()) as f32;
            }
        }
    }

    /// FUN_00413390: world matrices and the light list, in draw order.
    pub fn update(&mut self, root: Id, lights: &mut Vec<Id>) {
        let parent_world = self.nodes[root].parent.map(|p| self.nodes[p].world);
        self.update_node(root, parent_world, lights);
    }

    fn update_node(&mut self, n: Id, parent: Option<M34>, lights: &mut Vec<Id>) {
        if matches!(self.nodes[n].kind, Kind::Light(_)) {
            lights.push(n);
        }
        let w = match parent {
            None => self.nodes[n].local,
            Some(p) => M34::compose(&self.nodes[n].local, &p),
        };
        self.nodes[n].world = w;
        let kids = self.nodes[n].children.clone();
        for c in kids {
            self.update_node(c, Some(w), lights);
        }
    }

    /// Nodes whose bit 0 is set, scene order (FUN_00413670).
    pub fn draw_list(&self, root: Id, out: &mut Vec<Id>) {
        if self.nodes[root].flags & 1 != 0 {
            out.push(root);
        }
        for &c in &self.nodes[root].children {
            self.draw_list(c, out);
        }
    }

    pub fn find(&self, m: &Model, name: &str) -> Option<Id> {
        // FUN_00411da0: the mesh list, newest first.
        m.meshes.iter().copied().find(|&n| self.nodes[n].name == name)
    }
    pub fn find_rec(&self, m: &Model, name: &str) -> Option<Id> {
        m.file.rec_by_name(name).and_then(|i| m.rec_node[i])
    }
}

fn mesh_from(m: &tds::Mesh, mtls: &[usize], default_mtl: usize) -> MeshData {
    let verts = m.verts.iter().map(|&p| Vert { p, ..Default::default() }).collect();
    let has_uv = !m.uvs.is_empty();
    let faces = m
        .faces
        .iter()
        .map(|f| {
            // FUN_00446e90: corners in reverse order; v negated.
            let idx = [f.v[2] as usize, f.v[1] as usize, f.v[0] as usize];
            let mut uv: Vec<[f32; 2]> = if has_uv {
                idx.iter()
                    .map(|&i| {
                        let t = m.uvs.get(i).copied().unwrap_or([0.0; 2]);
                        [t[0], -t[1]]
                    })
                    .collect()
            } else {
                vec![[0.0; 2]; 3]
            };
            if has_uv {
                wrap_fix(&mut uv, f.flags & 8 != 0, f.flags & 0x800 != 0);
            }
            Face {
                v: idx.to_vec(),
                mtl: Some(f.material.map(|i| mtls[i]).unwrap_or(default_mtl)),
                uv,
                uv2: vec![[0.0; 2]; 3],
                alpha: 1.0,
                emis: [0.0; 3],
            }
        })
        .collect();
    MeshData { verts, faces, ..Default::default() }
}

/// FUN_00410530: a texture wrap seam is closed by moving the low side up.
fn wrap_fix(uv: &mut [[f32; 2]], u: bool, v: bool) {
    for (c, on) in [(0usize, u), (1, v)] {
        if !on {
            continue;
        }
        let mut hi = uv[0][c];
        let mut lo = uv[0][c];
        for t in uv.iter() {
            hi = hi.max(t[c]);
            lo = lo.min(t[c]);
        }
        if 0.8 < hi - lo {
            let add = ((hi - lo) as f64).ceil() as f32;
            for t in uv.iter_mut() {
                if t[c] < 0.5 {
                    t[c] += add;
                }
            }
        }
    }
}

/// FUN_0040fff0.
pub fn look_at(n: &mut Node, target: V3, up: V3) {
    let z = (target - n.world.t).norm();
    let x = V3(z.1 * up.2 - z.2 * up.1, z.2 * up.0 - z.0 * up.2, z.0 * up.1 - z.1 * up.0).norm();
    let y = V3(z.1 * x.2 - z.2 * x.1, z.2 * x.0 - z.0 * x.2, z.0 * x.1 - z.1 * x.0).norm();
    n.local.set_row(0, x);
    n.local.set_row(1, y);
    n.local.set_row(2, z);
}

// ----------------------------------------------------------- the pipeline

/// Per-object camera state (camera+0x80.., +0xd0.., planes +0x1a8).
struct View {
    /// Object space to camera clip space.
    m: M34,
    /// Camera position in object space.
    eye: V3,
    planes: [[f32; 4]; 6],
    near_ratio: f32,
    hw: f32,
    hh: f32,
    cx: f32,
    cy: f32,
    /// Sphere-map rows (pipeline +0x20..).
    env: [f32; 9],
}

/// What the pipeline needs for one scene draw (FUN_00413300).
pub struct Frame<'a> {
    pub ambient: [f32; 3],
    pub cam: Id,
    pub lights: &'a [Id],
}

/// FUN_00412530: clip planes in camera space.
fn planes(near_ratio: f32) -> [[f32; 4]; 6] {
    let pts = [
        (V3(1.0, 0.0, 1.0), V3::ZERO),
        (V3(-1.0, 0.0, 1.0), V3::ZERO),
        (V3(0.0, 1.0, 1.0), V3::ZERO),
        (V3(0.0, -1.0, 1.0), V3::ZERO),
        (V3(0.0, 0.0, 1.0), V3(0.0, 0.0, near_ratio)),
        (V3(0.0, 0.0, -1.0), V3(0.0, 0.0, 1.0)),
    ];
    pts.map(|(n, p)| {
        let n = n.scale(1.0 / n.len());
        [n.0, n.1, n.2, n.dot(p)]
    })
}

impl World {
    /// FUN_00413300: render every visible node of `scene` through `cam`.
    pub fn render(&mut self, scene: Id, cam: Id, r: &mut Renderer) {
        self.render_with(scene, cam, r, &mut |_, _, _, _| {});
    }

    /// `render` with a callback for nodes their owners draw.
    pub fn render_with(&mut self, scene: Id, cam: Id, r: &mut Renderer, own: &mut dyn FnMut(&mut World, Id, &mut Renderer, Id)) {
        let sp = match &self.nodes[scene].kind {
            Kind::Scene(s) => s.clone(),
            _ => SceneP::default(),
        };
        r.fog(&sp);
        let mut lights = vec![];
        self.update(scene, &mut lights);
        let mut list = vec![];
        self.draw_list(scene, &mut list);
        let fr = Frame { ambient: sp.ambient, cam, lights: &lights };
        for n in list {
            match self.nodes[n].kind {
                Kind::Mesh(_) => self.draw_mesh(n, r, &fr),
                Kind::Sprites(c) => self.draw_sprites(n, c, r, &fr),
                Kind::LineFlare => own(self, n, r, cam),
                _ => {}
            }
        }
    }

    /// FUN_00411810.
    fn draw_mesh(&self, n: Id, r: &mut Renderer, fr: &Frame) {
        let mi = self.mesh_of(n);
        let mesh = &self.meshes[mi];
        if mesh.verts.is_empty() || mesh.faces.is_empty() {
            return;
        }
        let node = &self.nodes[n];
        let camn = &self.nodes[fr.cam];
        let Kind::Camera(cam) = &camn.kind else { return };
        if !self.visible(node, mesh, camn, cam) {
            return;
        }
        let objw = node.world;
        let to_obj = |p: V3| -> V3 {
            let d = p - objw.t;
            V3(d.dot(objw.row(0)), d.dot(objw.row(1)), d.dot(objw.row(2)))
        };
        let eye = to_obj(camn.world.t);
        // Lights in object space, those within range of the object.
        let mut lamps = vec![];
        for &l in fr.lights {
            let ln = &self.nodes[l];
            let Kind::Light(lp) = &ln.kind else { continue };
            let pos = to_obj(ln.world.t);
            // +0x80 = transpose(objW) * lightW; row 2 is the direction used.
            let m = M34::mul3(&M34::transpose3(&objw.r), &ln.world.r);
            let dir = V3(m[6], m[7], m[8]);
            if pos.len() < lp.range + mesh.radius {
                lamps.push((lp.clone(), pos, dir));
            }
        }
        let m = self.object_to_camera(&objw, camn, cam);
        let (cx, cy, hw, hh) = cam.half();
        // Sphere map: object rotation times the camera's, halved.
        let mut env = M34::mul3(&objw.r, &camn.world.r);
        for v in env.iter_mut() {
            *v *= 0.5;
        }
        let near_ratio = cam.ratio;
        let view = View {
            m,
            eye,
            planes: planes(near_ratio),
            near_ratio,
            hw,
            hh,
            cx,
            cy,
            env,
        };
        for f in &mesh.faces {
            self.draw_face(mesh, f, &view, &lamps, fr.ambient, r);
        }
    }

    /// FUN_0040dce0: each sprite as a screen rectangle (renderer +0x50).
    fn draw_sprites(&self, n: Id, c: usize, r: &mut Renderer, fr: &Frame) {
        let camn = &self.nodes[fr.cam];
        let Kind::Camera(cam) = &camn.kind else { return };
        let m = self.object_to_camera(&self.nodes[n].world, camn, cam);
        let (cx, cy, hw, hh) = cam.half();
        let cloud = &self.clouds[c];
        for (i, s) in cloud.sprites.iter().enumerate() {
            let p = m.apply(s.pos);
            let w = 1.0 / p.2;
            let sx = p.0 * w * hw + cx;
            let sy = p.1 * w * hh + cy;
            if !(p.2 <= 1.0 && cam.ratio <= p.2) {
                continue;
            }
            let h = ((hw * cloud.sizes[i]) / (cam.far * p.2)) * cam.zoom;
            let half = [h * 0.750_187_6, h];
            let mut a = [sx - half[0], sy - half[1]];
            let mut b = [sx + half[0], sy + half[1]];
            let mut uva = [0.0f32, 0.0];
            let mut uvb = [1.0f32, 1.0];
            let lo = [cam.vp[0], cam.vp[1]];
            let hi = [cam.vp[2], cam.vp[3]];
            let ext = [(b[0] - a[0]) * 0.5, (b[1] - a[1]) * 0.5];
            let mut ok = true;
            for k in 0..2 {
                if hi[k] < a[k] || b[k] < lo[k] {
                    ok = false;
                    break;
                }
                if a[k] < lo[k] {
                    uva[k] += (lo[k] - a[k]) * 0.5 / ext[k];
                    a[k] = lo[k];
                }
                if hi[k] < b[k] {
                    uvb[k] += (hi[k] - b[k]) * 0.5 / ext[k];
                    b[k] = hi[k];
                }
            }
            if !ok || !(0.0 < b[0] - a[0] && 0.0 < b[1] - a[1]) {
                continue;
            }
            let v = |x: f32, y: f32, u: f32, vv: f32| PVert { x, y, z: p.2, w, rgb: [1.0; 3], uv: [u, vv], uv2: [0.0; 2] };
            let quad = [
                v(a[0], a[1], uva[0], uva[1]),
                v(b[0], a[1], uvb[0], uva[1]),
                v(b[0], b[1], uvb[0], uvb[1]),
                v(a[0], b[1], uva[0], uvb[1]),
            ];
            // FUN_10005e10 forces flat shading on the material.
            let mut mtl = self.mtls[s.mtl].clone();
            mtl.shading = 1;
            r.set_material(&mtl);
            r.draw(&quad, s.alpha, [s.alpha; 3], &mtl);
        }
    }

    pub fn object_to_camera_pub(&self, objw: &M34, camn: &Node, cam: &Cam) -> M34 {
        self.object_to_camera(objw, camn, cam)
    }

    /// FUN_00412320: object space to the camera's unit frustum.
    fn object_to_camera(&self, objw: &M34, camn: &Node, cam: &Cam) -> M34 {
        let inv_cam = M34::transpose3(&camn.world.r);
        let mut m = M34 { r: M34::mul3(&objw.r, &inv_cam), t: V3::ZERO };
        let d = objw.t - camn.world.t;
        m.t = V3(d.dot(camn.world.row(0)), d.dot(camn.world.row(1)), d.dot(camn.world.row(2)));
        let (_, _, hw, hh) = cam.half();
        let f1 = cam.zoom / cam.far;
        let kx = f1 * 0.75;
        let ky = cam.aspect * -(hw / hh) * f1;
        let kz = 1.0 / cam.far;
        for (col, k) in [(0usize, kx), (1, ky), (2, kz)] {
            for row in 0..3 {
                m.r[row * 3 + col] *= k;
            }
        }
        m.t = V3(m.t.0 * kx, m.t.1 * ky, m.t.2 * kz);
        m
    }

    /// FUN_00411610 (its distance test squares one side only, as here).
    fn visible(&self, node: &Node, mesh: &MeshData, camn: &Node, cam: &Cam) -> bool {
        if node.mesh_flags & 1 != 0 {
            return true;
        }
        let c = node.world.t - camn.world.t;
        let z = camn.world.row(2);
        let f = -(z.dot(c));
        if mesh.radius < f {
            return false;
        }
        if cam.far + mesh.radius < -f {
            return false;
        }
        let side = cam.far / cam.zoom;
        let k = mesh.radius + (cam.far * cam.far + side * side).sqrt();
        if k * k < c.len() {
            return false;
        }
        // Six planes in object space (FUN_00412500 / FUN_004128d0), tested
        // against the box corner furthest along each normal.
        let (_, _, hw, hh) = cam.half();
        let s = (cam.zoom as f64).atan2(1.0);
        let (sn, cs) = (s.sin() as f32, s.cos() as f32);
        let f5 = hw * 1.5 * sn;
        let f4 = (hh + hh) * sn;
        let cplanes = [
            (V3(f5, 0.0, cs), V3::ZERO),
            (V3(-f5, 0.0, cs), V3::ZERO),
            (V3(0.0, -f4, cs), V3::ZERO),
            (V3(0.0, f4, cs), V3::ZERO),
            (V3(0.0, 0.0, 1.0), V3(0.0, 0.0, cam.near)),
            (V3(0.0, 0.0, -1.0), V3(0.0, 0.0, cam.far)),
        ];
        let w = node.world;
        let cw = camn.world;
        for (n, p) in cplanes {
            let n = n.scale(1.0 / n.len());
            let nw = cw.rotate(n);
            let pw = cw.apply(p) - w.t;
            let no = V3(nw.dot(w.row(0)), nw.dot(w.row(1)), nw.dot(w.row(2)));
            let po = V3(pw.dot(w.row(0)), pw.dot(w.row(1)), pw.dot(w.row(2)));
            let pick = |i: usize| if no.get(i).is_sign_negative() { mesh.bmin.get(i) } else { mesh.bmax.get(i) };
            let c = V3(pick(0), pick(1), pick(2));
            if (c.dot(no) - no.dot(po)).is_sign_negative() {
                return false;
            }
        }
        true
    }

    /// FUN_10042400.
    fn draw_face(&self, mesh: &MeshData, f: &Face, v: &View, lamps: &[(Lamp, V3, V3)], amb: [f32; 3], r: &mut Renderer) {
        let Some(mi) = f.mtl else { return };
        let mtl = &self.mtls[mi];
        let p0 = mesh.verts[f.v[0]].p;
        let e1 = mesh.verts[f.v[1]].p - p0;
        let e2 = mesh.verts[f.v[2]].p - p0;
        let n = e2.cross(e1);
        let n = n.scale(1.0 / n.dot(n).sqrt());
        if mtl.flags & 2 == 0 && p0.dot(n) <= v.eye.dot(n) {
            return;
        }
        let mut poly: Vec<PVert> = Vec::with_capacity(f.v.len() + 6);
        let mut and = 0xffff_ffffu32;
        let mut or = 0u32;
        for (k, &vi) in f.v.iter().enumerate() {
            let vx = &mesh.verts[vi];
            let c = v.m.apply(vx.p);
            let code = outcode(c, v.near_ratio);
            and &= code;
            or |= code;
            let mut pv = PVert { x: c.0, y: c.1, z: c.2, w: 1.0 / c.2, ..Default::default() };
            if mtl.shading == 2 {
                let mut col = [amb[0] + vx.e[0], amb[1] + vx.e[1], amb[2] + vx.e[2]];
                for (l, lp, ld) in lamps {
                    light(l, *lp, *ld, vx.p, vx.n, &mut col);
                }
                pv.rgb = col.map(clamp1);
            }
            if mtl.flags & 4 == 0 {
                if mtl.tex1.is_some() {
                    pv.uv = f.uv[k];
                }
            } else {
                pv.uv = env_uv(&v.env, vx.n);
            }
            if mtl.flags & 8 == 0 {
                if mtl.tex2.is_some() {
                    pv.uv2 = f.uv2[k];
                }
            } else {
                pv.uv2 = env_uv(&v.env, vx.n);
            }
            poly.push(pv);
        }
        if and != 0 {
            return;
        }
        if or != 0 && !clip(&mut poly, &v.planes, or) {
            return;
        }
        let mut flat = [0.0f32; 3];
        if mtl.shading == 1 {
            flat = [f.emis[0] + amb[0], f.emis[1] + amb[1], f.emis[2] + amb[2]];
            for (l, lp, ld) in lamps {
                light(l, *lp, *ld, p0, n, &mut flat);
            }
            flat = flat.map(clamp1);
        }
        for p in &mut poly {
            p.x = v.hw * p.w * p.x + v.cx;
            p.y = v.hh * p.w * p.y + v.cy;
        }
        r.set_material(mtl);
        r.draw(&poly, f.alpha, flat, mtl);
    }
}

/// Values above 1 (and negative ones, compared as integers) become 1.
fn clamp1(v: f32) -> f32 {
    if v.to_bits() > 0x3f80_0000 { 1.0 } else { v }
}

fn env_uv(e: &[f32; 9], n: V3) -> [f32; 2] {
    // pipeline +0x20.. : u = n . (m0, m3, m6) + 0.5, v = n . (m1, m4, m7) + 0.5
    [
        e[0] * n.0 + e[3] * n.1 + e[6] * n.2 + 0.5,
        e[1] * n.0 + e[7] * n.2 + e[4] * n.1 + 0.5,
    ]
}

/// FUN_10045580.
fn light(l: &Lamp, lp: V3, ld: V3, p: V3, n: V3, col: &mut [f32; 3]) {
    match l.kind {
        0 => {
            let k = n.2 * -ld.2 + n.1 * -ld.1 + -ld.0 * n.0;
            if k >= 0.0 {
                for i in 0..3 {
                    col[i] += l.color[i] * k;
                }
            }
        }
        2 => {}
        _ => {
            let d = p - lp;
            let cosv = d.dot(n);
            if cosv < 0.0 || cosv.is_sign_negative() {
                return;
            }
            let dist2 = d.dot(d);
            let k = (l.mult * (1.0 / dist2.sqrt()) - l.mult / l.range) * cosv;
            if k < 0.0 || k.is_sign_negative() {
                return;
            }
            for i in 0..3 {
                col[i] += l.color[i] * k;
            }
        }
    }
}

/// Outcodes of FUN_10042400 for a camera-space point.
fn outcode(c: V3, near: f32) -> u32 {
    let (x, y, z) = (c.0, c.1, c.2);
    if z >= 0.0 && !z.is_sign_negative() {
        let mut o = 0;
        if x.abs() > z {
            o |= if x < 0.0 { 1 } else { 2 };
        }
        if y.abs() > z {
            o |= if y < 0.0 { 4 } else { 8 };
        }
        if z > 1.0 {
            o |= 0x20;
        }
        if z < near {
            o |= 0x10;
        }
        o
    } else {
        let az = z.abs();
        let mut o = 0x1f;
        if az < x.abs() {
            o = if x < 0.0 { 0x1d } else { 0x1e };
        }
        if az < y.abs() {
            if y < 0.0 {
                o &= !8;
            } else {
                o &= !4;
            }
        }
        o
    }
}

/// FUN_10042c80 / FUN_10042a60.
fn clip(poly: &mut Vec<PVert>, planes: &[[f32; 4]; 6], codes: u32) -> bool {
    for (i, pl) in planes.iter().enumerate() {
        if codes & (1 << i) == 0 {
            continue;
        }
        let d = |p: &PVert| p.x * pl[0] + p.y * pl[1] + p.z * pl[2];
        let mut out = Vec::with_capacity(poly.len() + 2);
        let n = poly.len();
        for k in 0..n {
            let a = &poly[k];
            let b = &poly[(k + 1) % n];
            let (da, db) = (d(a), d(b));
            let ina = pl[3] <= da;
            let inb = pl[3] <= db;
            if ina {
                out.push(*a);
            }
            if ina != inb {
                let t = (pl[3] - da) / (db - da);
                let mut c = PVert::lerp(a, b, t);
                c.w = 1.0 / c.z;
                out.push(c);
            }
        }
        *poly = out;
        if poly.len() < 3 {
            return false;
        }
    }
    true
}
