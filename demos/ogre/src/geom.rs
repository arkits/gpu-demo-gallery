//! Turning the scene's meshes into vertex buffers: Catmull-Clark steps for
//! subdivision surfaces (positions and texture coordinates on their own
//! faces), and the normals and tangents the tessellator would supply.
use std::collections::HashMap;

use glam::{Vec2, Vec3};

use crate::model::{Frame, Geometry};

/// What the vertex programs read: position, normal, tangent with
/// handedness, texture coordinates and occlusion.
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub tangent: [f32; 4],
    pub uv: [f32; 2],
    pub occ: f32,
}

/// Catmull-Clark steps as a linear operator: each refined vertex is a
/// weighted sum of control vertices; the refined faces are quads.
pub struct Subdiv {
    rows: Vec<Vec<(u32, f32)>>,
    pub faces: Vec<[u32; 4]>,
}

fn key(a: u32, b: u32) -> (u32, u32) {
    if a < b { (a, b) } else { (b, a) }
}

fn combine(rows: &[Vec<(u32, f32)>], parts: &[(usize, f32)]) -> Vec<(u32, f32)> {
    let mut acc: HashMap<u32, f32> = HashMap::new();
    for &(i, w) in parts {
        for &(j, v) in &rows[i] {
            *acc.entry(j).or_default() += w * v;
        }
    }
    let mut row: Vec<(u32, f32)> = acc.into_iter().collect();
    row.sort_by_key(|r| r.0);
    row
}

impl Subdiv {
    /// `levels` steps over polygons on `count` control vertices. Boundaries
    /// follow the curve rules; faces come out in a fixed order (each face's
    /// corners in turn), so two operators over the same polygons line up.
    pub fn new(faces: &[Vec<u32>], count: usize, levels: u32) -> Self {
        let mut rows: Vec<Vec<(u32, f32)>> = (0..count as u32).map(|i| vec![(i, 1.0)]).collect();
        let mut polys: Vec<Vec<u32>> = faces.to_vec();
        for _ in 0..levels {
            let n = rows.len();
            let mut next = rows.clone();
            let mut face_point = Vec::with_capacity(polys.len());
            for p in &polys {
                let w = 1.0 / p.len() as f32;
                let parts: Vec<(usize, f32)> = p.iter().map(|&i| (i as usize, w)).collect();
                face_point.push(next.len());
                next.push(combine(&next, &parts));
            }
            let mut edge_faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
            for (fi, p) in polys.iter().enumerate() {
                for k in 0..p.len() {
                    edge_faces
                        .entry(key(p[k], p[(k + 1) % p.len()]))
                        .or_default()
                        .push(fi);
                }
            }
            let mut edge_point: HashMap<(u32, u32), usize> = HashMap::new();
            for p in &polys {
                for k in 0..p.len() {
                    let (a, b) = (p[k], p[(k + 1) % p.len()]);
                    let e = key(a, b);
                    if edge_point.contains_key(&e) {
                        continue;
                    }
                    let fs = &edge_faces[&e];
                    let row = if fs.len() == 2 {
                        let parts = [
                            (a as usize, 0.25),
                            (b as usize, 0.25),
                            (face_point[fs[0]], 0.25),
                            (face_point[fs[1]], 0.25),
                        ];
                        combine(&next, &parts)
                    } else {
                        combine(&next, &[(a as usize, 0.5), (b as usize, 0.5)])
                    };
                    edge_point.insert(e, next.len());
                    next.push(row);
                }
            }
            let mut around: Vec<Vec<usize>> = vec![Vec::new(); n];
            let mut edges: Vec<Vec<(u32, u32)>> = vec![Vec::new(); n];
            for (fi, p) in polys.iter().enumerate() {
                for k in 0..p.len() {
                    around[p[k] as usize].push(fi);
                    let e = key(p[k], p[(k + 1) % p.len()]);
                    for v in [e.0, e.1] {
                        if !edges[v as usize].contains(&e) {
                            edges[v as usize].push(e);
                        }
                    }
                }
            }
            let mut vertex_point = vec![0usize; n];
            for i in 0..n {
                if around[i].is_empty() {
                    continue;
                }
                let border: Vec<(u32, u32)> = edges[i]
                    .iter()
                    .filter(|e| edge_faces[*e].len() == 1)
                    .copied()
                    .collect();
                let row = if border.len() == 2 {
                    let other = |e: (u32, u32)| if e.0 as usize == i { e.1 } else { e.0 };
                    let parts = [
                        (i, 0.75),
                        (other(border[0]) as usize, 0.125),
                        (other(border[1]) as usize, 0.125),
                    ];
                    combine(&next, &parts)
                } else if around[i].len() < 3 || !border.is_empty() {
                    // Corners and odd boundaries stay put.
                    next[i].clone()
                } else {
                    let valence = around[i].len() as f32;
                    let mut parts = Vec::new();
                    for &f in &around[i] {
                        parts.push((face_point[f], 1.0 / (valence * valence)));
                    }
                    let e = edges[i].len() as f32;
                    for &(a, b) in &edges[i] {
                        parts.push((a as usize, 1.0 / (valence * e)));
                        parts.push((b as usize, 1.0 / (valence * e)));
                    }
                    parts.push((i, (valence - 3.0) / valence));
                    combine(&next, &parts)
                };
                vertex_point[i] = next.len();
                next.push(row);
            }
            let mut grown = Vec::with_capacity(polys.len() * 4);
            for (fi, p) in polys.iter().enumerate() {
                let len = p.len();
                for k in 0..len {
                    grown.push(vec![
                        vertex_point[p[k] as usize] as u32,
                        edge_point[&key(p[k], p[(k + 1) % len])] as u32,
                        face_point[fi] as u32,
                        edge_point[&key(p[(k + len - 1) % len], p[k])] as u32,
                    ]);
                }
            }
            rows = next;
            polys = grown;
        }
        // Keep only the rows the last faces use, renumbered.
        let mut used: HashMap<u32, u32> = HashMap::new();
        let mut kept = Vec::new();
        let mut faces_out = Vec::with_capacity(polys.len());
        for p in &polys {
            let mut q = [0u32; 4];
            for (k, &v) in p.iter().enumerate() {
                q[k.min(3)] = *used.entry(v).or_insert_with(|| {
                    kept.push(rows[v as usize].clone());
                    (kept.len() - 1) as u32
                });
            }
            if p.len() == 3 {
                q[3] = q[2];
            }
            faces_out.push(q);
        }
        Self {
            rows: kept,
            faces: faces_out,
        }
    }

