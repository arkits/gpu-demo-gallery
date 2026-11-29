//! Transform hierarchy: Maya transforms and joints, plain matrices.
//!
//! Column vectors. MayaTransform = T · RPT · RP · R · RA · RP⁻¹ · SPT · SP · S · SP⁻¹, with
//! R and RA Euler rotations in `rotationOrder` (the NVDemo framework's chain, see
//! gas-station/docs/ENGINE.md). MayaJoint = T · IS⁻¹ · JO · R · RO · S (Maya's joint
//! matrix). Matrices in files are row-major.

use crate::nma::Node;
use glam::{Mat4, Quat, Vec3};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Maya,
    Joint,
    Matrix,
}

#[derive(Clone, Debug, Default)]
pub struct Xf {
    pub name: String,
    pub parent: Option<usize>,
    pub kind: Kind,
    pub scale_pivot: Vec3,
    pub scale_pivot_translate: Vec3,
    pub scale: Vec3,
    pub rotation_pivot: Vec3,
    pub rotation_pivot_translate: Vec3,
    pub rotation_orientation: Vec3,
    pub rotation: Vec3,
    pub joint_orientation: Vec3,
    pub translation: Vec3,
    pub inverse_scale: Vec3,
    /// Axis order letters, e.g. `b"xyz"` (rotate about x first).
    pub order: [u8; 3],
    pub matrix: Mat4,
    /// Set by the application (physics, camera rigs): replaces the local matrix.
    pub override_local: Option<Mat4>,
    /// Set by the application: replaces the world matrix.
    pub override_world: Option<Mat4>,
    pub local: Mat4,
    pub world: Mat4,
    pub world_prev: Mat4,
    /// Inverse of the world matrix in the loaded pose (joints: inverse bind pose).
    pub bind_inv: Mat4,
}

fn v3(n: &Node, f: &str, d: Vec3) -> Vec3 {
    n.vec::<3>(f).map(Vec3::from).unwrap_or(d)
}

pub fn euler(r: Vec3, order: [u8; 3]) -> Mat4 {
    let mut m = Mat4::IDENTITY;
    for &a in &order {
        let rot = match a {
            b'x' => Mat4::from_rotation_x(r.x),
            b'y' => Mat4::from_rotation_y(r.y),
            _ => Mat4::from_rotation_z(r.z),
        };
        m = rot * m;
    }
    m
}

impl Xf {
    pub fn from_node(n: &Node, parent: Option<usize>) -> Xf {
        let order = n.str("rotationOrder").unwrap_or("xyz").as_bytes();
        let order = if order.len() == 3 {
            [order[0], order[1], order[2]]
        } else {
            *b"xyz"
        };
        let kind = match n.kind.as_str() {
            "MayaJoint" => Kind::Joint,
            "MatrixTransform" => Kind::Matrix,
            _ => Kind::Maya,
        };
        let matrix = n
            .vec::<16>("matrix")
            .map(|m| Mat4::from_cols_array(&m).transpose())
            .unwrap_or(Mat4::IDENTITY);
        Xf {
            name: n.name.clone(),
            parent,
            kind,
            scale_pivot: v3(n, "scalePivot", Vec3::ZERO),
            scale_pivot_translate: v3(n, "scalePivotTranslate", Vec3::ZERO),
            scale: v3(n, "scale", Vec3::ONE),
            rotation_pivot: v3(n, "rotationPivot", Vec3::ZERO),
            rotation_pivot_translate: v3(n, "rotationPivotTranslate", Vec3::ZERO),
            rotation_orientation: v3(n, "rotationOrientation", Vec3::ZERO),
            rotation: v3(n, "rotation", Vec3::ZERO),
            joint_orientation: v3(n, "jointOrientation", Vec3::ZERO),
            translation: v3(n, "translation", Vec3::ZERO),
            inverse_scale: v3(n, "inverseScale", Vec3::ONE),
            order,
            matrix,
            override_local: None,
            override_world: None,
            local: Mat4::IDENTITY,
            world: Mat4::IDENTITY,
            world_prev: Mat4::IDENTITY,
            bind_inv: Mat4::IDENTITY,
        }
    }

