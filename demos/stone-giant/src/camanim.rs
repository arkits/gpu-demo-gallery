//! Camera animations (`Application.sample_camera_animation`, 0x4d27b0): per
//! bone a position track, a rotation track and a scalar track (the field of
//! view on "Camera-lib"). Keys are interpolated linearly, except across a cut:
//! when the position moves a unit or more between the two keys around `t`
//! (0x4cf3c0), every track of that bone holds the earlier key.

use glam::{Quat, Vec3, Vec4};

use crate::res::reader::Rd;

pub struct CameraAnimation {
    pub bones: Vec<String>,
    pos: Vec<Vec<(f32, Vec3)>>,
    rot: Vec<Vec<(f32, Vec4)>>,
    scalar: Vec<Vec<(f32, f32)>>,
}

/// Index of the key with t_i <= t < t_{i+1} (0x4cee30); callers clamp the ends.
fn find<T>(keys: &[(f32, T)], t: f32) -> usize {
    let i = keys.partition_point(|k| k.0 <= t);
    i.saturating_sub(1).min(keys.len().saturating_sub(2))
}

impl CameraAnimation {
    pub fn parse(d: &[u8]) -> Option<CameraAnimation> {
        let mut r = Rd::new(d);
        let bones = r.list(|r| r.string());
        let pos = r.list(|r| r.list(|r| (r.f32(), Vec3::new(r.f32(), r.f32(), r.f32()))));
        let rot = r.list(|r| r.list(|r| (r.f32(), Vec4::new(r.f32(), r.f32(), r.f32(), r.f32()))));
        let scalar = r.list(|r| r.list(|r| (r.f32(), r.f32())));
        if r.bad {
            return None;
        }
        Some(CameraAnimation {
            bones,
            pos,
            rot,
            scalar,
        })
    }

    pub fn bone(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b == name)
    }

    pub fn length(&self) -> f32 {
        self.pos
            .iter()
            .filter_map(|k| k.last().map(|k| k.0))
            .fold(0.0, f32::max)
    }

    /// (position, rotation, scalar) of a bone at time t.
    pub fn sample(&self, bone: usize, t: f32) -> (Vec3, Quat, f32) {
        let pk = &self.pos[bone];
        // 0x4cf3c0: segment length decides the cut.
        let cut = pk.len() > 1 && pk[0].0 < t && t < pk[pk.len() - 1].0 && {
            let i = find(pk, t);
            pk[i].1.distance(pk[i + 1].1) >= 1.0
        };
        let p = match pk.len() {
            0 => Vec3::ZERO,
            _ if t <= pk[0].0 => pk[0].1,
            n if pk[n - 1].0 <= t => pk[n - 1].1,
            _ => {
                let i = find(pk, t);
                if cut {
                    pk[i].1
                } else {
                    let s = (t - pk[i].0) / (pk[i + 1].0 - pk[i].0);
                    pk[i].1 * (1.0 - s) + pk[i + 1].1 * s
                }
            }
        };
        let rk = &self.rot[bone];
        let q = match rk.len() {
            0 => Vec4::new(0.0, 0.0, 0.0, 1.0),
            _ if t <= rk[0].0 => rk[0].1,
            n if t >= rk[n - 1].0 => rk[n - 1].1,
            _ => {
                let i = find(rk, t);
                if cut {
                    rk[i].1
                } else {
                    let s = (t - rk[i].0) / (rk[i + 1].0 - rk[i].0);
                    let (a, b) = (rk[i].1, rk[i + 1].1);
                    // 0x4d1bf0: lerp on the shortest side, then normalize.
                    let v = if a.dot(b) >= 0.0 {
                        a + (b - a) * s
                    } else {
                        (b + a) * s - a
                    };
                    let l = v.length();
                    if l == 0.0 {
                        Vec4::new(0.0, 0.0, 0.0, 1.0)
                    } else {
                        v / l
                    }
                }
            }
        };
        let sk = &self.scalar[bone];
        let f = match sk.len() {
            0 => 0.0,
            _ if t <= sk[0].0 => sk[0].1,
            n if sk[n - 1].0 <= t => sk[n - 1].1,
            _ => {
                let i = find(sk, t);
                if cut {
                    sk[i].1
                } else {
                    let s = (t - sk[i].0) / (sk[i + 1].0 - sk[i].0);
                    (1.0 - s) * sk[i].1 + sk[i + 1].1 * s
                }
            }
        };
        (p, Quat::from_vec4(q), f)
    }
}
