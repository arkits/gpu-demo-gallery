//! Softimage DKit "tinyFile" binaries as Matrox.exe reads them (D:\Projects\Matrox\Gdk):
//! big-endian, a 0x58-byte header, then an optional PROT table giving each record type's
//! field order, then the root tag. Without PROT each field is preceded by its id. Ids with
//! a high byte are skipped by that many bytes (0xff: a u32 length follows), as 0x40dab0.
use std::collections::HashMap;

use crate::Error;

pub struct Reader<'a> {
    d: &'a [u8],
    pub at: usize,
    prot: HashMap<u16, Vec<u16>>,
}

pub type R<T> = Result<T, Error>;

impl<'a> Reader<'a> {
    /// Reads the header and PROT; leaves `at` on the root tag.
    pub fn open(d: &'a [u8]) -> R<(Self, [u8; 4])> {
        if d.len() < 0x5c || d[..3] != [0x53, 0x80, 0xf6] {
            return Err("not a Softimage tinyFile".into());
        }
        let mut r = Self {
            d,
            at: 0x58,
            prot: HashMap::new(),
        };
        if r.bytes(4)? == b"PROT" {
            loop {
                let t = r.u16()?;
                if t == 0 {
                    break;
                }
                let n = r.u16()?;
                let ids = (0..n).map(|_| r.u16()).collect::<R<Vec<_>>>()?;
                r.prot.insert(t, ids);
            }
        } else {
            r.at = 0x58;
        }
        let tag = r.bytes(4)?.try_into()?;
        Ok((r, tag))
    }

    /// A reader over a file without header (streamed fields from `at`).
    pub fn plain(d: &'a [u8], at: usize) -> Self {
        Self {
            d,
            at,
            prot: HashMap::new(),
        }
    }

    pub fn kind(d: &[u8]) -> u8 {
        d.get(3).copied().unwrap_or(0)
    }

    pub fn len(&self) -> usize {
        self.d.len()
    }

    pub fn bytes(&mut self, n: usize) -> R<&'a [u8]> {
        let b = self
            .d
            .get(self.at..self.at + n)
            .ok_or("tinyFile cut short")?;
        self.at += n;
        Ok(b)
    }
    pub fn u16(&mut self) -> R<u16> {
        Ok(u16::from_be_bytes(self.bytes(2)?.try_into()?))
    }
    pub fn i16(&mut self) -> R<i16> {
        Ok(self.u16()? as i16)
    }
    pub fn i32(&mut self) -> R<i32> {
        Ok(i32::from_be_bytes(self.bytes(4)?.try_into()?))
    }
    pub fn u32(&mut self) -> R<u32> {
        Ok(self.i32()? as u32)
    }
    pub fn f32(&mut self) -> R<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn f3(&mut self) -> R<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    pub fn cstr(&mut self) -> R<String> {
        let rest = self.d.get(self.at..).ok_or("tinyFile cut short")?;
        let n = rest.iter().position(|&b| b == 0).ok_or("unended string")?;
        let s = rest[..n].iter().map(|&b| b as char).collect();
        self.at += n + 1;
        Ok(s)
    }

    /// Field ids of a record of type `t`, in turn, ending at 0.
    pub fn fields(&mut self, t: u16) -> R<Fields> {
        Ok(match self.prot.get(&t) {
            Some(ids) => Fields::Listed(ids.clone(), 0),
            None => Fields::Tagged,
        })
    }

    pub fn next(&mut self, f: &mut Fields) -> R<u16> {
        match f {
            Fields::Listed(ids, i) => {
                let id = ids.get(*i).copied().unwrap_or(0);
                *i += 1;
                Ok(id)
            }
            Fields::Tagged => self.u16(),
        }
    }

    /// Skips a field this reader does not know, by the size in its id.
    pub fn skip(&mut self, id: u16) -> R<()> {
        match id >> 8 {
            0 => Err(format!("unknown field {id:#x} at {:#x}", self.at).into()),
            0xff => {
                let n = self.u32()? as usize;
                self.bytes(n).map(|_| ())
            }
            n => self.bytes(n as usize).map(|_| ()),
        }
    }
}

pub enum Fields {
    Listed(Vec<u16>, usize),
    Tagged,
}

