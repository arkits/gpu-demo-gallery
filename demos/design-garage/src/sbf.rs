//! Reader for SceniX binary files (`#SBF`, version 1.x / 8), as written by NVIDIA Design Garage.
//!
//! Layout recovered from `SBFLoader` in DesignGarage.exe (vtable 0x5be780, load 0x461ea0):
//! * header: `#SBF`, version bytes at 4..8 (4 < 2, 7 < 9), u32 offset key at 0x22, data key byte
//!   at 0x26, scene offset at 0x2c (all offsets are XOR'd with the key, 0 means null).
//! * every object starts with a 0x20 byte header: +4 object code, +0x14 name string, +0x18
//!   annotation string, +0x1c hints.
//! * strings are `{u32 length, u32 offset}`; their characters and the bulk arrays (vertex
//!   attributes, pixels) are XOR'd with the data key byte (0x43eb20). Index arrays and RTFx
//!   parameter values are stored plain (0x445fb0).

use std::collections::HashMap;

use crate::Error;

pub struct Sbf<'a> {
    b: &'a [u8],
    key: u32,
    xb: u8,
    scene: usize,
}

/// Object codes seen in the shipped files (dispatchers 0x4611c0, 0x460c70, 0x45f6f0).
const GEO_NODE: u32 = 0x401;
const GROUP: u32 = 0x402;
const LOD: u32 = 0x403;
const SWITCH: u32 = 0x404;
const TRANSFORM: u32 = 0x405;
const ANIMATED_TRANSFORM: u32 = 0x406;
const TRIANGLES: u32 = 0x302;
const RTFX: u32 = 0x60e;

#[derive(Clone, Debug)]
pub enum Value {
    Floats(Vec<f32>),
    Uints(Vec<u32>),
    Texture(Option<usize>),
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub value: Value,
}

#[derive(Clone, Debug)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    /// RGBA8, rows in file order (OptiX samples the buffer with v = 0 at the first row).
    pub rgba: Vec<u8>,
    pub wrap: [u32; 2],
}

#[derive(Clone, Debug, Default)]
pub struct Material {
    /// StateSet name; .mf/.sf files address materials by the RTFx name, which matches.
    pub name: String,
    pub rtfx_name: String,
    /// Annotation of the RTFx attribute ("override phong" etc., 0x42add0).
    pub annotation: String,
    pub params: Vec<Param>,
}

#[derive(Default)]
pub struct Mesh {
    pub material: usize,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub texcoord0: Vec<[f32; 2]>,
    pub texcoord1: Vec<[f32; 2]>,
    pub tangents: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

#[derive(Default)]
pub struct Model {
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    pub meshes: Vec<Mesh>,
}

impl<'a> Sbf<'a> {
    pub fn new(b: &'a [u8]) -> Result<Self, Error> {
        if b.len() < 0x34 || &b[..4] != b"#SBF" {
            return Err("not a SceniX binary file".into());
        }
        if b[4] >= 2 || b[7] >= 9 {
            return Err(format!("unsupported SBF version {}.{}", b[4], b[7]).into());
        }
        let key = u32::from_le_bytes(b[0x22..0x26].try_into()?);
        let xb = b[0x26];
        let mut s = Self {
            b,
            key,
            xb,
            scene: 0,
        };
        s.scene = s.off(s.u32(0x2c)?)?;
        Ok(s)
    }

    fn u32(&self, o: usize) -> Result<u32, Error> {
        let v = self.b.get(o..o + 4).ok_or("SBF read past the end")?;
        Ok(u32::from_le_bytes(v.try_into()?))
    }

    fn f32(&self, o: usize) -> Result<f32, Error> {
        Ok(f32::from_bits(self.u32(o)?))
    }

    fn off(&self, v: u32) -> Result<usize, Error> {
        if v == 0 {
            return Err("null SBF offset".into());
        }
        let o = (v ^ self.key) as usize;
        if o >= self.b.len() {
            return Err("SBF offset out of range".into());
        }
        Ok(o)
    }

    fn bytes(&self, o: usize, n: usize, xor: bool) -> Result<Vec<u8>, Error> {
        let v = self.b.get(o..o + n).ok_or("SBF array past the end")?;
        Ok(if xor {
            v.iter().map(|c| c ^ self.xb).collect()
        } else {
            v.to_vec()
        })
    }