    pub fn apply<const N: usize>(&self, control: &[[f32; N]]) -> Vec<[f32; N]> {
        self.rows
            .iter()
            .map(|row| {
                let mut out = [0.0; N];
                for &(i, w) in row {
                    for (o, c) in out.iter_mut().zip(&control[i as usize]) {
                        *o += c * w;
                    }
                }
                out
            })
            .collect()
    }
}

/// A geometry's fixed render topology, and how to fill its vertices.
pub struct Mesh {
    pub indices: Vec<u32>,
    pub uvs: Vec<[f32; 2]>,
    /// The refined position behind each vertex.
    pos_of: Vec<u32>,
    shape: Kind,
}

enum Kind {
    Faces,
    Subdiv(Subdiv),
}

impl Mesh {
    pub fn new(g: &Geometry) -> Self {
        match g {
            Geometry::Faces { uvs, indices, .. } => Self {
                indices: indices.clone(),
                uvs: uvs.clone(),
                pos_of: (0..uvs.len() as u32).collect(),
                shape: Kind::Faces,
            },
            Geometry::Subdiv {
                rest,
                faces,
                uvs,
                uv_faces,
                levels,
            } => {
                let pos = Subdiv::new(faces, rest.positions.len(), *levels);
                let tex = Subdiv::new(uv_faces, uvs.len(), *levels);
                let tex_uvs = tex.apply(uvs);
                // A vertex for each position and texture coordinate pair.
                let mut index: HashMap<(u32, u32), u32> = HashMap::new();
                let (mut pos_of, mut out_uvs, mut indices) = (Vec::new(), Vec::new(), Vec::new());
                for (p, t) in pos.faces.iter().zip(&tex.faces) {
                    let mut corner = [0u32; 4];
                    for k in 0..4 {
                        corner[k] = *index.entry((p[k], t[k])).or_insert_with(|| {
                            pos_of.push(p[k]);
                            out_uvs.push(tex_uvs[t[k] as usize]);
                            (pos_of.len() - 1) as u32
                        });
                    }
                    indices.extend([corner[0], corner[1], corner[2]]);
                    if corner[3] != corner[2] {
                        indices.extend([corner[0], corner[2], corner[3]]);
                    }
                }
                Self {
                    indices,
                    uvs: out_uvs,
                    pos_of,
                    shape: Kind::Subdiv(pos),
                }
            }
        }
    }

