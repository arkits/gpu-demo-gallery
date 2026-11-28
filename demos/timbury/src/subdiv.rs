//! Catmull-Clark subdivision of the viewer's cages (`NVSubdivisionMesh`,
//! filed `isCatmullClark`). The original tessellates them adaptively every
//! frame; the port refines each cage a fixed number of times as it loads [I],
//! carrying every smooth attribute (position, color, skin weights, morph
//! differences) through the same rules, so skinning and morphing still work
//! on the result. Texture coordinates are face-varying: they interpolate
//! linearly within each face, so UV seams neither crack nor smear.
use std::collections::HashMap;

use glam::{Vec2, Vec3};

/// A polygon cage: smooth attributes per welded point (`width` floats each,
/// position first) and faces of (point, texture coordinate) corners.
pub struct Cage {
    pub points: Vec<f32>,
    pub width: usize,
    pub faces: Vec<Vec<(u32, Vec2)>>,
}

impl Cage {
    fn point(&self, i: u32) -> &[f32] {
        &self.points[i as usize * self.width..(i as usize + 1) * self.width]
    }

    fn count(&self) -> usize {
        self.points.len() / self.width
    }

    /// One Catmull-Clark step: every n-gon becomes n quads.
    pub fn step(&self) -> Cage {
        let w = self.width;
        let np = self.count();
        let nf = self.faces.len();
        // Edges, each with the faces on it.
        let mut index: HashMap<(u32, u32), usize> = HashMap::new();
        let mut ends: Vec<(u32, u32)> = Vec::new();
        let mut sides: Vec<Vec<usize>> = Vec::new();
        let mut face_edges: Vec<Vec<usize>> = Vec::with_capacity(nf);
        for (fi, f) in self.faces.iter().enumerate() {
            let mut own = Vec::with_capacity(f.len());
            for k in 0..f.len() {
                let (a, b) = (f[k].0, f[(k + 1) % f.len()].0);
                let key = (a.min(b), a.max(b));
                let e = *index.entry(key).or_insert_with(|| {
                    ends.push(key);
                    sides.push(Vec::new());
                    ends.len() - 1
                });
                sides[e].push(fi);
                own.push(e);
            }
            face_edges.push(own);
        }
        let ne = ends.len();
        let mut out = vec![0.0f32; (np + nf + ne) * w];
        let add = |out: &mut [f32], at: usize, from: &[f32], scale: f32| {
            for (o, x) in out[at * w..(at + 1) * w].iter_mut().zip(from) {
                *o += x * scale;
            }
        };
        // Face points: the average of the corners.
        for (fi, f) in self.faces.iter().enumerate() {
            let s = 1.0 / f.len() as f32;
            for c in f {
                add(&mut out, np + fi, self.point(c.0), s);
            }
        }
        let (old, faces_out) = out.split_at_mut(np * w);
        let face_point = |fi: usize| &faces_out[fi * w..(fi + 1) * w];
        // Edge points: ends and neighboring face points inside; the midpoint
        // on a boundary (or where more than two faces meet, as a crease).
        let mut edge_points = vec![0.0f32; ne * w];
        for (e, &(a, b)) in ends.iter().enumerate() {
            let o = &mut edge_points[e * w..(e + 1) * w];
            let (pa, pb) = (self.point(a), self.point(b));
            if let [f0, f1] = sides[e][..] {
                let (q0, q1) = (face_point(f0), face_point(f1));
                for i in 0..w {
                    o[i] = (pa[i] + pb[i] + q0[i] + q1[i]) * 0.25;
                }
            } else {
                for i in 0..w {
                    o[i] = (pa[i] + pb[i]) * 0.5;
                }
            }
        }
        // Vertex points.
        let mut around_faces: Vec<Vec<usize>> = vec![Vec::new(); np];
        for (fi, f) in self.faces.iter().enumerate() {
            for c in f {
                around_faces[c.0 as usize].push(fi);
            }
        }
        let mut around_edges: Vec<Vec<usize>> = vec![Vec::new(); np];
        for (e, &(a, b)) in ends.iter().enumerate() {
            around_edges[a as usize].push(e);
            around_edges[b as usize].push(e);
        }
        for v in 0..np {
            let o = &mut old[v * w..(v + 1) * w];
            let p = self.point(v as u32);
            let edges = &around_edges[v];
            let border: Vec<usize> = edges
                .iter()
                .copied()
                .filter(|&e| sides[e].len() != 2)
                .collect();
            let other = |e: usize| {
                let (a, b) = ends[e];
                if a as usize == v { b } else { a }
            };
            if around_faces[v].is_empty() || (!border.is_empty() && border.len() != 2) {
                o.copy_from_slice(p);
            } else if border.len() == 2 {
                let (q0, q1) = (self.point(other(border[0])), self.point(other(border[1])));
                for i in 0..w {
                    o[i] = (6.0 * p[i] + q0[i] + q1[i]) * 0.125;
                }
            } else {
                let n = around_faces[v].len() as f32;
                let mut q = vec![0.0f32; w];
                for &fi in &around_faces[v] {
                    for (x, y) in q.iter_mut().zip(face_point(fi)) {
                        *x += y / n;
                    }
                }
                let m = edges.len() as f32;
                let mut r = vec![0.0f32; w];
                for &e in edges {
                    let (pa, pb) = (self.point(ends[e].0), self.point(ends[e].1));
                    for i in 0..w {
                        r[i] += (pa[i] + pb[i]) * 0.5 / m;
                    }
                }
                for i in 0..w {
                    o[i] = (q[i] + 2.0 * r[i] + (n - 3.0) * p[i]) / n;
                }
            }
        }
        let mut points = out;
        points[(np + nf) * w..].copy_from_slice(&edge_points);
        // Quads: corner, next edge, face, previous edge (the winding stays).
        let mut faces = Vec::with_capacity(nf * 4);
        for (fi, f) in self.faces.iter().enumerate() {
            let k = f.len();
            let centre = f.iter().map(|c| c.1).sum::<Vec2>() / k as f32;
            for i in 0..k {
                let (prev, here, next) = (f[(i + k - 1) % k], f[i], f[(i + 1) % k]);
                let e_next = face_edges[fi][i];
                let e_prev = face_edges[fi][(i + k - 1) % k];
                faces.push(vec![
                    (here.0, here.1),
                    ((np + nf + e_next) as u32, (here.1 + next.1) * 0.5),
                    ((np + fi) as u32, centre),
                    ((np + nf + e_prev) as u32, (prev.1 + here.1) * 0.5),
                ]);
            }
        }
        Cage {
            points,
            width: w,
            faces,
        }
    }
}

