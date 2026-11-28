//! 3D Studio files as Matrox.exe reads them (chunk table 0x4613d8, loader
//! FUN_00448060) and its keyframe tracks (FUN_00459990 and the interpolators
//! in vtables 0x45c5e0/0x45c5e4).

use crate::Error;
use crate::math::{Quat, V3};

/// FUN_004466d0: 3DS (x, y, z) to ALIBI (-x, z, -y).
pub fn swap(v: V3) -> V3 {
    V3(-v.0, v.2, -v.1)
}

#[derive(Clone, Debug, Default)]
pub struct Key {
    pub frame: i32,
    pub tens: f32,
    pub cont: f32,
    pub bias: f32,
    pub ease_to: f32,
    pub ease_from: f32,
    pub v: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Vec,
    Quat,
    Scalar,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub kind: Kind,
    pub keys: Vec<Key>,
}

/// FUN_00448b40.
fn ease(a: f32, b: f32, t: f32) -> f32 {
    let (mut a, mut b) = (a, b);
    let s = b + a;
    if s == 0.0 {
        return t;
    }
    if 1.0 < s {
        a *= 1.0 / s;
        b *= 1.0 / s;
    }
    let k = 1.0 / ((2.0 - a) - b);
    if t < a {
        return (k / a) * t * t;
    }
    if t < 1.0 - b {
        return ((t + t) - a) * k;
    }
    1.0 - (k / b) * (1.0 - t) * (1.0 - t)
}

/// Tangent factors shared by FUN_004485c0 / FUN_00449220 for key `k` between
/// `p` and `n`: returns (in_prev, in_next, out_prev, out_next) weights.
fn tcb(p: &Key, k: &Key, n: &Key) -> (f32, f32, f32, f32) {
    let f3 = (n.frame - p.frame) as f32 * 0.5;
    let a = (k.frame - p.frame) as f32 / f3;
    let b = (n.frame - k.frame) as f32 / f3;
    let f6 = 1.0 - k.cont;
    let f5 = (1.0 - k.tens) * 0.5;
    let f9 = 1.0 - k.bias;
    let f7 = f5 * f6;
    let c = k.cont.abs();
    let a = (c + a) - c * a;
    let b = (c + b) - c * b;
    let f5b = (2.0 - f6) * f5;
    // DS = next_delta * in_next + prev_delta * in_prev
    let in_prev = f7 * (2.0 - f9) * a;
    let in_next = f5b * f9 * a;
    // DD = next_delta * out_next + prev_delta * out_prev
    let out_prev = f5b * (2.0 - f9) * b;
    let out_next = f7 * f9 * b;
    (in_prev, in_next, out_prev, out_next)
}

impl Track {
    pub fn new(kind: Kind) -> Self {
        Self { kind, keys: vec![] }
    }

    /// FUN_00459820: before the first key with a later frame.
    pub fn insert(&mut self, k: Key) {
        let i = self.keys.iter().position(|o| k.frame < o.frame).unwrap_or(self.keys.len());
        self.keys.insert(i, k);
    }

    /// FUN_00459990 (tracks never loop in this demo).
    pub fn eval(&self, frame: i32) -> [f32; 4] {
        let ks = &self.keys;
        let n = ks.len();
        if n == 0 {
            return [0.0; 4];
        }
        let last = n - 1;
        if ks[last].frame <= frame || n == 1 {
            return ks[last].v;
        }
        let i8 = ks.iter().position(|k| frame < k.frame).unwrap_or(last);
        let i6 = if i8 == 0 { 0 } else { i8 - 1 };
        let i7 = if i6 == 0 { 0 } else { i6 - 1 };
        let mut span = ks[i8].frame - ks[i6].frame;
        if span < 0 {
            span += ks[last].frame;
        }
        let t = (frame - ks[i6].frame) as f32 / span as f32;
        let next = if i8 + 1 < n { i8 + 1 } else { i8 };
        let (p, k0, k1, nx) = (&ks[i7], &ks[i6], &ks[i8], &ks[next]);
        if i7 == i6 && i6 == i8 {
            return k0.v;
        }
        match self.kind {
            Kind::Vec | Kind::Scalar => {
                let dims = if self.kind == Kind::Vec { 3 } else { 1 };
                let (a_ip, a_in, a_op, a_on) = tcb(p, k0, k1);
                let (b_ip, b_in, _, _) = tcb(k0, k1, nx);
                let te = ease(k0.ease_from, k1.ease_to, t);
                let t2 = te * te;
                let t3 = t2 * te;
                let mut out = [0.0; 4];
                for c in 0..dims {
                    let k0_dd = (k1.v[c] - k0.v[c]) * a_on + (k0.v[c] - p.v[c]) * a_op;
                    let _k0_ds = (k1.v[c] - k0.v[c]) * a_in + (k0.v[c] - p.v[c]) * a_ip;
                    let k1_ds = (k1.v[c] - k0.v[c]) * b_ip + (nx.v[c] - k1.v[c]) * b_in;
                    let h2 = if self.kind == Kind::Vec {
                        t2 * 3.0 - (t3 + t3)
                    } else {
                        t3 * -2.0 - t2 * -3.0
                    };
                    let h3 = (t3 - (t2 + t2)) + te;
                    out[c] = h2 * k1.v[c] + (1.0 - h2) * k0.v[c] + h3 * k0_dd + (t3 - t2) * k1_ds;
                }
                out
            }
            Kind::Quat => {
                let q = |k: &Key| Quat(k.v[0], k.v[1], k.v[2], k.v[3]);
                let te = ease(k0.ease_from, k1.ease_to, t);
                let (a, b) = quat_tangents(p, k0, k1, q(p), q(k0), q(k1));
                let r = Quat::squad(q(k0), a, b, q(k1), te);
                [r.0, r.1, r.2, r.3]
            }
        }
    }
}

