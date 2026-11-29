//! Cooked UE4 packages (`.uasset` / `.umap`) as written by the Apollo 11 build
//! (UE4 `UE4_GIWorks_GM204_Apollo11` branch, June 2014 engine, unversioned).
//!
//! Layout facts, all observed in the shipped files:
//! - summary: tag, legacy -3, UE3 0, UE4 0 / licensee 0 (unversioned), no custom
//!   versions; name entries are bare FStrings (no hash); imports 28 bytes;
//!   exports 64 bytes (class, super, outer, name, flags, serial size/offset,
//!   forced/not-client/not-server, package guid, package flags).
//! - every export: tagged properties, a `None` terminator, then a u32 "has
//!   guid" flag (+16 bytes), then the class's native data.
//! - property tags: name, type, size, array index, then StructName for
//!   StructProperty, a u8 for BoolProperty, EnumName for ByteProperty and the
//!   inner type name for ArrayProperty (this branch already writes it).
//! - bulk data with flag 1 lives after `bulk_start` (offset is relative to it).

use std::fmt;

#[derive(Clone)]
pub struct Reader<'a> {
    pub b: &'a [u8],
    pub o: usize,
}

#[derive(Debug)]
pub struct Error(pub String);
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}
pub type Result<T> = std::result::Result<T, Error>;
pub fn err<T>(s: impl Into<String>) -> Result<T> {
    Err(Error(s.into()))
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8], o: usize) -> Self {
        Reader { b, o }
    }
    fn need(&self, n: usize) -> Result<()> {
        if self.o + n > self.b.len() {
            return err(format!(
                "read past end at {:#x} (+{n}, len {:#x})",
                self.o,
                self.b.len()
            ));
        }
        Ok(())
    }
    pub fn u8(&mut self) -> Result<u8> {
        self.need(1)?;
        self.o += 1;
        Ok(self.b[self.o - 1])
    }
    pub fn u16(&mut self) -> Result<u16> {
        self.need(2)?;
        let v = u16::from_le_bytes(self.b[self.o..self.o + 2].try_into().unwrap());
        self.o += 2;
        Ok(v)
    }
    pub fn u32(&mut self) -> Result<u32> {
        self.need(4)?;
        let v = u32::from_le_bytes(self.b[self.o..self.o + 4].try_into().unwrap());
        self.o += 4;
        Ok(v)
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn i64(&mut self) -> Result<i64> {
        self.need(8)?;
        let v = i64::from_le_bytes(self.b[self.o..self.o + 8].try_into().unwrap());
        self.o += 8;
        Ok(v)
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn fs<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut v = [0.0; N];
        for x in &mut v {
            *x = self.f32()?;
        }
        Ok(v)
    }
    pub fn raw(&mut self, n: usize) -> Result<&'a [u8]> {
        self.need(n)?;
        self.o += n;
        Ok(&self.b[self.o - n..self.o])
    }
    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.raw(n).map(|_| ())
    }
    pub fn count(&mut self) -> Result<usize> {
        let n = self.i32()?;
        if n < 0 || n as usize > self.b.len() {
            return err(format!("bad count {n} at {:#x}", self.o - 4));
        }
        Ok(n as usize)
    }
    pub fn fstr(&mut self) -> Result<String> {
        let n = self.i32()?;
        if n == 0 {
            return Ok(String::new());
        }
        if n < 0 {
            let n = (-n) as usize;
            let d = self.raw(n * 2)?;
            let u: Vec<u16> = d
                .chunks(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let mut s = String::from_utf16_lossy(&u);
            s.pop();
            Ok(s)
        } else {
            let d = self.raw(n as usize)?;
            Ok(d[..d.len() - 1].iter().map(|&c| c as char).collect())
        }
    }
    /// `TArray::BulkSerialize`: element size, count, bytes.
    pub fn bulk_array(&mut self) -> Result<(usize, &'a [u8])> {
        let es = self.count()?;
        let n = self.count()?;
        Ok((n, self.raw(es * n)?))
    }
}