    fn string_at(&self, s: usize) -> Result<String, Error> {
        let n = self.u32(s)? as usize;
        if n == 0 {
            return Ok(String::new());
        }
        let p = self.off(self.u32(s + 4)?)?;
        Ok(self.bytes(p, n, true)?.iter().map(|&c| c as char).collect())
    }

    /// `{u32 length, u32 offset}` string referenced by an offset field (Object +0x14 and +0x18).
    fn string_ref(&self, field: usize) -> Result<String, Error> {
        match self.u32(field)? {
            0 => Ok(String::new()),
            v => self.string_at(self.off(v)?),
        }
    }

    fn offsets(&self, count_at: usize) -> Result<Vec<usize>, Error> {
        let n = self.u32(count_at)? as usize;
        if n == 0 {
            return Ok(Vec::new());
        }
        let a = self.off(self.u32(count_at + 4)?)?;
        (0..n).map(|i| self.off(self.u32(a + 4 * i)?)).collect()
    }

    pub fn model(&self) -> Result<Model, Error> {
        let mut st = Load::default();
        let root = self.off(self.u32(self.scene + 0x34)?)?;
        self.node(root, glam::Mat4::IDENTITY, &mut st)?;
        Ok(st.model)
    }

    fn node(&self, o: usize, xf: glam::Mat4, st: &mut Load) -> Result<(), Error> {
        let code = self.u32(o + 4)?;
        match code {
            GROUP | LOD | SWITCH | TRANSFORM | ANIMATED_TRANSFORM => {
                let xf = if code == TRANSFORM {
                    xf * self.trafo(o + 0x48)?
                } else {
                    xf
                };
                for child in self.offsets(o + 0x30)? {
                    self.node(child, xf, st)?;
                }
            }
            GEO_NODE => {
                // 0x460de0: {StateSet, drawable count, drawables} per entry.
                let n = self.u32(o + 0x30)? as usize;
                let base = if n > 0 {
                    self.off(self.u32(o + 0x34)?)?
                } else {
                    0
                };
                for i in 0..n {
                    let e = base + 12 * i;
                    let ss = self.u32(e)?;
                    let material = if ss == 0 {
                        None
                    } else {
                        Some(self.material(self.off(ss)?, st)?)
                    };
                    for d in self.offsets(e + 4)? {
                        self.triangles(d, material.unwrap_or(0), xf, st)?;
                    }
                }
            }
            other => return Err(format!("unsupported SBF node 0x{other:x}").into()),
        }
        Ok(())
    }

    /// nvmath::Trafo from the 17-float trafo_t (0x4477c0): orientation, scaling, translation,
    /// center, scale orientation.
    fn trafo(&self, o: usize) -> Result<glam::Mat4, Error> {
        let v: Vec<f32> = (0..17)
            .map(|i| self.f32(o + 4 * i))
            .collect::<Result<_, _>>()?;
        let q = glam::Quat::from_xyzw(v[0], v[1], v[2], v[3]);
        let s = glam::Vec3::new(v[4], v[5], v[6]);
        let t = glam::Vec3::new(v[7], v[8], v[9]);
        let c = glam::Vec3::new(v[10], v[11], v[12]);
        let so = glam::Quat::from_xyzw(v[13], v[14], v[15], v[16]);
        let so = if so.length_squared() > 0.0 {
            so.normalize()
        } else {
            glam::Quat::IDENTITY
        };
        let q = if q.length_squared() > 0.0 {
            q.normalize()
        } else {
            glam::Quat::IDENTITY
        };
        Ok(glam::Mat4::from_translation(t + c)
            * glam::Mat4::from_quat(q)
            * glam::Mat4::from_quat(so)
            * glam::Mat4::from_scale(s)
            * glam::Mat4::from_quat(so.inverse())
            * glam::Mat4::from_translation(-c))
    }