/// FUN_00448c90: both inner quadrangle points come from the key before the
/// span, as in the exe.
fn quat_tangents(pk: &Key, k0k: &Key, k1k: &Key, p: Quat, k0: Quat, k1: Quat) -> (Quat, Quat) {
    let flip = |o: Quat| {
        if o.cosine(k0) < 0.0 { Quat(-o.0, -o.1, -o.2, o.3) } else { o }
    };
    let l30 = if k0.3 <= 6.283_175_5 { flip(p).log_between(k0) } else { k0.log() };
    let l20 = if k1.3 <= 6.283_175_5 { flip(k1).log_between(k0) } else { k1.log() };
    let f2 = (k1k.frame - pk.frame) as f32 * 0.5;
    let f4 = (k1k.frame - k0k.frame) as f32 / f2;
    let f2b = (k0k.frame - pk.frame) as f32 / f2;
    let f3 = 1.0 - k0k.cont;
    let c = k0k.cont.abs();
    let f5 = (c + f2b) - c * f2b;
    let f2c = (c + f4) - c * f4;
    let f1 = (1.0 - k0k.tens) * 0.5;
    let f4b = f3 * f1;
    let f6 = 1.0 - k0k.bias;
    let f1b = (2.0 - f3) * f1;
    let l20a = [l20.0, l20.1, l20.2, l20.3];
    let l30a = [l30.0, l30.1, l30.2, l30.3];
    let mut a = [0.0f32; 4];
    let mut b = [0.0f32; 4];
    for i in 0..4 {
        a[i] = ((f2c * f4b * f6 - 1.0) * l20a[i] + f2c * f1b * (2.0 - f6) * l30a[i]) * 0.5;
        b[i] = (-(f5 * f1b * f6) * l20a[i] + (1.0 - f5 * f4b * (2.0 - f6)) * l30a[i]) * 0.5;
    }
    let ea = Quat(a[0], a[1], a[2], a[3]).exp();
    let eb = Quat(b[0], b[1], b[2], b[3]).exp();
    (k0.mul(ea), k0.mul(eb))
}

// ---------------------------------------------------------------- 3DS file

