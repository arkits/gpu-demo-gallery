//! CPU ray casts against the loaded models (the original used nvtraverser::RayIntersectTraverser
//! for Set Focus, Set Pivot and Get Material).

use glam::Vec3;

use crate::model::GpuModel;

pub struct Hit {
    pub t: f32,
    /// 0 environment, 1 vehicle.
    pub element: usize,
    pub material: usize,
}

fn p(m: &GpuModel, i: u32) -> Vec3 {
    let i = i as usize * 3;
    Vec3::new(m.pos[i], m.pos[i + 1], m.pos[i + 2])
}

fn tri_t(m: &GpuModel, t: [u32; 4], o: Vec3, d: Vec3, tmax: f32) -> Option<f32> {
    let (p0, p1, p2) = (p(m, t[0]), p(m, t[1]), p(m, t[2]));
    let e1 = p1 - p0;
    let e2 = p2 - p0;
    let h = d.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-12 {
        return None;
    }
    let f = 1.0 / a;
    let s = o - p0;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * d.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * e2.dot(q);
    (t > 1e-4 && t < tmax).then_some(t)
}

pub fn cast(models: &[&GpuModel], o: Vec3, d: Vec3) -> Option<Hit> {
    let inv = Vec3::ONE / d;
    let mut best: Option<Hit> = None;
    for (mi, m) in models.iter().enumerate() {
        let mut stack = vec![0usize];
        while let Some(ni) = stack.pop() {
            let n = &m.nodes[ni];
            let lo = (Vec3::from(n.lo) - o) * inv;
            let hi = (Vec3::from(n.hi) - o) * inv;
            let tn = lo.min(hi).max_element().max(0.0);
            let tf = lo.max(hi).min_element();
            let tmax = best.as_ref().map(|b| b.t).unwrap_or(f32::INFINITY);
            if tf < tn || tn > tmax {
                continue;
            }
            if n.n > 0 {
                for i in n.a..n.a + n.n {
                    let tri = m.tris[i as usize];
                    let tmax = best.as_ref().map(|b| b.t).unwrap_or(f32::INFINITY);
                    if let Some(t) = tri_t(m, tri, o, d, tmax) {
                        best = Some(Hit {
                            t,
                            element: mi,
                            material: tri[3] as usize,
                        });
                    }
                }
            } else if n.lo[0] <= n.hi[0] {
                stack.push(n.a as usize);
                stack.push(n.a as usize + 1);
            }
        }
    }
    best
}
