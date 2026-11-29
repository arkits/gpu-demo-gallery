//! UStaticMesh cooked render data (FStaticMeshRenderData, one LOD in every
//! mesh of this demo).
//!
//! Native data: strip flags, u32 bCooked, BodySetup, NavCollision, lighting
//! guid, sockets, then the LODs: strip flags, sections (material index, first
//! index, triangles, min/max vertex, collision, cast shadow), max deviation,
//! position buffer (stride, count, bulk array of float3), vertex buffer (strip
//! flags, texcoord count, stride, count, full-precision flag, bulk array of
//! tangent X, tangent Z (FPackedNormal) and UVs (half2 or float2)), colour
//! buffer (strip flags, stride, count, data if count > 0), then four index
//! buffers (u32 32-bit flag + byte array each): the index buffer, the
//! depth-only buffer, a third (unused here) and the PN-AEN adjacency buffer
//! (12 indices per triangle). Bounds follow.

use super::pkg::{Package, Reader, Result, err};

#[derive(Clone, Debug)]
pub struct Section {
    pub material: u32,
    pub first_index: u32,
    pub triangles: u32,
    pub min_vertex: u32,
    pub max_vertex: u32,
    pub cast_shadow: bool,
}

pub struct IndexBuffer {
    pub wide: bool,
    pub data: Vec<u8>,
}

impl IndexBuffer {
    fn read(r: &mut Reader) -> Result<IndexBuffer> {
        let wide = r.u32()? != 0;
        let (_, d) = r.bulk_array()?;
        Ok(IndexBuffer {
            wide,
            data: d.to_vec(),
        })
    }
    pub fn len(&self) -> usize {
        self.data.len() / if self.wide { 4 } else { 2 }
    }
    pub fn get(&self, i: usize) -> u32 {
        if self.wide {
            u32::from_le_bytes(self.data[i * 4..i * 4 + 4].try_into().unwrap())
        } else {
            u16::from_le_bytes(self.data[i * 2..i * 2 + 2].try_into().unwrap()) as u32
        }
    }
    pub fn to_u32(&self) -> Vec<u32> {
        (0..self.len()).map(|i| self.get(i)).collect()
    }
}

pub struct StaticMesh {
    pub name: String,
    pub sections: Vec<Section>,
    pub num_vertices: u32,
    /// float3 per vertex
    pub positions: Vec<u8>,
    pub num_texcoords: u32,
    pub full_precision_uvs: bool,
    /// tangent X, tangent Z, UVs per vertex (stride below)
    pub vertices: Vec<u8>,
    pub vertex_stride: u32,
    /// RGBA8 per vertex, if present
    pub colors: Option<Vec<u8>>,
    pub indices: IndexBuffer,
    pub depth_indices: IndexBuffer,
    pub adjacency: IndexBuffer,
    pub bounds_origin: [f32; 3],
    pub bounds_extent: [f32; 3],
    pub bounds_radius: f32,
    /// `Materials` property (package object indices)
    pub materials: Vec<i32>,
}

pub fn load(pkg: &Package, exp: i32) -> Result<StaticMesh> {
    let e = pkg.export(exp);
    if pkg.class_name(e) != "StaticMesh" {
        return err(format!("{}: not a static mesh", pkg.path));
    }
    let (props, mut r) = pkg.read_props(exp)?;
    let materials = props
        .array("Materials")
        .unwrap_or(&[])
        .iter()
        .filter_map(|v| v.as_obj())
        .collect();
    r.skip(2)?;
    r.u32()?; // cooked
    r.i32()?; // body setup
    r.i32()?; // nav collision
    r.skip(16)?;
    let ns = r.count()?;
    r.skip(ns * 4)?;
    let nl = r.count()?;
    if nl == 0 {
        return err(format!("{}: no LODs", pkg.path));
    }
    r.skip(2)?;
    let nsec = r.count()?;
    let mut sections = Vec::new();
    for _ in 0..nsec {
        let material = r.u32()?;
        let first_index = r.u32()?;
        let triangles = r.u32()?;
        let min_vertex = r.u32()?;
        let max_vertex = r.u32()?;
        let _coll = r.u32()?;
        let cast_shadow = r.u32()? != 0;
        sections.push(Section {
            material,
            first_index,
            triangles,
            min_vertex,
            max_vertex,
            cast_shadow,
        });
    }
    r.f32()?;
    let _pstride = r.u32()?;
    let num_vertices = r.u32()?;
    let (_, pos) = r.bulk_array()?;
    r.skip(2)?;
    let num_texcoords = r.u32()?;
    let vertex_stride = r.u32()?;
    let _vn = r.u32()?;
    let full_precision_uvs = r.u32()? != 0;
    let (_, vb) = r.bulk_array()?;
    r.skip(2)?;
    let _cs = r.u32()?;
    let cn = r.u32()?;
    let colors = if cn > 0 {
        Some(r.bulk_array()?.1.to_vec())
    } else {
        None
    };
    let indices = IndexBuffer::read(&mut r)?;
    let depth_indices = IndexBuffer::read(&mut r)?;
    let _third = IndexBuffer::read(&mut r)?;
    let adjacency = IndexBuffer::read(&mut r)?;
    // Only one LOD exists in this content; bounds follow the LOD array.
    if nl != 1 {
        return err(format!("{}: {nl} LODs", pkg.path));
    }
    let bounds_origin = r.fs()?;
    let bounds_extent = r.fs()?;
    let bounds_radius = r.f32()?;
    let want = 8 + num_texcoords * if full_precision_uvs { 8 } else { 4 };
    if want != vertex_stride
        || vb.len() != (vertex_stride * num_vertices) as usize
        || pos.len() != 12 * num_vertices as usize
    {
        return err(format!("{}: vertex layout mismatch", pkg.path));
    }
    Ok(StaticMesh {
        name: e.name.clone(),
        sections,
        num_vertices,
        positions: pos.to_vec(),
        num_texcoords,
        full_precision_uvs,
        vertices: vb.to_vec(),
        vertex_stride,
        colors,
        indices,
        depth_indices,
        adjacency,
        bounds_origin,
        bounds_extent,
        bounds_radius,
        materials,
    })
}