/// Loops over the fields of a record: `fields!(r, type, id => { ... })`.
macro_rules! fields {
    ($r:expr, $t:expr, $id:ident => $body:block) => {{
        let mut f = $r.fields($t)?;
        loop {
            let $id = $r.next(&mut f)?;
            if $id == 0 {
                break;
            }
            $body
        }
    }};
}

// ---------------------------------------------------------------- models

#[derive(Debug, Clone, Default)]
pub struct Node {
    /// Vertex index in the low 16 bits; colour nibbles A R G B above (0x413b60).
    pub word: u32,
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

#[derive(Debug, Clone, Default)]
pub struct Polygon {
    pub normal: [f32; 3],
    pub nodes: Vec<Node>,
    pub material: i16,
}

#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub vertices: Vec<[f32; 3]>,
    pub polygons: Vec<Polygon>,
}

/// A key of a spline (0x427bc0): field 1 the previous handle (+0), 2 the point (+0xc),
/// 3 the next handle (+0x18).
#[derive(Debug, Clone, Default)]
pub struct ControlPoint {
    pub prev: [f32; 3],
    pub p: [f32; 3],
    pub next: [f32; 3],
}

#[derive(Debug, Clone, Default)]
pub struct Spline {
    /// 1 = cardinal, the only kind the demo draws paths on (0x4521d0).
    pub kind: i16,
    pub closed: i16,
    pub step: i16,
    pub tension: f32,
    pub points: Vec<ControlPoint>,
}

#[derive(Debug, Clone, Default)]
pub struct Texture {
    /// Picture path; the last part names the .pic.
    pub picture: String,
    pub name: String,
    pub method: i16,
    pub repeat: [i16; 2],
    pub scale: [f32; 2],
    pub offset: [f32; 2],
    /// Field 0xf: non-zero makes the texture blend by its alpha (si_Texture 0x4528d0).
    pub blend: f32,
    pub raw: HashMap<u16, u32>,
}