/// A refined cage as triangles over vertices that are unique in point and
/// texture coordinate, with normals from the welded surface and tangents
/// along +u.
pub struct Refined {
    /// The welded point each vertex came from.
    pub point: Vec<u32>,
    pub uv: Vec<Vec2>,
    pub normal: Vec<Vec3>,
    pub tangent: Vec<Vec3>,
    pub indices: Vec<u32>,
}

pub fn refine(cage: &Cage) -> Refined {
    let w = cage.width;
    let position = |p: u32| Vec3::from_slice(&cage.points[p as usize * w..]);
    let mut slots: HashMap<(u32, [u32; 2]), u32> = HashMap::new();
    let mut point = Vec::new();
    let mut uv = Vec::new();
    let mut indices = Vec::new();
    for f in &cage.faces {
        let ids: Vec<u32> = f
            .iter()
            .map(|&(p, t)| {
                *slots
                    .entry((p, [t.x.to_bits(), t.y.to_bits()]))
                    .or_insert_with(|| {
                        point.push(p);
                        uv.push(t);
                        point.len() as u32 - 1
                    })
            })
            .collect();
        for i in 1..ids.len().saturating_sub(1) {
            indices.extend([ids[0], ids[i], ids[i + 1]]);
        }
    }
    // Normals on the welded points, so seams shade as one surface.
    let mut welded = vec![Vec3::ZERO; cage.count()];
    let mut tangent = vec![Vec3::ZERO; point.len()];
    for t in indices.chunks_exact(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| i as usize);
        let (pa, pb, pc) = (position(point[a]), position(point[b]), position(point[c]));
        let n = (pb - pa).cross(pc - pa);
        for &v in &[a, b, c] {
            welded[point[v] as usize] += n;
        }
        let (e1, e2) = (pb - pa, pc - pa);
        let (d1, d2) = (uv[b] - uv[a], uv[c] - uv[a]);
        let det = d1.x * d2.y - d2.x * d1.y;
        if det.abs() > 1e-12 {
            let du = (e1 * d2.y - e2 * d1.y) / det;
            for &v in &[a, b, c] {
                tangent[v] += du;
            }
        }
    }
    let normal: Vec<Vec3> = point
        .iter()
        .map(|&p| welded[p as usize].normalize_or_zero())
        .collect();
    for (t, n) in tangent.iter_mut().zip(&normal) {
        let along = *t - *n * n.dot(*t);
        *t = if along.length_squared() > 1e-12 {
            along.normalize()
        } else {
            n.any_orthonormal_vector()
        };
    }
    Refined {
        point,
        uv,
        normal,
        tangent,
        indices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> Cage {
        let p = [
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [1., 0., 1.],
            [1., 1., 1.],
            [0., 1., 1.],
        ];
        let quads = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [2, 3, 7, 6],
            [1, 2, 6, 5],
            [3, 0, 4, 7],
        ];
        Cage {
            points: p.iter().flatten().copied().collect(),
            width: 3,
            faces: quads
                .iter()
                .map(|q| q.iter().map(|&i| (i, Vec2::ZERO)).collect())
                .collect(),
        }
    }

    #[test]
    fn a_closed_cube_rounds_toward_a_ball() {
        let once = cube().step();
        assert_eq!((once.count(), once.faces.len()), (26, 24));
        // A cube's corner moves inward to (1/3·(face) + ...) = 5/18 + 4/9 ...
        let corner = Vec3::from_slice(once.point(0));
        let expected = Vec3::splat(2.0 / 9.0);
        assert!(corner.abs_diff_eq(expected, 1e-5), "{corner}");
        let twice = once.step();
        let centre = Vec3::splat(0.5);
        let radii: Vec<f32> = (0..twice.count())
            .map(|i| (Vec3::from_slice(twice.point(i as u32)) - centre).length())
            .collect();
        let (lo, hi) = radii
            .iter()
            .fold((f32::MAX, 0.0f32), |(l, h), r| (l.min(*r), h.max(*r)));
        assert!(hi / lo < 1.4, "{lo} {hi}");
    }

    #[test]
    fn open_edges_keep_their_curve_and_uvs_stay_per_face() {
        // One quad: a boundary everywhere.
        let cage = Cage {
            points: vec![0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0.],
            width: 3,
            faces: vec![vec![
                (0, Vec2::new(0., 0.)),
                (1, Vec2::new(1., 0.)),
                (2, Vec2::new(1., 1.)),
                (3, Vec2::new(0., 1.)),
            ]],
        };
        let r = refine(&cage.step());
        assert_eq!(r.indices.len(), 4 * 6);
        assert!(r.uv.iter().any(|t| *t == Vec2::splat(0.5)));
        for n in &r.normal {
            assert!(n.abs_diff_eq(Vec3::Z, 1e-5));
        }
        // The boundary rule rounds the corners while u stays linear, so +u
        // only roughly follows +x.
        for t in &r.tangent {
            assert!(t.dot(Vec3::X) > 0.9 && t.z.abs() < 1e-5, "{t}");
        }
    }
}
