//! The static collision world the drones raycast against: PhysX 2.x cooked
//! triangle meshes ("NXS\x01MESH", version 1) of the level units' actors, in a
//! BVH for closest-hit rays.

use glam::{Mat4, Vec3};

use crate::res::reader::Rd;

/// Vertices and triangles of a cooked mesh (header, then nbVerts·float3, then
/// nbTris·3 indices of 8, 16 or 32 bits by the serial flags 0x8 / 0x10).
pub fn parse_nxs(d: &[u8]) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    if d.get(..8) != Some(b"NXS\x01MESH") {
        return None;
    }
    let mut r = Rd::at(d, 8);
    let _version = r.u32();
    let flags = r.u32();
    let _edge = r.f32();
    let _axis = r.u32();
    let _extent = r.f32();
    let nv = r.u32() as usize;
    let nt = r.u32() as usize;
    if nv > d.len() / 12 || nt > d.len() / 3 {
        return None;
    }
    let verts: Vec<Vec3> = (0..nv)
        .map(|_| Vec3::new(r.f32(), r.f32(), r.f32()))
        .collect();
    let idx = |r: &mut Rd| -> u32 {
        if flags & 0x8 != 0 {
            r.u8() as u32
        } else if flags & 0x10 != 0 {
            r.u16() as u32
        } else {
            r.u32()
        }
    };
    let tris = (0..nt)
        .map(|_| [idx(&mut r), idx(&mut r), idx(&mut r)])
        .collect();
    if r.bad {
        return None;
    }
    Some((verts, tris))
}

#[derive(Clone, Copy)]
struct Tri {
    a: Vec3,
    b: Vec3,
    c: Vec3,
}

struct Node {
    lo: Vec3,
    hi: Vec3,
    /// Leaf: first triangle and count; inner: left child index (right = left + 1).
    first: u32,
    count: u32,
}

#[derive(Default)]
pub struct Physics {
    tris: Vec<Tri>,
    nodes: Vec<Node>,
}

impl Physics {
    pub fn add_mesh(&mut self, pose: Mat4, verts: &[Vec3], tris: &[[u32; 3]]) {
        let w: Vec<Vec3> = verts.iter().map(|v| pose.transform_point3(*v)).collect();
        for t in tris {
            if let (Some(&a), Some(&b), Some(&c)) = (
                w.get(t[0] as usize),
                w.get(t[1] as usize),
                w.get(t[2] as usize),
            ) {
                self.tris.push(Tri { a, b, c });
            }
        }
    }

    pub fn build(&mut self) {
        self.nodes.clear();
        if self.tris.is_empty() {
            return;
        }
        let n = self.tris.len() as u32;
        self.nodes.push(Node {
            lo: Vec3::ZERO,
            hi: Vec3::ZERO,
            first: 0,
            count: n,
        });
        let mut stack = vec![0usize];
        while let Some(i) = stack.pop() {
            let (first, count) = (self.nodes[i].first as usize, self.nodes[i].count as usize);
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for t in &self.tris[first..first + count] {
                lo = lo.min(t.a).min(t.b).min(t.c);
                hi = hi.max(t.a).max(t.b).max(t.c);
            }
            self.nodes[i].lo = lo;
            self.nodes[i].hi = hi;
            if count <= 4 {
                continue;
            }
            let axis = (hi - lo).max_position();
            let slice = &mut self.tris[first..first + count];
            let key = |t: &Tri| (t.a + t.b + t.c)[axis];
            slice.select_nth_unstable_by(count / 2, |x, y| key(x).total_cmp(&key(y)));
            let left = self.nodes.len();
            self.nodes.push(Node {
                lo,
                hi,
                first: first as u32,
                count: (count / 2) as u32,
            });
            self.nodes.push(Node {
                lo,
                hi,
                first: (first + count / 2) as u32,
                count: (count - count / 2) as u32,
            });
            self.nodes[i].first = left as u32;
            self.nodes[i].count = 0;
            stack.push(left);
            stack.push(left + 1);
        }
    }

    /// Closest hit along `dir` (normalized) within `len`: (position, distance, normal).
    pub fn raycast(&self, from: Vec3, dir: Vec3, len: f32) -> Option<(Vec3, f32, Vec3)> {
        if self.nodes.is_empty() {
            return None;
        }
        let inv = dir.recip();
        let mut best: Option<(f32, Vec3)> = None;
        let mut stack = vec![0usize];
        while let Some(i) = stack.pop() {
            let n = &self.nodes[i];
            let t0 = (n.lo - from) * inv;
            let t1 = (n.hi - from) * inv;
            let tmin = t0.min(t1).max_element().max(0.0);
            let tmax = t0.max(t1).min_element().min(best.map_or(len, |b| b.0));
            if tmin > tmax {
                continue;
            }
            if n.count == 0 {
                stack.push(n.first as usize);
                stack.push(n.first as usize + 1);
                continue;
            }
            for t in &self.tris[n.first as usize..(n.first + n.count) as usize] {
                let e1 = t.b - t.a;
                let e2 = t.c - t.a;
                let p = dir.cross(e2);
                let det = e1.dot(p);
                if det.abs() < 1e-9 {
                    continue;
                }
                let s = from - t.a;
                let u = s.dot(p) / det;
                if !(0.0..=1.0).contains(&u) {
                    continue;
                }
                let q = s.cross(e1);
                let v = dir.dot(q) / det;
                if v < 0.0 || u + v > 1.0 {
                    continue;
                }
                let d = e2.dot(q) / det;
                if d >= 0.0 && d <= best.map_or(len, |b| b.0) {
                    let mut nrm = e1.cross(e2).normalize_or_zero();
                    if nrm.dot(dir) > 0.0 {
                        nrm = -nrm;
                    }
                    best = Some((d, nrm));
                }
            }
        }
        best.map(|(d, n)| (from + dir * d, d, n))
    }
}