#[derive(Clone, Debug)]
pub struct Import {
    pub class_package: String,
    pub class: String,
    pub outer: i32,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Export {
    pub class: i32,
    pub sup: i32,
    pub outer: i32,
    pub name: String,
    pub flags: u32,
    pub size: usize,
    pub offset: usize,
}

pub struct Package {
    pub path: String,
    pub data: Vec<u8>,
    pub names: Vec<String>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    pub bulk_start: usize,
    pub flags: u32,
}

/// A property value. Native structs that the engine serializes without tags
/// (vectors, colours, ...) are decoded directly.
#[derive(Clone, Debug)]
pub enum Value {
    Int(i32),
    Float(f32),
    Bool(bool),
    Byte(u8),
    Enum(String),
    Name(String),
    Str(String),
    /// Package object index (negative = import).
    Obj(i32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    /// Pitch, yaw, roll in degrees.
    Rot([f32; 3]),
    Color([u8; 4]),
    IntPoint([i32; 2]),
    Guid([u8; 16]),
    Box([f32; 6]),
    Struct(String, Props),
    Array(Vec<Value>),
    Raw(String, Vec<u8>),
}

#[derive(Clone, Debug, Default)]
pub struct Props(pub Vec<(String, i32, Value)>);

impl Props {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|p| p.0 == name).map(|p| &p.2)
    }
    pub fn get_i(&self, name: &str, idx: i32) -> Option<&Value> {
        self.0
            .iter()
            .find(|p| p.0 == name && p.1 == idx)
            .map(|p| &p.2)
    }
    pub fn f32(&self, name: &str) -> Option<f32> {
        match self.get(name)? {
            Value::Float(v) => Some(*v),
            Value::Int(v) => Some(*v as f32),
            _ => None,
        }
    }
    pub fn i32(&self, name: &str) -> Option<i32> {
        match self.get(name)? {
            Value::Int(v) => Some(*v),
            _ => None,
        }
    }
    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.get(name)? {
            Value::Bool(v) => Some(*v),
            _ => None,
        }
    }
    pub fn obj(&self, name: &str) -> Option<i32> {
        match self.get(name)? {
            Value::Obj(v) => Some(*v),
            _ => None,
        }
    }
    pub fn enm(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            Value::Enum(v) | Value::Name(v) => Some(v),
            _ => None,
        }
    }
    pub fn vec3(&self, name: &str) -> Option<[f32; 3]> {
        match self.get(name)? {
            Value::Vec3(v) | Value::Rot(v) => Some(*v),
            _ => None,
        }
    }
    pub fn vec4(&self, name: &str) -> Option<[f32; 4]> {
        match self.get(name)? {
            Value::Vec4(v) => Some(*v),
            _ => None,
        }
    }
    pub fn strct(&self, name: &str) -> Option<&Props> {
        match self.get(name)? {
            Value::Struct(_, p) => Some(p),
            _ => None,
        }
    }
    pub fn array(&self, name: &str) -> Option<&[Value]> {
        match self.get(name)? {
            Value::Array(v) => Some(v),
            _ => None,
        }
    }
}

impl Value {
    pub fn as_obj(&self) -> Option<i32> {
        if let Value::Obj(i) = self {
            Some(*i)
        } else {
            None
        }
    }
    pub fn as_props(&self) -> Option<&Props> {
        if let Value::Struct(_, p) = self {
            Some(p)
        } else {
            None
        }
    }
    pub fn as_f32(&self) -> Option<f32> {
        match self {
            Value::Float(v) => Some(*v),
            Value::Int(v) => Some(*v as f32),
            _ => None,
        }
    }
}

/// Elements of an `ArrayProperty` of structs carry no struct name in this
/// engine version; these properties hold natively serialized structs.
fn array_struct_kind(prop: &str) -> Option<&'static str> {
    Some(match prop {
        "VertexData" | "Points" | "Vertices" => "Vector",
        "Colors" | "LinearColors" => "LinearColor",
        _ => return None,
    })
}

impl Package {
    pub fn parse(path: &str, data: Vec<u8>) -> Result<Package> {
        let mut pkg = Package {
            path: path.to_string(),
            data: Vec::new(),
            names: Vec::new(),
            imports: Vec::new(),
            exports: Vec::new(),
            bulk_start: 0,
            flags: 0,
        };
        {
            let mut r = Reader::new(&data, 0);
            if r.u32()? != 0x9e2a83c1 {
                return err(format!("{path}: not a package"));
            }
            let legacy = r.i32()?;
            if legacy != -3 {
                return err(format!("{path}: legacy version {legacy}"));
            }
            r.i32()?; // UE3 version
            r.i32()?; // UE4 version (0 = unversioned)
            r.i32()?; // licensee
            let nc = r.count()?;
            r.skip(nc * 20)?;
            r.i32()?; // total header size
            r.fstr()?; // folder
            pkg.flags = r.u32()?;
            let nn = r.count()?;
            let no = r.count()?;
            let ne = r.count()?;
            let eo = r.count()?;
            let ni = r.count()?;
            let io = r.count()?;
            r.i32()?; // depends offset
            r.i32()?; // thumbnail table
            r.skip(16)?; // guid
            let g = r.count()?;
            r.skip(g * 8)?; // generations
            r.skip(10)?; // engine version major/minor/patch, changelist
            r.fstr()?; // branch
            r.u32()?; // compression flags
            let cc = r.count()?;
            r.skip(cc * 16)?;
            r.u32()?; // package source
            let n = r.count()?;
            for _ in 0..n {
                r.fstr()?;
            }
            r.count()?; // texture allocations (always empty)
            r.i32()?; // asset registry data
            pkg.bulk_start = r.i32()? as usize;

            let mut r = Reader::new(&data, no);
            for _ in 0..nn {
                pkg.names.push(r.fstr()?);
            }
            let mut r = Reader::new(&data, io);
            for _ in 0..ni {
                let class_package = pkg.fname(&mut r)?;
                let class = pkg.fname(&mut r)?;
                let outer = r.i32()?;
                let name = pkg.fname(&mut r)?;
                pkg.imports.push(Import {
                    class_package,
                    class,
                    outer,
                    name,
                });
            }
            let mut r = Reader::new(&data, eo);
            for _ in 0..ne {
                let class = r.i32()?;
                let sup = r.i32()?;
                let outer = r.i32()?;
                let name = pkg.fname(&mut r)?;
                let flags = r.u32()?;
                let size = r.count()?;
                let offset = r.count()?;
                r.skip(12 + 16 + 4)?;
                pkg.exports.push(Export {
                    class,
                    sup,
                    outer,
                    name,
                    flags,
                    size,
                    offset,
                });
            }
        }
        pkg.data = data;
        Ok(pkg)
    }

