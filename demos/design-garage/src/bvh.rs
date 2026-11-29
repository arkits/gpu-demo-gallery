//! Binned-SAH bounding volume hierarchy. OptiX built its own acceleration structures (the
//! scenixrt "Sbvh"/"Bvh" builders); any correct structure gives identical images because the
//! traversal reports the closest accepted intersection.

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug)]
pub struct Node {
    pub lo: [f32; 3],
    /// Internal: index of the left child (the right child follows it). Leaf: first triangle.
    pub a: u32,
    pub hi: [f32; 3],
    /// Triangle count of a leaf, 0 for internal nodes.
    pub n: u32,
}

#[derive(Clone, Copy)]
struct Aabb {
    lo: [f32; 3],
    hi: [f32; 3],
}

impl Aabb {
    const EMPTY: Aabb = Aabb {
        lo: [f32::INFINITY; 3],
        hi: [f32::NEG_INFINITY; 3],
    };
    fn grow(&mut self, o: &Aabb) {
        for k in 0..3 {
            self.lo[k] = self.lo[k].min(o.lo[k]);
            self.hi[k] = self.hi[k].max(o.hi[k]);
        }
    }
    fn grow_p(&mut self, p: [f32; 3]) {
        for k in 0..3 {
            self.lo[k] = self.lo[k].min(p[k]);
            self.hi[k] = self.hi[k].max(p[k]);
        }
    }
    fn area(&self) -> f32 {
        let d = [
            self.hi[0] - self.lo[0],
            self.hi[1] - self.lo[1],
            self.hi[2] - self.lo[2],
        ];
        if d[0] < 0.0 {
            return 0.0;
        }
        2.0 * (d[0] * d[1] + d[1] * d[2] + d[2] * d[0])
    }
}

pub struct Bvh {
    pub nodes: Vec<Node>,
    /// Triangle order: `order[i]` is the original index of the i-th leaf triangle.
    pub order: Vec<u32>,
}

const BINS: usize = 16;
const LEAF: usize = 4;