    fn material(&self, o: usize, st: &mut Load) -> Result<usize, Error> {
        if let Some(&i) = st.materials.get(&o) {
            return Ok(i);
        }
        let mut m = Material {
            name: self.string_ref(o + 0x14)?,
            ..Default::default()
        };
        // StateSet (0x461320) -> variants {key, variant}; StateVariant (0x460ff0) -> passes;
        // StatePass (0x45f880) -> attributes.
        let nv = self.u32(o + 0x24)? as usize;
        if nv > 0 {
            let va = self.off(self.u32(o + 0x28)?)?;
            let variant = self.off(self.u32(va + 4)?)?;
            for pass in self.offsets(variant + 0x20)?.into_iter().take(1) {
                for attr in self.offsets(pass + 0x20)? {
                    if self.u32(attr + 4)? == RTFX {
                        m.rtfx_name = self.string_ref(attr + 0x14)?;
                        m.annotation = self.string_ref(attr + 0x18)?;
                        m.params = self.rtfx_params(attr, st)?;
                    }
                }
            }
        }
        let i = st.model.materials.len();
        st.model.materials.push(m);
        st.materials.insert(o, i);
        Ok(i)
    }

    /// RTFx parameters (0x45c8a0): 20 byte records {name, u8, u8, count, type, size, value}.
    /// Texture parameters (type 0x82) keep the TextureAttributeItem offset in the size field.
    fn rtfx_params(&self, attr: usize, st: &mut Load) -> Result<Vec<Param>, Error> {
        let n = self.u32(attr + 0x20)? as usize;
        let mut out = Vec::with_capacity(n);
        if n == 0 {
            return Ok(out);
        }
        let base = self.off(self.u32(attr + 0x24)?)?;
        for i in 0..n {
            let e = base + 20 * i;
            let name = self.string_at(e)?;
            let typ = self.b[e + 11];
            let size = self.u32(e + 12)?;
            let val = self.u32(e + 16)?;
            let value = match typ {
                0x82 => Value::Texture(if size == 0 || size == 0xffff_ffff {
                    None
                } else {
                    self.texture_item(self.off(size)?, st)?
                }),
                5 | 6 => {
                    let words = (size / 4) as usize;
                    let vo = if words > 0 { self.off(val)? } else { 0 };
                    let raw: Vec<u32> = (0..words)
                        .map(|k| self.u32(vo + 4 * k))
                        .collect::<Result<_, _>>()?;
                    if typ == 6 {
                        Value::Floats(raw.into_iter().map(f32::from_bits).collect())
                    } else {
                        Value::Uints(raw)
                    }
                }
                other => return Err(format!("unsupported RTFx parameter type 0x{other:x}").into()),
            };
            out.push(Param { name, value });
        }
        Ok(out)
    }

    /// TextureAttributeItem (0x458b60): +0x20 TextureImage, +0x40 wrap s/t/r.
    fn texture_item(&self, o: usize, st: &mut Load) -> Result<Option<usize>, Error> {
        if let Some(&t) = st.textures.get(&o) {
            return Ok(t);
        }
        let image = self.u32(o + 0x20)?;
        let wrap = [self.u32(o + 0x40)?, self.u32(o + 0x44)?];
        let t = if image == 0 {
            None
        } else {
            self.texture_image(self.off(image)?, wrap, st)?
        };
        st.textures.insert(o, t);
        Ok(t)
    }

    /// TextureImage (0x457580): {flags, gpu format, image count, images}; image =
    /// {width, height, depth, pixel format, data type, pixels, mip count, mips}.
    fn texture_image(
        &self,
        o: usize,
        wrap: [u32; 2],
        st: &mut Load,
    ) -> Result<Option<usize>, Error> {
        let images = self.offsets(o + 8)?;
        let Some(&im) = images.first() else {
            return Ok(None);
        };
        let (w, h, d, fmt, typ) = (
            self.u32(im)?,
            self.u32(im + 4)?,
            self.u32(im + 8)?,
            self.u32(im + 12)?,
            self.u32(im + 16)?,
        );
        if typ > 1 || d != 1 {
            return Err(format!("unsupported texture data type {typ} depth {d}").into());
        }
        // nvsg::numberOfComponents (scenix8 0x100b2460): 1 RGB, 2 RGBA, 3 BGR, 4 BGRA, 5 L, 6 LA.
        let comps = match fmt {
            1 | 3 => 3,
            2 | 4 => 4,
            5 => 1,
            6 => 2,
            _ => return Err(format!("unsupported pixel format {fmt}").into()),
        };
        let n = (w * h) as usize;
        let px = self.bytes(self.off(self.u32(im + 20)?)?, n * comps, true)?;
        let mut rgba = vec![255u8; n * 4];
        for i in 0..n {
            let s = &px[i * comps..i * comps + comps];
            let d = &mut rgba[i * 4..i * 4 + 4];
            match fmt {
                1 => d[..3].copy_from_slice(s),
                2 => d.copy_from_slice(s),
                3 => d[..3].copy_from_slice(&[s[2], s[1], s[0]]),
                4 => d.copy_from_slice(&[s[2], s[1], s[0], s[3]]),
                5 => d[..3].copy_from_slice(&[s[0]; 3]),
                _ => {
                    d[..3].copy_from_slice(&[s[0]; 3]);
                    d[3] = s[1];
                }
            }
        }
        let i = st.model.textures.len();
        st.model.textures.push(Texture {
            width: w,
            height: h,
            rgba,
            wrap,
        });
        Ok(Some(i))
    }

