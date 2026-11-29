//! A loaded .sbf model flattened for the ray tracer: one vertex array, triangles ordered by
//! their BVH leaves, the SBF materials and textures.

use crate::Error;
use crate::bvh::{self, Node};
use crate::sbf;

pub const VATTR: usize = 10;

pub struct GpuModel {
    pub nodes: Vec<Node>,
    /// (vertex 0, vertex 1, vertex 2, material index within this model).
    pub tris: Vec<[u32; 4]>,
    pub pos: Vec<f32>,
    /// Per vertex: normal xyz, tangent xyz, texcoord0 xy, texcoord1 xy.
    pub vattr: Vec<f32>,
    pub textures: Vec<sbf::Texture>,
    pub materials: Vec<sbf::Material>,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
}

impl GpuModel {
    pub fn from_sbf(m: sbf::Model) -> GpuModel {
        let nv: usize = m.meshes.iter().map(|x| x.positions.len()).sum();
        let mut pos = Vec::with_capacity(nv * 3);
        let mut vattr = Vec::with_capacity(nv * VATTR);
        let mut ptri: Vec<[f32; 3]> = Vec::with_capacity(nv);
        let mut tris = Vec::new();
        let mut idx3 = Vec::new();
        for mesh in &m.meshes {
            let base = ptri.len() as u32;
            for i in 0..mesh.positions.len() {
                ptri.push(mesh.positions[i]);
                pos.extend(mesh.positions[i]);
                vattr.extend(mesh.normals[i]);
                vattr.extend(mesh.tangents[i]);
                vattr.extend(mesh.texcoord0[i]);
                vattr.extend(mesh.texcoord1[i]);
            }
            for t in mesh.indices.chunks_exact(3) {
                idx3.push([t[0] + base, t[1] + base, t[2] + base]);
                tris.push(mesh.material as u32);
            }
        }
        let b = bvh::build(&ptri, &idx3);
        let tris: Vec<[u32; 4]> = b
            .order
            .iter()
            .map(|&i| {
                let t = idx3[i as usize];
                [t[0], t[1], t[2], tris[i as usize]]
            })
            .collect();
        let (lo, hi) = (b.nodes[0].lo, b.nodes[0].hi);
        GpuModel {
            nodes: b.nodes,
            tris,
            pos,
            vattr,
            textures: m.textures,
            materials: m.materials,
            lo,
            hi,
        }
    }

    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.u32(0x4447_4d31);
        w.f32s(&self.lo);
        w.f32s(&self.hi);
        w.blob(bytemuck::cast_slice(&self.nodes));
        w.blob(bytemuck::cast_slice(&self.tris));
        w.blob(bytemuck::cast_slice(&self.pos));
        w.blob(bytemuck::cast_slice(&self.vattr));
        w.u32(self.textures.len() as u32);
        for t in &self.textures {
            w.u32(t.width);
            w.u32(t.height);
            w.u32(t.wrap[0]);
            w.u32(t.wrap[1]);
            w.blob(&t.rgba);
        }
        w.u32(self.materials.len() as u32);
        for m in &self.materials {
            w.str(&m.name);
            w.str(&m.rtfx_name);
            w.str(&m.annotation);
            w.u32(m.params.len() as u32);
            for p in &m.params {
                w.str(&p.name);
                match &p.value {
                    sbf::Value::Floats(f) => {
                        w.u32(0);
                        w.blob(bytemuck::cast_slice(f));
                    }
                    sbf::Value::Uints(u) => {
                        w.u32(1);
                        w.blob(bytemuck::cast_slice(u));
                    }
                    sbf::Value::Texture(t) => {
                        w.u32(2);
                        w.u32(t.map(|t| t as u32).unwrap_or(u32::MAX));
                    }
                }
            }
        }
        w.0
    }

    pub fn read(b: &[u8]) -> Result<GpuModel, Error> {
        let mut r = Reader { b, o: 0 };
        if r.u32()? != 0x4447_4d31 {
            return Err("not a baked Design Garage model".into());
        }
        let lo = [r.f32()?, r.f32()?, r.f32()?];
        let hi = [r.f32()?, r.f32()?, r.f32()?];
        let nodes = bytemuck::pod_collect_to_vec(r.blob()?);
        let tris = bytemuck::pod_collect_to_vec(r.blob()?);
        let pos = bytemuck::pod_collect_to_vec(r.blob()?);
        let vattr = bytemuck::pod_collect_to_vec(r.blob()?);
        let nt = r.u32()?;
        let mut textures = Vec::new();
        for _ in 0..nt {
            let (width, height, w0, w1) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
            textures.push(sbf::Texture {
                width,
                height,
                wrap: [w0, w1],
                rgba: r.blob()?.to_vec(),
            });
        }
        let nm = r.u32()?;
        let mut materials = Vec::new();
        for _ in 0..nm {
            let mut m = sbf::Material {
                name: r.str()?,
                rtfx_name: r.str()?,
                annotation: r.str()?,
                params: Vec::new(),
            };
            let np = r.u32()?;
            for _ in 0..np {
                let name = r.str()?;
                let value = match r.u32()? {
                    0 => sbf::Value::Floats(bytemuck::pod_collect_to_vec(r.blob()?)),
                    1 => sbf::Value::Uints(bytemuck::pod_collect_to_vec(r.blob()?)),
                    _ => sbf::Value::Texture(match r.u32()? {
                        u32::MAX => None,
                        t => Some(t as usize),
                    }),
                };
                m.params.push(sbf::Param { name, value });
            }
            materials.push(m);
        }
        Ok(GpuModel {
            nodes,
            tris,
            pos,
            vattr,
            textures,
            materials,
            lo,
            hi,
        })
    }
}

#[derive(Default)]
struct Writer(Vec<u8>);
impl Writer {
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn f32s(&mut self, v: &[f32]) {
        for x in v {
            self.0.extend(x.to_le_bytes());
        }
    }
    fn blob(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.0.extend(b);
        while self.0.len() % 4 != 0 {
            self.0.push(0);
        }
    }
    fn str(&mut self, s: &str) {
        self.blob(s.as_bytes());
    }
}

struct Reader<'a> {
    b: &'a [u8],
    o: usize,
}
impl<'a> Reader<'a> {
    fn u32(&mut self) -> Result<u32, Error> {
        let v = self.b.get(self.o..self.o + 4).ok_or("truncated model")?;
        self.o += 4;
        Ok(u32::from_le_bytes(v.try_into()?))
    }
    fn f32(&mut self) -> Result<f32, Error> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn blob(&mut self) -> Result<&'a [u8], Error> {
        let n = self.u32()? as usize;
        let v = self.b.get(self.o..self.o + n).ok_or("truncated model")?;
        self.o += n.div_ceil(4) * 4;
        Ok(v)
    }
    fn str(&mut self) -> Result<String, Error> {
        Ok(String::from_utf8(self.blob()?.to_vec())?)
    }
}