    /// FName: index into the name table plus instance number (`_N-1` suffix).
    pub fn fname(&self, r: &mut Reader) -> Result<String> {
        let i = r.i32()?;
        let n = r.i32()?;
        let Some(s) = self.names.get(i as usize) else {
            return err(format!("{}: bad name {i} at {:#x}", self.path, r.o - 8));
        };
        Ok(if n == 0 {
            s.clone()
        } else {
            format!("{}_{}", s, n - 1)
        })
    }

    pub fn obj_name(&self, i: i32) -> &str {
        if i == 0 {
            "None"
        } else if i < 0 {
            &self.imports[(-i - 1) as usize].name
        } else {
            &self.exports[(i - 1) as usize].name
        }
    }

    pub fn outer(&self, i: i32) -> i32 {
        if i < 0 {
            self.imports[(-i - 1) as usize].outer
        } else if i > 0 {
            self.exports[(i - 1) as usize].outer
        } else {
            0
        }
    }

    /// Full path, e.g. `/Game/moon/MoonMtl.MoonMtl` for an import or
    /// `Lunar_final.PersistentLevel.Buzz` for an export.
    pub fn obj_path(&self, i: i32) -> String {
        if i == 0 {
            return String::new();
        }
        let o = self.outer(i);
        let p = self.obj_path(o);
        if p.is_empty() {
            self.obj_name(i).to_string()
        } else {
            format!("{p}.{}", self.obj_name(i))
        }
    }

    /// Import's package name (the outermost outer).
    pub fn import_package(&self, i: i32) -> String {
        let mut i = i;
        while self.outer(i) != 0 {
            i = self.outer(i);
        }
        self.obj_name(i).to_string()
    }

    pub fn class_name(&self, e: &Export) -> &str {
        self.obj_name(e.class)
    }

    pub fn export(&self, i: i32) -> &Export {
        &self.exports[(i - 1) as usize]
    }

    pub fn find_export(&self, class: &str) -> Option<i32> {
        self.exports
            .iter()
            .position(|e| self.class_name(e) == class)
            .map(|i| i as i32 + 1)
    }

    pub fn find_export_named(&self, name: &str) -> Option<i32> {
        self.exports
            .iter()
            .position(|e| e.name == name)
            .map(|i| i as i32 + 1)
    }