pub fn build(positions: &[[f32; 3]], tris: &[[u32; 3]]) -> Bvh {
    let n = tris.len();
    let mut boxes = Vec::with_capacity(n);
    let mut cent = Vec::with_capacity(n);
    for t in tris {
        let mut b = Aabb::EMPTY;
        for &i in t {
            b.grow_p(positions[i as usize]);
        }
        cent.push([
            (b.lo[0] + b.hi[0]) * 0.5,
            (b.lo[1] + b.hi[1]) * 0.5,
            (b.lo[2] + b.hi[2]) * 0.5,
        ]);
        boxes.push(b);
    }
    let mut order: Vec<u32> = (0..n as u32).collect();
    let mut nodes = vec![Node {
        lo: [0.0; 3],
        a: 0,
        hi: [0.0; 3],
        n: 0,
    }];
    // (node index, start, end)
    let mut work = vec![(0usize, 0usize, n)];
    while let Some((ni, s, e)) = work.pop() {
        let mut bb = Aabb::EMPTY;
        let mut cb = Aabb::EMPTY;
        for &t in &order[s..e] {
            bb.grow(&boxes[t as usize]);
            cb.grow_p(cent[t as usize]);
        }
        nodes[ni].lo = bb.lo;
        nodes[ni].hi = bb.hi;
        let count = e - s;
        let mut split = None;
        if count > LEAF {
            let mut best = (f32::INFINITY, 0usize, 0usize);
            for axis in 0..3 {
                let ext = cb.hi[axis] - cb.lo[axis];
                if ext <= 0.0 {
                    continue;
                }
                let mut bins = [(Aabb::EMPTY, 0usize); BINS];
                let scale = BINS as f32 / ext;
                for &t in &order[s..e] {
                    let b =
                        (((cent[t as usize][axis] - cb.lo[axis]) * scale) as usize).min(BINS - 1);
                    bins[b].0.grow(&boxes[t as usize]);
                    bins[b].1 += 1;
                }
                let mut right = [(0.0f32, 0usize); BINS];
                let (mut acc, mut cnt) = (Aabb::EMPTY, 0);
                for b in (1..BINS).rev() {
                    acc.grow(&bins[b].0);
                    cnt += bins[b].1;
                    right[b] = (acc.area(), cnt);
                }
                let (mut acc, mut cnt) = (Aabb::EMPTY, 0);
                for b in 0..BINS - 1 {
                    acc.grow(&bins[b].0);
                    cnt += bins[b].1;
                    let (ra, rc) = right[b + 1];
                    if cnt == 0 || rc == 0 {
                        continue;
                    }
                    let cost = acc.area() * cnt as f32 + ra * rc as f32;
                    if cost < best.0 {
                        best = (cost, axis, b);
                    }
                }
            }
            let leaf_cost = bb.area() * count as f32;
            if best.0.is_finite() && (best.0 < leaf_cost || count > 16) {
                let (axis, b) = (best.1, best.2);
                let scale = BINS as f32 / (cb.hi[axis] - cb.lo[axis]);
                let mut i = s;
                let mut j = e;
                while i < j {
                    let t = order[i] as usize;
                    let bin = (((cent[t][axis] - cb.lo[axis]) * scale) as usize).min(BINS - 1);
                    if bin <= b {
                        i += 1;
                    } else {
                        j -= 1;
                        order.swap(i, j);
                    }
                }
                if i > s && i < e {
                    split = Some(i);
                }
            }
            if split.is_none() && count > 16 {
                split = Some(s + count / 2);
            }
        }
        match split {
            Some(m) => {
                let l = nodes.len();
                nodes.push(Node {
                    lo: [0.0; 3],
                    a: 0,
                    hi: [0.0; 3],
                    n: 0,
                });
                nodes.push(Node {
                    lo: [0.0; 3],
                    a: 0,
                    hi: [0.0; 3],
                    n: 0,
                });
                nodes[ni].a = l as u32;
                nodes[ni].n = 0;
                work.push((l + 1, m, e));
                work.push((l, s, m));
            }
            None => {
                nodes[ni].a = s as u32;
                nodes[ni].n = count.max(1) as u32;
                if count == 0 {
                    // Empty tree: a leaf that can never be hit.
                    nodes[ni].lo = [1.0; 3];
                    nodes[ni].hi = [-1.0; 3];
                    nodes[ni].n = 0;
                }
            }
        }
    }
    Bvh { nodes, order }
}

/// Join two trees under a new root: [root, a.root, b.root, a.rest..., b.rest...].
/// `tri_offset_b` is added to the leaf triangle indices of `b`.
pub fn join(a: &[Node], b: &[Node], tri_offset_b: u32) -> Vec<Node> {
    let mut out = Vec::with_capacity(a.len() + b.len() + 1);
    let mut root = Node {
        lo: [0.0; 3],
        a: 1,
        hi: [0.0; 3],
        n: 0,
    };
    for k in 0..3 {
        root.lo[k] = a[0].lo[k].min(b[0].lo[k]);
        root.hi[k] = a[0].hi[k].max(b[0].hi[k]);
    }
    out.push(root);
    // a's node k (k >= 1) goes to 2 + k; b's node k (k >= 1) goes to 2 + a.len() - 1 + k.
    let ra = |k: u32| if k == 0 { 1 } else { k + 2 };
    let ob = 2 + a.len() as u32 - 1;
    let rb = |k: u32| if k == 0 { 2 } else { k + ob };
    let fix = |n: &Node, remap: &dyn Fn(u32) -> u32, toff: u32| -> Node {
        let mut m = *n;
        if m.n == 0 && m.lo[0] <= m.hi[0] {
            m.a = remap(m.a);
        } else if m.n > 0 {
            m.a += toff;
        }
        m
    };
    out.push(fix(&a[0], &ra, 0));
    out.push(fix(&b[0], &rb, tri_offset_b));
    out.extend(a[1..].iter().map(|n| fix(n, &ra, 0)));
    out.extend(b[1..].iter().map(|n| fix(n, &rb, tri_offset_b)));
    out
}