#[derive(Debug, Clone, Default)]
pub struct Material {
    pub name: String,
    pub shading: i16,
    pub ambient: [f32; 3],
    pub diffuse: [f32; 3],
    pub specular: [f32; 3],
    pub textures: Vec<Texture>,
    /// Named textures, resolved by the scene's relations.
    pub texture_names: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Model {
    pub name: String,
    /// 0 null, 4 mesh, 6 spline...
    pub kind: i16,
    pub mesh: Option<Mesh>,
    pub spline: Option<Spline>,
    pub scale: [f32; 3],
    pub rotation: [f32; 3],
    pub translation: [f32; 3],
    pub materials: Vec<Material>,
    pub material_names: Vec<String>,
    pub children: Vec<Model>,
}

fn mesh(r: &mut Reader, order: Option<&[u16]>) -> R<Mesh> {
    let mut m = Mesh::default();
    let mut f = match order {
        Some(o) => Fields::Listed(o.to_vec(), 0),
        None => r.fields(8)?,
    };
    loop {
        let id = r.next(&mut f)?;
        if id == 0 {
            break;
        }
        match id {
            1 | 6 => {
                r.i16()?;
            }
            2 => {
                r.i32()?;
            }
            3 | 7 => {
                let n = if id == 3 { r.i16()? as i32 } else { r.i32()? };
                for _ in 0..n {
                    let mut p = [0.0; 3];
                    fields!(r, 12, g => {
                        match g {
                            1 => p = r.f3()?,
                            4 => { r.i16()?; }
                            _ => r.skip(g)?,
                        }
                    });
                    m.vertices.push(p);
                }
            }
            4 | 8 => {
                let n = if id == 4 { r.i16()? as i32 } else { r.i32()? };
                for _ in 0..n {
                    let mut p = Polygon::default();
                    fields!(r, 10, g => {
                        match g {
                            1 => p.normal = r.f3()?,
                            2 => {
                                for _ in 0..r.i16()? {
                                    let mut nd = Node::default();
                                    fields!(r, 11, q => {
                                        match q {
                                            1 => nd.word = r.i16()? as i32 as u32,
                                            3 => nd.word = r.u32()?,
                                            2 => nd.normal = r.f3()?,
                                            4 => nd.uv = [r.f32()?, r.f32()?],
                                            0x405 => {
                                                let b = r.bytes(4)?;
                                                let n = |x: u8| u32::from(x >> 4);
                                                nd.word |= ((n(b[0]) << 12)
                                                    | (n(b[3]) << 8)
                                                    | (n(b[2]) << 4)
                                                    | n(b[1]))
                                                    << 16;
                                            }
                                            _ => r.skip(q)?,
                                        }
                                    });
                                    p.nodes.push(nd);
                                }
                            }
                            3 => p.material = r.i16()?,
                            4 => { r.i16()?; }
                            _ => r.skip(g)?,
                        }
                    });
                    m.polygons.push(p);
                }
            }
            5 | 9 => {
                let n = if id == 5 { r.i16()? as i32 } else { r.i32()? };
                for _ in 0..n {
                    fields!(r, 9, g => {
                        match g {
                            1 => { r.i16()?; r.i16()?; }
                            3 => { r.i16()?; }
                            4 => { r.i32()?; r.i32()?; }
                            _ => r.skip(g)?,
                        }
                    });
                }
            }
            _ => r.skip(id)?,
        }
    }
    Ok(m)
}

fn spline(r: &mut Reader) -> R<Spline> {
    let mut s = Spline::default();
    fields!(r, 3, id => {
        match id {
            1 => s.kind = r.i16()?,
            2 => {
                for _ in 0..r.i16()? {
                    let p = r.f3()?;
                    s.points.push(ControlPoint { p, ..Default::default() });
                }
            }
            3 => s.closed = r.i16()?,
            4 => s.tension = r.f32()?,
            5 => s.step = r.i16()?,
            6 => { r.i16()?; }
            7 => {
                for _ in 0..r.i16()? {
                    let mut cp = ControlPoint::default();
                    fields!(r, 18, g => {
                        match g {
                            1 => cp.prev = r.f3()?,
                            2 => cp.p = r.f3()?,
                            3 => cp.next = r.f3()?,
                            4..=6 => { r.i16()?; }
                            _ => r.skip(g)?,
                        }
                    });
                    s.points.push(cp);
                }
            }
            8 => { r.cstr()?; }
            _ => r.skip(id)?,
        }
    });
    Ok(s)
}

pub fn texture(r: &mut Reader) -> R<Texture> {
    let mut t = Texture {
        scale: [1.0, 1.0],
        repeat: [1, 1],
        ..Default::default()
    };
    fields!(r, 14, id => {
        match id {
            1 => t.picture = r.cstr()?,
            0x32 => t.name = r.cstr()?,
            2 => t.method = r.i16()?,
            3 => t.repeat[0] = r.i16()?,
            4 => t.repeat[1] = r.i16()?,
            5 => t.scale[0] = r.f32()?,
            6 => t.scale[1] = r.f32()?,
            7 => t.offset[0] = r.f32()?,
            8 => t.offset[1] = r.f32()?,
            0xf => t.blend = r.f32()?,
            9 | 10 | 0x13 | 0x15 | 0x1a | 0x1b | 0x1c | 0x1e | 0x1f | 0x23 | 0x25 => {
                let v = r.i16()?;
                t.raw.insert(id, v as u16 as u32);
            }
            0xb..=0xe | 0x10 | 0x11 | 0x12 | 0x14 | 0x1d => {
                let v = r.u32()?;
                t.raw.insert(id, v);
            }
            0x16..=0x19 => { r.i16()?; r.i16()?; }
            0x20..=0x22 => { r.f3()?; }
            0x24 => prop(r)?,
            _ => r.skip(id)?,
        }
    });
    Ok(t)
}

fn prop(r: &mut Reader) -> R<()> {
    fields!(r, 0x1c, g => {
        match g {
            1 => { r.cstr()?; }
            2..=4 => { r.i32()?; }
            _ => r.skip(g)?,
        }
    });
    Ok(())
}

fn tex3d(r: &mut Reader) -> R<()> {
    fields!(r, 15, id => {
        match id {
            1 => { r.cstr()?; }
            2 | 3 => { r.i16()?; }
            4..=6 | 10 | 0xe..=0x15 | 0x1b | 0x1c => { r.i32()?; }
            7..=9 | 0xb..=0xd => { r.f3()?; }
            0x16..=0x1a => { r.bytes(16)?; }
            _ => r.skip(id)?,
        }
    });
    Ok(())
}

pub fn material(r: &mut Reader) -> R<Material> {
    let mut m = Material::default();
    fields!(r, 13, id => {
        match id {
            1 => m.name = r.cstr()?,
            2 => m.shading = r.i16()?,
            3 => m.ambient = r.f3()?,
            4 => m.diffuse = r.f3()?,
            5 => m.specular = r.f3()?,
            6 | 7 | 0xb | 0xd => { r.f32()?; }
            8 | 10 | 0xf => { r.i32()?; }
            9 => { r.f3()?; }
            0xe | 0x12 => { r.i16()?; }
            0x10 | 0x11 => {
                for _ in 0..r.i16()? {
                    if r.i16()? == 0 {
                        if id == 0x10 {
                            m.textures.push(texture(r)?);
                        } else {
                            tex3d(r)?;
                        }
                    } else {
                        m.texture_names.push(r.cstr()?);
                    }
                }
            }
            0x13 | 0x14 => { r.i32()?; }
            0x15..=0x17 => prop(r)?,
            _ => r.skip(id)?,
        }
    });
    Ok(m)
}

/// A model and the siblings that follow it (each sibling's field 11 reads the next).
fn node(r: &mut Reader) -> R<Vec<Model>> {
    let mut n = Model {
        scale: [1.0; 3],
        ..Default::default()
    };
    let mut next = Vec::new();
    fields!(r, 5, id => {
        match id {
            1 => n.name = r.cstr()?,
            2 => n.kind = r.i16()?,
            3 => match n.kind {
                4 => n.mesh = Some(mesh(r, None)?),
                6 => n.spline = Some(spline(r)?),
                -1 | 0 | 3 | 5 => {}
                k => return Err(format!("model type {k} at {:#x}", r.at).into()),
            },
            4 => n.scale = r.f3()?,
            5 => n.rotation = r.f3()?,
            6 => n.translation = r.f3()?,
            7 => {
                for _ in 0..r.i16()? {
                    if r.i16()? == 0 {
                        n.materials.push(material(r)?);
                    } else {
                        n.material_names.push(r.cstr()?);
                    }
                }
            }
            8 => {
                for _ in 0..r.i16()? {
                    if r.i16()? == 0 { texture(r)?; } else { r.cstr()?; }
                }
            }
            9 => {
                for _ in 0..r.i16()? {
                    if r.i16()? == 0 { tex3d(r)?; } else { r.cstr()?; }
                }
            }
            10 => {
                if r.i16()? != 0 {
                    n.children = node(r)?;
                }
            }
            11 => {
                if r.i16()? != 0 {
                    next = node(r)?;
                }
            }
            0xd => {
                let t = r.i16()?;
                match t {
                    1 => { r.i32()?; r.i32()?; r.f3()?; }
                    2 | 0xc => { if r.i16()? != 0 { r.f3()?; } }
                    _ => {}
                }
            }
            0xe => {
                if r.i16()? != 0 {
                    r.i16()?;
                    fields!(r, 19, g => {
                        match g { 1..=7 => { r.i32()?; } _ => r.skip(g)? }
                    });
                }
            }
            0xf | 0x11 => {
                r.i16()?;
                if r.i16()? != 0 {
                    return Err(format!("model field {id:#x} with content at {:#x}", r.at).into());
                }
            }
            0x12 | 12 | 0x10 | 0x17 | 0x18 => { r.i16()?; }
            0x13 => {
                if r.i16()? != 0 {
                    fields!(r, 20, g => {
                        match g { 1 => { r.f3()?; } _ => r.skip(g)? }
                    });
                }
            }
            0x14 => { if r.i16()? != 0 { r.i32()?; r.i32()?; r.f3()?; } }
            0x15 => {
                for _ in 0..r.i16()? {
                    let mut count = 0;
                    fields!(r, 23, g => {
                        match g {
                            1 => { r.cstr()?; }
                            2 => count = r.i32()?,
                            3 => {
                                let each = if n.kind == 2 { 2 } else { 1 };
                                for _ in 0..count * each { r.i32()?; }
                            }
                            4 => { r.i32()?; }
                            _ => r.skip(g)?,
                        }
                    });
                }
            }
            0x16 => {
                for _ in 0..r.i16()? {
                    r.bytes(4)?;
                    let size = r.u32()? as usize;
                    r.bytes(size)?;
                }
            }
            0x19 => { if r.i16()? != 0 { for _ in 0..9 { r.f32()?; } } }
            _ => r.skip(id)?,
        }
    });
    next.insert(0, n);
    Ok(next)
}

/// An .hrc: the root model and its tree. Siblings of a child come in field 11 of that
/// child; they are gathered into `children` here.
pub fn hrc(d: &[u8]) -> R<Model> {
    let (mut r, tag) = Reader::open(d)?;
    if &tag != b"HRCH" {
        return Err("not a model file".into());
    }
    let mut chain = node(&mut r)?;
    if chain.len() != 1 {
        return Err("root model has a sibling".into());
    }
    Ok(chain.remove(0))
}

/// A .mtr file: one material.
pub fn mtr(d: &[u8]) -> R<Material> {
    let (mut r, tag) = Reader::open(d)?;
    if &tag != b"MTRL" {
        return Err("not a material file".into());
    }
    material(&mut r)
}

/// A .txt file: one 2D texture.
pub fn txt(d: &[u8]) -> R<Texture> {
    let (mut r, tag) = Reader::open(d)?;
    if &tag != b"TXMP" {
        return Err("not a texture file".into());
    }
    texture(&mut r)
}

/// A .shp: the base mesh then shape keys, each after field 12 and a float (frames).
pub fn shp(d: &[u8]) -> R<Vec<Mesh>> {
    let (mut r, tag) = Reader::open(d)?;
    if &tag != b"MESH" {
        return Err("not a shape file".into());
    }
    let order = [7, 8, 9, 0];
    if r.i16()? != -2 || r.i16()? != 0 || r.i16()? != 12 {
        return Err("unknown shape header".into());
    }
    r.f32()?;
    let _base = mesh(&mut r, Some(&order))?;
    let mut keys = Vec::new();
    for _ in 0..r.i16()? {
        if r.i16()? != 12 {
            return Err("unknown shape key".into());
        }
        r.f32()?;
        keys.push(mesh(&mut r, Some(&order))?);
    }
    if r.at != r.len() {
        return Err("shape file has extra bytes".into());
    }
    Ok(keys)
}

// ---------------------------------------------------------------- lights, cameras

/// An animatable value: u16 1 then the value(s) (0x498a50, 0x498b20).
fn value(r: &mut Reader, n: usize) -> R<Option<Vec<f32>>> {
    if r.i16()? != 1 {
        return Ok(None);
    }
    (0..n).map(|_| r.f32()).collect::<R<Vec<_>>>().map(Some)
}

/// A point value: u16 1 then 3 floats, or 3 then a u16 and a name (0x498c10).
fn point(r: &mut Reader) -> R<Option<[f32; 3]>> {
    match r.i16()? {
        1 => Ok(Some(r.f3()?)),
        3 => {
            r.i16()?;
            r.cstr()?;
            Ok(None)
        }
        _ => Ok(None),
    }
}

#[derive(Debug, Clone, Default)]
pub struct Light {
    pub name: String,
    pub kind: i16,
    pub color: [f32; 3],
    pub position: [f32; 3],
    pub interest: [f32; 3],
    /// Fields 4 and 5 (+0x24, +0x28): si_Light's inner and outer radius (0x447fb0).
    pub falloff: [f32; 2],
}

/// A .lig file (LightBinaryRead 0x48e7f0), the fields the demo uses.
pub fn lig(d: &[u8]) -> R<Light> {
    let mut r = Reader::plain(d, 0x58);
    let mut l = Light::default();
    let mut kind22 = 0;
    loop {
        let id = r.u16()?;
        match id {
            0 => break,
            1 => l.name = r.cstr()?,
            2 => l.kind = r.i16()?,
            3 => {
                if let Some(v) = value(&mut r, 3)? {
                    l.color = [v[0], v[1], v[2]];
                }
            }
            4 | 5 => {
                if let Some(v) = value(&mut r, 1)? {
                    l.falloff[usize::from(id == 5)] = v[0];
                }
            }
            6 | 0xb | 0xf | 0x14 | 0x15 => {
                value(&mut r, 1)?;
            }
            7 => {
                if let Some(p) = point(&mut r)? {
                    l.position = p;
                }
            }
            8 => {
                if let Some(p) = point(&mut r)? {
                    l.interest = p;
                }
            }
            9 | 10 => {
                value(&mut r, 1)?;
            }
            0xc..=0xe | 0x10..=0x13 => {
                r.i16()?;
            }
            0x16 | 0x17 => {
                r.i16()?;
                r.i16()?;
            }
            0x18 => {
                r.cstr()?;
            }
            0x1f => kind22 = r.i32()?,
            0x19 | 0x1a | 0x1c | 0x1e | 0x20 | 0x21 | 0x23 | 0x27 => {
                r.u32()?;
            }
            0x1b => {
                r.i16()?;
            }
            0x24 | 0x25 => {
                value(&mut r, 3)?;
            }
            0x26 => {
                for _ in 0..16 {
                    value(&mut r, 1)?;
                }
            }
            0x1d => {
                // A property record, its four fields in turn (0x412eb0).
                r.cstr()?;
                r.bytes(12)?;
            }
            0x22 => match kind22 {
                0 => {
                    for _ in 0..4 {
                        value(&mut r, 3)?;
                    }
                }
                1 => {
                    value(&mut r, 1)?;
                }
                2 => {
                    value(&mut r, 3)?;
                    value(&mut r, 1)?;
                }
                _ => {}
            },
            // The reader goes on to the next id (0x48e7f0 has no default).
            _ => {}
        }
    }
    Ok(l)
}

#[derive(Debug, Clone, Default)]
pub struct Camera {
    pub position: [f32; 3],
    pub interest: [f32; 3],
    pub near: f32,
    pub far: f32,
    /// Field 0xc, radians: the horizontal field of view.
    pub fov: f32,
}

/// A .cam file (CameraBinaryRead 0x48df00).
pub fn cam(d: &[u8]) -> R<Camera> {
    let mut r = Reader::plain(d, 0x58);
    let mut c = Camera::default();
    loop {
        let id = r.u16()?;
        match id {
            0 => break,
            1 | 2 | 0xd | 0x12 => {
                r.i16()?;
            }
            3 => {
                if let Some(p) = point(&mut r)? {
                    c.position = p;
                }
            }
            4 => {
                if let Some(p) = point(&mut r)? {
                    c.interest = p;
                }
            }
            6 => {
                value(&mut r, 3)?;
            }
            5 | 7..=0xc | 0xe..=0x11 | 0x13 => {
                let v = value(&mut r, 1)?.map(|v| v[0]);
                match (id, v) {
                    (7, Some(v)) => c.near = v,
                    (8, Some(v)) => c.far = v,
                    (0xc, Some(v)) => c.fov = v,
                    _ => {}
                }
            }
            // Unknown ids are passed over as the reader does (0x48df00).
            _ => {}
        }
    }
    Ok(c)
}

// ---------------------------------------------------------------- animation

#[derive(Debug, Clone, Copy, Default)]
pub struct Key {
    pub time: f32,
    pub value: f32,
    /// Slope on the right (field 4) and on the left (field 3).
    pub out_slope: f32,
    pub in_slope: f32,
    /// 0 constant, 1 linear, 2 Hermite (field 5).
    pub interp: i16,
}

#[derive(Debug, Clone, Default)]
pub struct Fcurve {
    /// 1 + index into the DK parameter names (MDL_SCL_X = 1...).
    pub kind: i16,
    pub keys: Vec<Key>,
    pub pre: i16,
    pub post: i16,
    /// Field 6: 1 makes extrapolation follow the end keys' line.
    pub extrapolation: i16,
}

impl Fcurve {
    /// fcurve evaluation 0x409ca0 (0x409ab0 for the integer kinds 175..178).
    pub fn at(&self, mut t: f32) -> f32 {
        let k = &self.keys;
        let n = k.len();
        if n == 0 {
            return 0.0;
        }
        if (175..=178).contains(&self.kind) {
            return self.at_int(t) as f32;
        }
        if t < k[0].time {
            match self.pre {
                0 => return k[0].value,
                1 => {
                    if n == 1 {
                        return k[0].value;
                    }
                    if self.extrapolation == 1 && k[1].time - k[0].time != 0.0 {
                        let s = (k[1].value - k[0].value) / (k[1].time - k[0].time);
                        return k[0].value - (k[0].time - t) * s;
                    }
                    return k[0].value - (k[0].time - t) * k[0].in_slope;
                }
                2 => {
                    if n == 1 {
                        return k[0].value;
                    }
                    let span = k[n - 1].time - k[0].time;
                    if span <= 0.0 {
                        return k[0].value;
                    }
                    while t < k[0].time {
                        t += span;
                    }
                }
                _ => return 0.0,
            }
        }
        let last = k[n - 1];
        if last.time <= t {
            match self.post {
                0 => return last.value,
                1 => {
                    if n == 1 {
                        return k[0].value;
                    }
                    let p = k[n - 2];
                    if self.extrapolation == 1 && last.time - p.time != 0.0 {
                        let s = (last.value - p.value) / (last.time - p.time);
                        return (t - last.time) * s + last.value;
                    }
                    return (t - last.time) * last.out_slope + last.value;
                }
                2 => {
                    if n == 1 {
                        return k[0].value;
                    }
                    let span = last.time - k[0].time;
                    if span <= 0.0 {
                        return last.value;
                    }
                    while last.time < t {
                        t -= span;
                    }
                }
                _ => return 0.0,
            }
        }
        let mut i = 1;
        while i < n {
            if t < k[i].time {
                let (a, b) = (k[i - 1], k[i]);
                return match a.interp {
                    0 => a.value,
                    1 => (t - a.time) * (b.value - a.value) / (b.time - a.time) + a.value,
                    2 => {
                        let x = t - a.time;
                        let inv = 1.0 / (b.time - a.time);
                        let x2 = x * x;
                        let x2i = x2 * inv;
                        let x3i2 = x2 * (inv * inv) * x;
                        let h2 = 2.0 * inv * x3i2;
                        let h3 = x2 * (inv * inv) * 3.0;
                        (x3i2 - x2i) * b.in_slope
                            + (h3 - h2) * b.value
                            + ((h2 - h3) + 1.0) * a.value
                            + ((x3i2 - x2i) - x2i + x) * a.out_slope
                    }
                    _ => 0.0,
                };
            }
            if t == k[i].time {
                return k[i].value;
            }
            i += 1;
        }
        k[n - 1].value
    }

