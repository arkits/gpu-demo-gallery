//! The two shipped NMB geometry scenes use a subset of NVScene's tagged objects.
use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

use crate::{Error, assets::Reader};

const END: u32 = (-4i32) as u32;
const NAME: u32 = (-3i32) as u32;

#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub edge: [f32; 3],
}

#[derive(Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Mesh {
    pub fn triangles(&self, subdivisions: u32) -> Vec<Vertex> {
        let mut vertices =
            Vec::with_capacity(self.indices.len() * (subdivisions * subdivisions) as usize);
        for triangle in self.indices.chunks_exact(3) {
            let [a, b, c] = std::array::from_fn(|i| self.vertices[triangle[i] as usize]);
            let point = |u: u32, v: u32| {
                let s = u as f32 / subdivisions as f32;
                let t = v as f32 / subdivisions as f32;
                let p = |v0: Vec3, v1: Vec3, v2: Vec3| v0 + (v1 - v0) * s + (v2 - v0) * t;
                let uv = Vec2::from(a.uv)
                    + (Vec2::from(b.uv) - Vec2::from(a.uv)) * s
                    + (Vec2::from(c.uv) - Vec2::from(a.uv)) * t;
                Vertex {
                    position: p(a.position.into(), b.position.into(), c.position.into()).to_array(),
                    normal: p(a.normal.into(), b.normal.into(), c.normal.into()).to_array(),
                    uv: uv.to_array(),
                    edge: [0.0; 3],
                }
            };
            for u in 0..subdivisions {
                for v in 0..subdivisions - u {
                    let mut push = |tri: [Vertex; 3]| {
                        vertices.extend(tri.into_iter().enumerate().map(|(i, mut vertex)| {
                            vertex.edge[i] = 1.0;
                            vertex
                        }));
                    };
                    push([point(u, v), point(u + 1, v), point(u, v + 1)]);
                    if u + v + 2 <= subdivisions {
                        push([point(u + 1, v), point(u + 1, v + 1), point(u, v + 1)]);
                    }
                }
            }
        }
        vertices
    }
}

pub fn read(bytes: &[u8]) -> Result<HashMap<String, Mesh>, Error> {
    let mut input = Reader::new(bytes);
    input.tag(1)?;
    input.tag(0)?;
    input.tag(0)?;
    input.tag(11)?;
    let count = input.count(8)?;
    let mut meshes = HashMap::with_capacity(count);
    for _ in 0..count {
        input.tag(0x70000031)?;
        input.tag(NAME)?;
        let name = input.name()?;
        input.tag(0)?;
        input.tag(0)?;
        input.tag(1)?;
        let mut mesh = Mesh::default();
        let channels = input.count(8)?;
        for _ in 0..channels {
            let kind = input.u32()?;
            let components = match kind {
                0x10000012 | 0x10000015 => 3,
                0x10000014 => 2,
                _ => return Err(format!("Unknown NMB channel {kind:#x} in {name}").into()),
            };
            input.tag(0)?;
            input.u32()?;
            input.tag(1)?;
            let channel = input.name()?;
            for field in 2..=5 {
                input.tag(field)?;
                input.take(1)?;
            }
            input.tag(6)?;
            input.u32()?;
            input.tag(7)?;
            let vertices = input.count(components * 4)?;
            if mesh.vertices.is_empty() {
                mesh.vertices.resize(vertices, Vertex::default());
            }
            if mesh.vertices.len() != vertices {
                return Err(format!("Mismatched vertex channels in {name}").into());
            }
            for vertex in &mut mesh.vertices {
                let bytes = input.take(components * 4)?;
                let f = |i: usize| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap());
                match channel.as_str() {
                    "a2v.objCoord" => vertex.position = [f(0), f(1), f(2)],
                    "a2v.objNormal" => vertex.normal = [f(0), f(1), f(2)],
                    "a2v.tex" => vertex.uv = [f(0), f(1)],
                    _ => {}
                }
            }
            input.tag(END)?;
        }
        input.tag(2)?;
        let groups = input.count(8)?;
        for _ in 0..groups {
            input.tag(0x70050002)?;
            input.tag(NAME)?;
            let group = input.name()?;
            input.tag(0)?;
            input.u32()?;
            input.tag(1)?;
            let batches = input.count(8)?;
            let mut indices = Vec::new();
            for _ in 0..batches {
                input.tag(0x70050000)?;
                input.tag(0)?;
                input.u32()?;
                input.tag(1)?;
                input.tag(3)?;
                input.tag(2)?;
                let count = input.count(4)?;
                for _ in 0..count {
                    let index = input.u32()?;
                    if index as usize >= mesh.vertices.len() {
                        return Err(format!("Out-of-range index in {group}").into());
                    }
                    indices.push(index);
                }
                input.tag(END)?;
            }
            input.tag(END)?;
            if !indices.len().is_multiple_of(3) {
                return Err(format!("Incomplete triangle in {group}").into());
            }
            meshes.insert(
                group,
                Mesh {
                    vertices: mesh.vertices.clone(),
                    indices,
                },
            );
        }
        input.tag(3)?;
        input.take(1)?;
        input.tag(4)?;
        input.take(1)?;
        input.tag(END)?;
    }
    input.tag(END)?;
    if input.remaining() != 0 {
        return Err("Trailing bytes after NMB scene".into());
    }
    Ok(meshes)
}