    /// Children of an export (exports whose outer is `i`).
    pub fn children(&self, i: i32) -> impl Iterator<Item = i32> + '_ {
        self.exports
            .iter()
            .enumerate()
            .filter(move |(_, e)| e.outer == i)
            .map(|(k, _)| k as i32 + 1)
    }

    /// Tagged properties of an export; the returned reader is positioned at
    /// the native data (after the guid flag).
    pub fn read_props(&self, i: i32) -> Result<(Props, Reader<'_>)> {
        let e = self.export(i);
        let mut r = Reader::new(&self.data[..e.offset + e.size], e.offset);
        let p = self.props(&mut r)?;
        // Class default objects end right after their properties.
        if r.o + 4 <= r.b.len() && r.u32()? != 0 {
            r.skip(16)?;
        }
        Ok((p, r))
    }

    pub fn props(&self, r: &mut Reader) -> Result<Props> {
        let mut out = Vec::new();
        loop {
            let name = self.fname(r)?;
            if name == "None" {
                break;
            }
            let ty = self.fname(r)?;
            let size = r.count()?;
            let idx = r.i32()?;
            let mut extra = String::new();
            let mut boolv = false;
            match ty.as_str() {
                "StructProperty" | "ByteProperty" | "ArrayProperty" => extra = self.fname(r)?,
                "BoolProperty" => boolv = r.u8()? != 0,
                _ => {}
            }
            let start = r.o;
            let mut sub = Reader::new(&r.b[..start + size], start);
            let v = self.value(&mut sub, &ty, size, &extra, boolv, &name)?;
            r.o = start + size;
            out.push((name, idx, v));
        }
        Ok(Props(out))
    }

    fn value(
        &self,
        r: &mut Reader,
        ty: &str,
        size: usize,
        extra: &str,
        boolv: bool,
        name: &str,
    ) -> Result<Value> {
        Ok(match ty {
            "IntProperty" => Value::Int(r.i32()?),
            "FloatProperty" => Value::Float(r.f32()?),
            "BoolProperty" => Value::Bool(boolv),
            "ByteProperty" => {
                if size == 8 {
                    Value::Enum(self.fname(r)?)
                } else {
                    Value::Byte(r.u8()?)
                }
            }
            "NameProperty" => Value::Name(self.fname(r)?),
            "StrProperty" => Value::Str(r.fstr()?),
            "ObjectProperty"
            | "ClassProperty"
            | "WeakObjectProperty"
            | "AssetObjectProperty"
            | "InterfaceProperty"
            | "AssetClassProperty" => Value::Obj(r.i32()?),
            "StructProperty" => self.strct(r, extra, size)?,
            "ArrayProperty" => {
                let n = r.count()?;
                let mut v = Vec::with_capacity(n);
                let left = size - 4;
                match extra {
                    "StructProperty" => {
                        let kind = array_struct_kind(name).or(if n > 0 && left == 12 * n {
                            Some("Vector")
                        } else if n > 0 && left == 16 * n {
                            Some("Vector4")
                        } else {
                            None
                        });
                        for _ in 0..n {
                            v.push(match kind {
                                Some(k) => self.strct(r, k, left / n)?,
                                None => Value::Struct(String::new(), self.props(r)?),
                            });
                        }
                    }
                    _ => {
                        for _ in 0..n {
                            v.push(self.value(r, extra, left / n.max(1), "", false, name)?);
                        }
                    }
                }
                Value::Array(v)
            }
            "BoolPropertyInArray" => Value::Bool(r.u8()? != 0),
            _ => Value::Raw(ty.to_string(), r.raw(size)?.to_vec()),
        })
    }

    fn strct(&self, r: &mut Reader, sn: &str, size: usize) -> Result<Value> {
        Ok(match sn {
            "Vector" => Value::Vec3(r.fs()?),
            "Rotator" => Value::Rot(r.fs()?),
            "Vector4" | "Quat" | "Plane" | "LinearColor" => Value::Vec4(r.fs()?),
            "Vector2D" => Value::Vec2(r.fs()?),
            "Color" => {
                let b = r.raw(4)?;
                Value::Color([b[0], b[1], b[2], b[3]])
            }
            "IntPoint" => Value::IntPoint([r.i32()?, r.i32()?]),
            "Guid" => Value::Guid(r.raw(16)?.try_into().unwrap()),
            "Box" => {
                let v = r.fs::<6>()?;
                r.u8()?;
                Value::Box(v)
            }
            "Matrix"
            | "InterpCurveFloat"
            | "InterpCurveVector"
            | "InterpCurveVector2D"
            | "InterpCurveTwoVectors"
            | "InterpCurveQuat"
            | "InterpCurveLinearColor"
            | "RichCurve"
            | "InterpCurvePointFloat"
            | "InterpCurvePointVector"
            | "Box2D"
            | "BoxSphereBounds"
            | "IntVector"
            | "TwoVectors"
            | "Transform"
            | "Color2" => {
                // Tagged in this version (verified for Transform); fall back to raw.
                let start = r.o;
                match self.props(r) {
                    Ok(p) => Value::Struct(sn.to_string(), p),
                    Err(_) => {
                        r.o = start;
                        Value::Raw(sn.to_string(), r.raw(size)?.to_vec())
                    }
                }
            }
            _ => Value::Struct(sn.to_string(), self.props(r)?),
        })
    }

    /// Bulk data payload: flags bit 0 = stored after `bulk_start`.
    pub fn bulk<'a>(&'a self, r: &mut Reader<'a>) -> Result<&'a [u8]> {
        let flags = r.u32()?;
        let _count = r.i32()?;
        let size = r.i32()? as usize;
        let off = r.i64()?;
        if flags & 1 != 0 {
            let s = self.bulk_start + off as usize;
            if s + size > self.data.len() {
                return err(format!("{}: bulk data past end", self.path));
            }
            Ok(&self.data[s..s + size])
        } else {
            r.raw(size)
        }
    }
}