    /// The vertices for one state of the geometry.
    pub fn vertices(&self, f: &Frame) -> Vec<Vertex> {
        match &self.shape {
            Kind::Faces => {
                let normals = f
                    .normals
                    .clone()
                    .unwrap_or_else(|| smooth(&f.positions, &self.indices));
                let tangents = f
                    .tangents
                    .clone()
                    .unwrap_or_else(|| tangents(&f.positions, &normals, &self.uvs, &self.indices));
                (0..f.positions.len())
                    .map(|i| Vertex {
                        pos: f.positions[i],
                        normal: normals[i],
                        tangent: tangents[i],
                        uv: self.uvs[i],
                        occ: f.occlusion.as_ref().map_or(1.0, |o| o[i]),
                    })
                    .collect()
            }
            Kind::Subdiv(op) => {
                let refined = op.apply(&f.positions);
                let occ = f
                    .occlusion
                    .as_ref()
                    .map(|o| op.apply(&o.iter().map(|v| [*v]).collect::<Vec<_>>()));
                let positions: Vec<[f32; 3]> =
                    self.pos_of.iter().map(|&p| refined[p as usize]).collect();
                // Normals are shared across texture seams: average by
                // refined position, then copy out.
                let by_pos: Vec<u32> = self
                    .indices
                    .iter()
                    .map(|&i| self.pos_of[i as usize])
                    .collect();
                let shared = smooth(&refined, &by_pos);
                let normals: Vec<[f32; 3]> =
                    self.pos_of.iter().map(|&p| shared[p as usize]).collect();
                let tangents = tangents(&positions, &normals, &self.uvs, &self.indices);
                (0..positions.len())
                    .map(|i| Vertex {
                        pos: positions[i],
                        normal: normals[i],
                        tangent: tangents[i],
                        uv: self.uvs[i],
                        occ: occ.as_ref().map_or(1.0, |o| o[self.pos_of[i] as usize][0]),
                    })
                    .collect()
            }
        }
    }

    /// Each triangle edge once, for wireframes.
    pub fn lines(&self) -> Vec<u32> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for t in self.indices.chunks_exact(3) {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if seen.insert(key(a, b)) {
                    out.extend([a, b]);
                }
            }
        }
        out
    }
}

/// Area-weighted smooth normals.
fn smooth(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut normals = vec![Vec3::ZERO; positions.len()];
    for t in indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(positions[t[k] as usize]));
        let n = (b - a).cross(c - a);
        for k in 0..3 {
            normals[t[k] as usize] += n;
        }
    }
    normals
        .into_iter()
        .map(|n| n.normalize_or(Vec3::Y).to_array())
        .collect()
}

/// Tangents along texture u, made perpendicular to the normal, with the
/// handedness of the texture mapping in w [I].
fn tangents(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    indices: &[u32],
) -> Vec<[f32; 4]> {
    let mut tan = vec![Vec3::ZERO; positions.len()];
    let mut bit = vec![Vec3::ZERO; positions.len()];
    for t in indices.chunks_exact(3) {
        let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(positions[t[k] as usize]));
        let [ua, ub, uc] = [0, 1, 2].map(|k| Vec2::from(uvs[t[k] as usize]));
        let (e1, e2, d1, d2) = (b - a, c - a, ub - ua, uc - ua);
        let det = d1.x * d2.y - d2.x * d1.y;
        if det.abs() < 1e-12 {
            continue;
        }
        let s = (e1 * d2.y - e2 * d1.y) / det;
        let r = (e2 * d1.x - e1 * d2.x) / det;
        for k in 0..3 {
            tan[t[k] as usize] += s;
            bit[t[k] as usize] += r;
        }
    }
    (0..positions.len())
        .map(|i| {
            let n = Vec3::from(normals[i]);
            let t = (tan[i] - n * n.dot(tan[i])).normalize_or(n.any_orthonormal_vector());
            let w = if n.cross(t).dot(bit[i]) < 0.0 {
                -1.0
            } else {
                1.0
            };
            [t.x, t.y, t.z, w]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quad_refines_to_sixteen_flat_quads() {
        let op = Subdiv::new(&[vec![0, 1, 2, 3]], 4, 2);
        assert_eq!(op.faces.len(), 16);
        let p = op.apply(&[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ]);
        assert_eq!(p.len(), 25);
        assert!(p.iter().all(|v| v[2] == 0.0));
        // Boundaries follow the cubic curve rule, inside the square.
        assert!(
            p.iter()
                .all(|v| (0.0..=1.0).contains(&v[0]) && (0.0..=1.0).contains(&v[1]))
        );
    }

    #[test]
    fn a_closed_cube_shrinks_towards_a_sphere() {
        let pts = [
            [-1.0, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [1.0, 1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0],
        ];
        let faces = vec![
            vec![0, 3, 2, 1],
            vec![4, 5, 6, 7],
            vec![0, 1, 5, 4],
            vec![2, 3, 7, 6],
            vec![1, 2, 6, 5],
            vec![3, 0, 4, 7],
        ];
        let op = Subdiv::new(&faces, 8, 2);
        for p in op.apply(&pts) {
            let r = Vec3::from(p).length();
            assert!(r < 1.0 && r > 0.5, "{r}");
        }
    }
}
