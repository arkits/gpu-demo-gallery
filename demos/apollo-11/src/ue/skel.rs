//! USkeletalMesh reference skeleton (bones and their reference pose), for
//! components attached to a skeletal mesh's bone (AttachSocketName).
//!
//! Native data after the properties: strip flags, imported bounds (origin,
//! extent, radius), materials (object + u32 bEnableShadowCasting each), then
//! FReferenceSkeleton: bones (FName, parent index) and the reference pose
//! (FTransform: quat, translation, scale; 40 bytes each).

use glam::{Quat, Vec3};

use super::pkg::{Package, Result, err};
use crate::scene::Transform;

pub struct Bone {
    pub name: String,
    pub parent: i32,
    /// relative to the parent bone
    pub local: Transform,
}

pub fn load(pkg: &Package, exp: i32) -> Result<Vec<Bone>> {
    if pkg.class_name(pkg.export(exp)) != "SkeletalMesh" {
        return err(format!("{}: not a skeletal mesh", pkg.path));
    }
    let (_, mut r) = pkg.read_props(exp)?;
    r.skip(2)?;
    r.skip(28)?;
    let mats = r.count()?;
    r.skip(mats * 8)?;
    let n = r.count()?;
    let mut bones = Vec::with_capacity(n);
    for _ in 0..n {
        let name = pkg.fname(&mut r)?;
        let parent = r.i32()?;
        bones.push(Bone { name, parent, local: Transform::default() });
    }
    if r.count()? != n {
        return err(format!("{}: bone pose count", pkg.path));
    }
    for b in &mut bones {
        let q = r.fs::<4>()?;
        let t = r.fs::<3>()?;
        let s = r.fs::<3>()?;
        b.local = Transform { rotation: Quat::from_array(q).normalize(), translation: Vec3::from(t), scale: Vec3::from(s) };
    }
    Ok(bones)
}

/// Component-space transform of the bone named `name` in the reference pose.
pub fn bone_component(bones: &[Bone], name: &str) -> Option<Transform> {
    let mut i = bones.iter().position(|b| b.name.eq_ignore_ascii_case(name))? as i32;
    let mut t = Transform::default();
    while i >= 0 {
        let b = bones.get(i as usize)?;
        t = t.under(&b.local);
        i = b.parent;
    }
    Some(t)
}