#[derive(Clone, Debug, Default)]
pub struct Material {
    pub name: String,
    /// +0x18: diffuse from chunk 0xa020 (24-bit).
    pub diffuse: [f32; 3],
    /// +0x24: 1 flat, 2 Gouraud (chunk 0xa100).
    pub shading: i32,
    /// +0x48 flags: 2 two-sided, 8 second map.
    pub flags: u32,
    pub tex1: Option<String>,
    pub tex2: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Face {
    pub v: [u16; 3],
    pub flags: u16,
    pub material: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub name: String,
    pub verts: Vec<V3>,
    pub uvs: Vec<[f32; 2]>,
    pub faces: Vec<Face>,
    /// Origin of chunk 0x4160 (swapped), subtracted from the vertices.
    pub pivot_origin: V3,
}

#[derive(Clone, Debug, Default)]
pub struct Camera {
    pub name: String,
    pub pos: V3,
    pub target: V3,
    pub roll: f32,
    pub lens: f32,
    pub near: f32,
    pub far: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Light {
    pub name: String,
    pub pos: V3,
    pub color: [f32; 3],
    pub range: f32,
    pub mult: f32,
}

/// Keyframer record (0x40 bytes, FUN_00446490), one per named object plus
/// "Target" and instance dummies.
#[derive(Clone, Debug)]
pub struct Rec {
    pub name: String,
    pub obj: Obj,
    /// +0x18 node id (b030), +0x1a parent id, +0x1c target id.
    pub id: u16,
    pub parent: u16,
    pub target: u16,
    pub pos: Option<Track>,
    pub rot: Option<Track>,
    pub fov: Option<Track>,
    pub roll: Option<Track>,
    /// Kept in the file's list (records b010 makes for unknown names are not).
    pub listed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Obj {
    None,
    Mesh(usize),
    Camera(usize),
    Light(usize),
    /// A camera target or instance dummy node, by name.
    Dummy,
}

#[derive(Clone, Debug, Default)]
pub struct File {
    /// All in definition order; the exe's lists are newest-first.
    pub materials: Vec<Material>,
    pub meshes: Vec<Mesh>,
    pub cameras: Vec<Camera>,
    pub lights: Vec<Light>,
    pub recs: Vec<Rec>,
    pub frames: u32,
    pub fog: Option<[f32; 3]>,
    pub fog_on: bool,
}

impl File {
    /// FUN_004483d0: newest listed record with that node id.
    pub fn rec_by_id(&self, id: u16) -> Option<usize> {
        self.recs.iter().rposition(|r| r.listed && r.id == id)
    }
    /// FUN_00448360.
    pub fn rec_by_name(&self, name: &str) -> Option<usize> {
        self.recs.iter().rposition(|r| r.listed && r.name == name)
    }
}

struct R<'a> {
    d: &'a [u8],
    p: usize,
}

impl R<'_> {
    fn u8(&mut self) -> u8 {
        let v = self.d.get(self.p).copied().unwrap_or(0);
        self.p += 1;
        v
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes([self.u8(), self.u8()])
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes([self.u8(), self.u8(), self.u8(), self.u8()])
    }
    fn f32(&mut self) -> f32 {
        f32::from_bits(self.u32())
    }
    fn v3(&mut self) -> V3 {
        V3(self.f32(), self.f32(), self.f32())
    }
    fn cstr(&mut self) -> String {
        let mut s = vec![];
        loop {
            let c = self.u8();
            if c == 0 || self.p > self.d.len() {
                break;
            }
            s.push(c);
        }
        String::from_utf8_lossy(&s).into_owned()
    }
}

#[derive(Default)]
struct St {
    name: String,
    mtl: Option<usize>,
    rec: Option<usize>,
    verts: Vec<V3>,
    uvs: Vec<[f32; 2]>,
    faces: Vec<Face>,
    /// DAT_00488d34: the last 0x4160 origin read; never reset.
    origin: V3,
    color: [f32; 3],
    near: f32,
    far: f32,
    mult: f32,
    hier: u16,
    in_target: bool,
}

pub fn load(data: &[u8]) -> Result<File, Error> {
    let mut f = File::default();
    let mut st = St::default();
    let mut r = R { d: data, p: 0 };
    chunks(&mut r, data.len(), &mut f, &mut st);
    if f.meshes.is_empty() && f.cameras.is_empty() {
        return Err("3ds: nothing loaded".into());
    }
    Ok(f)
}

fn chunks(r: &mut R, end: usize, f: &mut File, st: &mut St) {
    while r.p + 6 <= end {
        let start = r.p;
        let id = r.u16();
        let len = r.u32() as usize;
        let cend = (start + len).min(end).max(r.p);
        chunk(r, id, start, cend, f, st);
        r.p = cend;
        if len < 6 {
            break;
        }
    }
}

fn track_header(r: &mut R, k: &mut Key) {
    // FUN_004479d0: the frame was read as 16 bits, so the flags land in the
    // upper half of this 32-bit read.
    let flags = r.u32();
    for i in 0..32 {
        let bit = (1u32 << i) & flags;
        if bit == 0 {
            continue;
        }
        let v = r.f32();
        match bit {
            0x10000 => k.tens = v,
            0x20000 => k.cont = v,
            0x40000 => k.bias = v,
            0x80000 => k.ease_to = v,
            0x100000 => k.ease_from = v,
            _ => {}
        }
    }
}

fn new_rec(f: &mut File, name: String, obj: Obj, listed: bool) -> usize {
    f.recs.push(Rec {
        name,
        obj,
        id: 0xfffe,
        parent: 0xffff,
        target: 0xffff,
        pos: None,
        rot: None,
        fov: None,
        roll: None,
        listed,
    });
    f.recs.len() - 1
}

fn chunk(r: &mut R, id: u16, start: usize, end: usize, f: &mut File, st: &mut St) {
    match id {
        0x4d4d | 0x3d3d | 0xb000 | 0xb002 | 0xb005 | 0xb003 => chunks(r, end, f, st),
        0x2200 => {
            // FUN_00446780: near, near density, far, far density, then colour.
            r.p += 16;
            st.color = [0.5, 0.5, 0.5];
            chunks(r, end, f, st);
            f.fog = Some(st.color);
        }
        0x2201 => f.fog_on = true,
        0x0010 => st.color = [r.f32(), r.f32(), r.f32()],
        0xafff => {
            f.materials.push(Material { shading: 2, ..Default::default() });
            st.mtl = Some(f.materials.len() - 1);
            chunks(r, end, f, st);
        }
        0xa000 => {
            let n = r.cstr();
            if let Some(m) = st.mtl {
                f.materials[m].name = n;
            }
        }
        0xa020 => {
            // FUN_004468f0: skips the colour chunk header, reads 3 bytes.
            r.p = start + 6 + 6;
            let c = [r.u8(), r.u8(), r.u8()];
            if let Some(m) = st.mtl {
                f.materials[m].diffuse = c.map(|v| v as f32 * 0.003_921_569);
            }
        }
        0xa200 | 0xa33a => {
            st.name.clear();
            chunks(r, end, f, st);
            if let Some(m) = st.mtl {
                let name = std::mem::take(&mut st.name);
                if id == 0xa200 {
                    f.materials[m].tex1 = Some(name);
                } else {
                    f.materials[m].tex2 = Some(name);
                    f.materials[m].flags |= 8;
                }
            }
        }
        0xa300 => st.name = r.cstr(),
        0xa081 => {
            if let Some(m) = st.mtl {
                f.materials[m].flags |= 2;
            }
        }
        0xa100 => {
            let s = r.u8();
            if let Some(m) = st.mtl {
                f.materials[m].shading = if s == 1 { 1 } else { 2 };
            }
        }
        0x4000 => {
            // FUN_00446b10: a record for every named object.
            let name = r.cstr();
            let i = new_rec(f, name, Obj::None, true);
            st.rec = Some(i);
            chunks(r, end, f, st);
        }
        0x4100 => {
            st.verts.clear();
            st.uvs.clear();
            st.faces.clear();
            chunks(r, end, f, st);
            let origin = st.origin;
            let name = st.rec.map(|i| f.recs[i].name.clone()).unwrap_or_default();
            let mesh = Mesh {
                name,
                verts: st.verts.iter().map(|&v| v - origin).collect(),
                uvs: std::mem::take(&mut st.uvs),
                faces: std::mem::take(&mut st.faces),
                pivot_origin: origin,
            };
            f.meshes.push(mesh);
            if let Some(i) = st.rec {
                f.recs[i].obj = Obj::Mesh(f.meshes.len() - 1);
            }
        }
        0x4110 => {
            let n = r.u16() as usize;
            st.verts = (0..n).map(|_| swap(r.v3())).collect();
        }
        0x4120 => {
            let n = r.u16() as usize;
            st.faces = (0..n)
                .map(|_| {
                    let (a, b, c, fl) = (r.u16(), r.u16(), r.u16(), r.u16());
                    Face { v: [a, b, c], flags: fl, material: None }
                })
                .collect();
            chunks(r, end, f, st);
        }
        0x4130 => {
            // FUN_00447420: newest material with the name.
            let name = r.cstr();
            if let Some(m) = f.materials.iter().rposition(|m| m.name == name) {
                let n = r.u16();
                for _ in 0..n {
                    let i = r.u16() as usize;
                    if let Some(face) = st.faces.get_mut(i) {
                        face.material = Some(m);
                    }
                }
            }
        }
        0x4140 => {
            let n = r.u16() as usize;
            st.uvs = (0..n).map(|_| [r.f32(), r.f32()]).collect();
        }
        0x4160 => {
            // FUN_00446590: four rows, each swapped; only the origin is used.
            let mut rows = [V3::ZERO; 4];
            for row in &mut rows {
                *row = swap(r.v3());
            }
            st.origin = rows[3];
        }
        0x4700 => {
            // FUN_00446bb0: position and target are not used, near stays 1.
            let pos = swap(r.v3());
            let target = swap(r.v3());
            let roll = r.f32();
            let lens = r.f32();
            st.near = 0.0;
            st.far = 1000.0;
            chunks(r, end, f, st);
            let name = st.rec.map(|i| f.recs[i].name.clone()).unwrap_or_default();
            f.cameras.push(Camera { name, pos, target, roll, lens, near: 1.0, far: st.far });
            if let Some(i) = st.rec {
                f.recs[i].obj = Obj::Camera(f.cameras.len() - 1);
            }
        }
        0x4720 => {
            st.near = r.f32();
            st.far = r.f32();
        }
        0x4600 => {
            // FUN_00446d30: the position gets the last local-axis origin added.
            let pos = swap(r.v3());
            st.far = 300.0;
            st.near = 100.0;
            st.color = [1.0, 1.0, 1.0];
            st.mult = 2.2;
            chunks(r, end, f, st);
            let name = st.rec.map(|i| f.recs[i].name.clone()).unwrap_or_default();
            f.lights.push(Light {
                name,
                pos: pos + st.origin,
                color: st.color,
                range: st.far,
                mult: st.mult * 1.8,
            });
            if let Some(i) = st.rec {
                f.recs[i].obj = Obj::Light(f.lights.len() - 1);
            }
        }
        0x4659 => st.near = r.f32(),
        0x465a => st.far = r.f32(),
        0x465b => st.mult = r.f32(),
        0xb008 => {
            let _start = r.u32();
            f.frames = r.u32();
        }
        0xb004 => {
            // FUN_004475b0: a camera target becomes a "Target" dummy.
            let i = new_rec(f, "Target".into(), Obj::Dummy, true);
            st.rec = Some(i);
            st.in_target = true;
            chunks(r, end, f, st);
            st.in_target = false;
        }
        0xb030 => st.hier = r.u16(),
        0xb010 => {
            let name = r.cstr();
            let _f1 = r.u16();
            let _f2 = r.u16();
            let parent = r.u16();
            if !st.in_target {
                // FUN_00447790: the newest listed record of that name, else a
                // record that is never linked into the scene.
                st.rec = Some(match f.rec_by_name(&name) {
                    Some(i) => i,
                    None => new_rec(f, name, Obj::None, false),
                });
            }
            if let Some(i) = st.rec {
                let rec = &mut f.recs[i];
                rec.id = st.hier;
                rec.parent = parent;
                if matches!(rec.obj, Obj::Camera(_)) {
                    rec.target = st.hier.wrapping_sub(1);
                }
            }
        }
        0xb011 => {
            // FUN_004476c0: an instance gets its own record and dummy node.
            let name = r.cstr();
            st.rec = Some(new_rec(f, name, Obj::Dummy, true));
        }
        0xb013 => {
            // FUN_00447ea0: mesh vertices move by the pivot.
            let p = swap(r.v3());
            if let Some(i) = st.rec
                && let Obj::Mesh(m) = f.recs[i].obj
            {
                for v in &mut f.meshes[m].verts {
                    *v = *v - p;
                }
            }
        }
        0xb020 | 0xb021 | 0xb023 | 0xb024 => {
            let Some(i) = st.rec else { return };
            // Rotation, FOV and roll tracks need an object (FUN_00447a80).
            if id != 0xb020 && f.recs[i].obj == Obj::None {
                return;
            }
            r.p = start + 6 + 10;
            let n = r.u32();
            let kind = match id {
                0xb020 => Kind::Vec,
                0xb021 => Kind::Quat,
                _ => Kind::Scalar,
            };
            let mut t = Track::new(kind);
            let mut acc = Quat::IDENTITY;
            let mut first = true;
            for _ in 0..n {
                let mut k = Key { frame: r.u16() as i32, ..Default::default() };
                track_header(r, &mut k);
                match id {
                    0xb020 => {
                        let v = swap(r.v3());
                        k.v = [v.0, v.1, v.2, 0.0];
                    }
                    0xb021 => {
                        let angle = r.f32();
                        let axis = swap(r.v3());
                        if first {
                            first = false;
                        } else {
                            acc = Quat::axis_angle(axis, angle).mul(acc);
                        }
                        k.v = [acc.0, acc.1, acc.2, acc.3];
                    }
                    // FUN_00447d70 turns roll degrees into negative radians;
                    // FOV stays in degrees (FUN_00447c50).
                    0xb024 => k.v = [r.f32() * -0.017_453_294, 0.0, 0.0, 0.0],
                    _ => k.v = [r.f32(), 0.0, 0.0, 0.0],
                }
                t.insert(k);
            }
            let rec = &mut f.recs[i];
            match id {
                0xb020 => rec.pos = Some(t),
                0xb021 => rec.rot = Some(t),
                0xb023 => rec.fov = Some(t),
                _ => rec.roll = Some(t),
            }
        }
        _ => {}
    }
}