    fn at_int(&self, t: f32) -> i32 {
        // Step curves: the value of the key at or before t.
        let k = &self.keys;
        let mut v = k[0].value;
        for key in k {
            if key.time <= t {
                v = key.value;
            }
        }
        v as i32
    }
}

#[derive(Debug, Clone, Default)]
pub struct Animation {
    pub kind: String,
    /// Element names, with the index of the parent element (-1 for the first).
    pub elements: Vec<(String, i16)>,
    /// Element index and curve.
    pub curves: Vec<(usize, Fcurve)>,
}

/// A binary .ani (writers 0x476860, 0x48b550, 0x47e0f0, 0x490630, 0x490850).
pub fn ani(d: &[u8]) -> R<Animation> {
    let mut r = Reader::plain(d, 0x58);
    let mut a = Animation::default();
    if r.i16()? != 3 {
        return Err("not an animation".into());
    }
    a.kind = r.cstr()?;
    loop {
        match r.i16()? {
            0 => break,
            1 => {
                let n = r.cstr()?;
                a.elements.push((n, -1));
            }
            2 => {
                let p = r.i16()?;
                if let Some(e) = a.elements.last_mut() {
                    e.1 = p;
                }
            }
            x => return Err(format!("animation header field {x}").into()),
        }
    }
    while r.at + 2 <= r.len() {
        let save = r.at;
        if r.i16()? != 1 {
            r.at = save;
            break;
        }
        let element = r.i16()? as usize;
        loop {
            match r.i16()? {
                0 => break,
                _ => {
                    r.i16()?;
                }
            }
        }
        let mut c = Fcurve::default();
        let mut count = 0usize;
        loop {
            match r.i16()? {
                0 => break,
                1 => c.kind = r.i16()?,
                2 => count = r.i16()? as usize,
                8 => count = r.i32()? as usize,
                3 => c.pre = r.i16()?,
                4 => c.post = r.i16()?,
                5 => {
                    r.i16()?;
                }
                6 => c.extrapolation = r.i16()?,
                7 => {
                    for _ in 0..count {
                        let mut k = Key::default();
                        loop {
                            match r.i16()? {
                                0 => break,
                                1 => k.time = r.f32()?,
                                2 => k.value = r.f32()?,
                                3 => k.in_slope = r.f32()?,
                                4 => k.out_slope = r.f32()?,
                                5 => k.interp = r.i16()?,
                                _ => {
                                    r.i16()?;
                                }
                            }
                        }
                        c.keys.push(k);
                    }
                }
                x => return Err(format!("fcurve field {x} at {:#x}", r.at).into()),
            }
        }
        a.curves.push((element, c));
        if r.at + 2 <= r.len() && d[r.at..r.at + 2] == [0, 99] {
            break;
        }
    }
    Ok(a)
}