    pub fn compute_local(&self) -> Mat4 {
        if let Some(m) = self.override_local {
            return m;
        }
        match self.kind {
            Kind::Matrix => self.matrix,
            Kind::Maya => {
                let t = Mat4::from_translation(self.translation);
                let rpt = Mat4::from_translation(self.rotation_pivot_translate);
                let rp = Mat4::from_translation(self.rotation_pivot);
                let r = euler(self.rotation, self.order);
                let ra = euler(self.rotation_orientation, self.order);
                let spt = Mat4::from_translation(self.scale_pivot_translate);
                let sp = Mat4::from_translation(self.scale_pivot);
                let s = Mat4::from_scale(self.scale);
                t * rpt * rp * r * ra * rp.inverse() * spt * sp * s * sp.inverse()
            }
            Kind::Joint => {
                let t = Mat4::from_translation(self.translation);
                let is = Mat4::from_scale(Vec3::ONE / self.inverse_scale);
                let jo = euler(self.joint_orientation, *b"xyz");
                let r = euler(self.rotation, self.order);
                let ro = euler(self.rotation_orientation, *b"xyz");
                let s = Mat4::from_scale(self.scale);
                t * is * jo * r * ro * s
            }
        }
    }
}

#[derive(Default)]
pub struct Hierarchy {
    pub xf: Vec<Xf>,
    pub by_name: HashMap<String, usize>,
}

impl Hierarchy {
    pub fn add_tree(&mut self, n: &Node, parent: Option<usize>) {
        if !matches!(
            n.kind.as_str(),
            "MayaTransform" | "MayaJoint" | "MatrixTransform"
        ) {
            return;
        }
        if let Some(&i) = self.by_name.get(&n.name) {
            // A name defined again keeps its first definition, but the new definition's
            // children join it: `combined_rubble` hangs its pieces under its own
            // `BridgeGroup`, the root `combined_bridge` already defines.
            for c in n.nodes("children") {
                self.add_tree(c, Some(i));
            }
            return;
        }
        let i = self.xf.len();
        self.xf.push(Xf::from_node(n, parent));
        self.by_name.insert(n.name.clone(), i);
        for c in n.nodes("children") {
            self.add_tree(c, Some(i));
        }
    }

    pub fn get(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// Recompute every world matrix (parents precede children).
    pub fn update(&mut self) {
        for i in 0..self.xf.len() {
            let local = self.xf[i].compute_local();
            let parent = self.xf[i]
                .parent
                .map(|p| self.xf[p].world)
                .unwrap_or(Mat4::IDENTITY);
            let x = &mut self.xf[i];
            x.local = local;
            x.world = x.override_world.unwrap_or(parent * local);
        }
    }

    /// Move `child` under `parent`, keeping its local matrix (NVNode add child).
    /// Children must come after their parents for `update`; `child` is moved to the end
    /// with its subtree if needed.
    pub fn reparent(&mut self, child: &str, parent: &str) {
        let (Some(c), Some(p)) = (self.get(child), self.get(parent)) else {
            return;
        };
        self.xf[c].parent = Some(p);
        if p > c {
            // Rebuild the order: parents first.
            let n = self.xf.len();
            let mut order = Vec::with_capacity(n);
            let mut placed = vec![false; n];
            fn place(i: usize, xf: &[Xf], placed: &mut Vec<bool>, order: &mut Vec<usize>) {
                if placed[i] {
                    return;
                }
                if let Some(p) = xf[i].parent {
                    place(p, xf, placed, order);
                }
                placed[i] = true;
                order.push(i);
            }
            for i in 0..n {
                place(i, &self.xf, &mut placed, &mut order);
            }
            let mut remap = vec![0; n];
            for (new, &old) in order.iter().enumerate() {
                remap[old] = new;
            }
            let old = std::mem::take(&mut self.xf);
            let mut slots: Vec<Option<Xf>> = old.into_iter().map(Some).collect();
            for &o in &order {
                let mut x = slots[o].take().unwrap();
                x.parent = x.parent.map(|q| remap[q]);
                self.xf.push(x);
            }
            for v in self.by_name.values_mut() {
                *v = remap[*v];
            }
        }
    }

    /// Record the loaded pose as the bind pose.
    pub fn set_bind_pose(&mut self) {
        self.update();
        for x in &mut self.xf {
            x.bind_inv = x.world.inverse();
            x.world_prev = x.world;
        }
    }

    /// Keep this frame's matrices as the previous frame's (for velocity).
    pub fn store_prev(&mut self) {
        for x in &mut self.xf {
            x.world_prev = x.world;
        }
    }

    pub fn world(&self, name: &str) -> Mat4 {
        self.get(name)
            .map(|i| self.xf[i].world)
            .unwrap_or(Mat4::IDENTITY)
    }
}

/// Quaternion stored (w, x, y, z) as camera `orientation` fields do.
pub fn quat_wxyz(v: [f32; 4]) -> Quat {
    Quat::from_xyzw(v[1], v[2], v[3], v[0])
}