    /// Triangles (0x45ef40 -> 0x461d00): +0x20 VertexAttributeSet, +0x28 index count/offset.
    fn triangles(
        &self,
        o: usize,
        material: usize,
        xf: glam::Mat4,
        st: &mut Load,
    ) -> Result<(), Error> {
        let code = self.u32(o + 4)?;
        if code != TRIANGLES {
            return Err(format!("unsupported SBF drawable 0x{code:x}").into());
        }
        let vas = self.off(self.u32(o + 0x20)?)?;
        let ni = self.u32(o + 0x28)? as usize;
        if ni == 0 {
            return Ok(());
        }
        let ib = self.bytes(self.off(self.u32(o + 0x2c)?)?, ni * 4, false)?;
        let indices: Vec<u32> = bytemuck::pod_collect_to_vec(&ib);
        // VertexAttributeSet (0x4452f0): 16 slots of {size, type, count, offset} at +0x28.
        let slot = |k: usize| -> Result<Option<(usize, Vec<f32>)>, Error> {
            let s = vas + 0x28 + 16 * k;
            let (size, typ, count) = (
                self.u32(s)? as usize,
                self.u32(s + 4)?,
                self.u32(s + 8)? as usize,
            );
            if count == 0 {
                return Ok(None);
            }
            if typ != 6 {
                return Err(format!("unsupported vertex attribute type {typ}").into());
            }
            let raw = self.bytes(self.off(self.u32(s + 12)?)?, size * count * 4, true)?;
            Ok(Some((size, bytemuck::pod_collect_to_vec(&raw))))
        };
        let pos = slot(0)?;
        let n = pos
            .as_ref()
            .map(|(s, d)| d.len() / s)
            .ok_or("triangles without positions")?;
        let get3 = |v: &Option<(usize, Vec<f32>)>, i: usize| -> [f32; 3] {
            match v {
                Some((s, d)) => {
                    let mut o = [0.0; 3];
                    for (k, x) in o.iter_mut().enumerate().take(*s) {
                        *x = d[i * s + k];
                    }
                    o
                }
                None => [0.0; 3],
            }
        };
        // nvsg attribute slots: 0 position, 2 normal, 8.. texcoord0..7; TANGENT = TEXCOORD6.
        let (nrm, tc0, tc1, tan) = (slot(2)?, slot(8)?, slot(9)?, slot(14)?);
        let nm = glam::Mat3::from_mat4(xf).inverse().transpose();
        let identity = xf == glam::Mat4::IDENTITY;
        let mut mesh = Mesh {
            material,
            indices,
            ..Default::default()
        };
        mesh.positions.reserve(n);
        for i in 0..n {
            let p = get3(&pos, i);
            let (p, nn, t) = (
                glam::Vec3::from(p),
                glam::Vec3::from(get3(&nrm, i)),
                glam::Vec3::from(get3(&tan, i)),
            );
            let (p, nn, t) = if identity {
                (p, nn, t)
            } else {
                (
                    xf.transform_point3(p),
                    nm * nn,
                    glam::Mat3::from_mat4(xf) * t,
                )
            };
            mesh.positions.push(p.into());
            mesh.normals.push(nn.into());
            mesh.tangents.push(t.into());
            let a = get3(&tc0, i);
            let b = get3(&tc1, i);
            mesh.texcoord0.push([a[0], a[1]]);
            mesh.texcoord1.push([b[0], b[1]]);
        }
        st.model.meshes.push(mesh);
        Ok(())
    }
}

#[derive(Default)]
struct Load {
    model: Model,
    materials: HashMap<usize, usize>,
    textures: HashMap<usize, Option<usize>>,
}
