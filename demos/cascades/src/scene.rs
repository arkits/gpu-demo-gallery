//! The look of a scene: noise transforms, lights, lichen textures and the
//! rock parameters, as presets store them and the random generators make them.
use glam::{Mat4, Quat, Vec3};

use crate::args::Args;
use crate::field::Field;
use crate::preset::{Preset, Xform};
use crate::render::Lights;

/// A Maya transform with zero pivots and rotation order xyz:
/// T * Rz * Ry * Rx * S (column vectors), angles in radians.
pub fn maya(rotation: [f32; 3], scale: [f32; 3], translation: [f32; 3]) -> Mat4 {
    let r = Quat::from_rotation_z(rotation[2])
        * Quat::from_rotation_y(rotation[1])
        * Quat::from_rotation_x(rotation[0]);
    Mat4::from_scale_rotation_translation(Vec3::from(scale), r, Vec3::from(translation))
}

#[derive(Clone, Debug)]
pub struct Scene {
    pub seeds: [u32; 64],
    /// 0x41df10's 8192 random doubles from the seeds (demo+0x2ce8).
    pub table: Vec<f64>,
    /// blobNoiseCoordXform1..3: translations (presets' MTX); the rotations are
    /// rock.nma's.
    pub blob_trans: [[f32; 3]; 3],
    pub bkg_rot: [[f32; 3]; 3],
    pub bkg_trans: [[f32; 3]; 3],
    /// 1-based lichen numbers and planar texture scales.
    pub lichen: [i32; 3],
    pub planar: [f32; 3],
    pub light_anim: bool,
    pub light_angle: f32,
    pub light_col: [[f32; 4]; 3],
    pub light_dir: [[f32; 3]; 3],
    pub octave: [Xform; 4],
    pub prewarp: [Xform; 4],
    pub field: Field,
}

impl Scene {
    pub fn from_preset(p: &Preset, grid: u32) -> Self {
        Self {
            seeds: p.seeds,
            table: Vec::new(),
            blob_trans: p.blob_rot,
            bkg_rot: p.bkg_rot,
            bkg_trans: p.bkg_trans,
            lichen: p.lichen,
            planar: p.planar,
            light_anim: p.light_anim,
            light_angle: p.light_angle,
            light_col: p.light_col,
            light_dir: p.light_dir,
            octave: p.octave.clone(),
            prewarp: p.prewarp.clone(),
            field: Field::from_meta(grid, &p.meta),
        }
    }

    /// 0x4261b0: lichen numbers past the available ones wrap around.
    pub fn lichens(&self, args: &Args) -> [i32; 3] {
        self.lichen.map(|l| {
            if l > args.lichens {
                (l - 1) % args.lichens + 1
            } else {
                l
            }
        })
    }

    pub fn bump_disp(&self, args: &Args) -> ([f32; 3], [f32; 3]) {
        let l = self.lichens(args);
        (
            l.map(|k| args.bump[(k - 1) as usize]),
            l.map(|k| args.disp[(k - 1) as usize]),
        )
    }

    /// 0x424960: LightCB.
    pub fn lights(&self) -> Lights {
        let mut col = self.light_col;
        for c in &mut col {
            c[3] = ((f64::from(c[0]) + f64::from(c[1]) + f64::from(c[2])) * 0.3333) as f32;
        }
        let mut avg = [0f32; 4];
        for (k, a) in avg.iter_mut().enumerate() {
            *a =
                ((f64::from(col[0][k]) + f64::from(col[1][k]) + f64::from(col[2][k])) / 3.0) as f32;
        }
        let (s, c) = (
            f64::from(self.light_angle).sin() as f32,
            f64::from(self.light_angle).cos() as f32,
        );
        let dir = self.light_dir.map(|d| {
            let x = (f64::from(d[0]) * f64::from(c) - f64::from(d[2]) * f64::from(s)) as f32;
            let z = (f64::from(d[2]) * f64::from(c) + f64::from(d[0]) * f64::from(s)) as f32;
            [x, d[1], z, 0.0]
        });
        Lights { col, avg, dir }
    }

    pub fn octave_mats(&self) -> [Mat4; 4] {
        self.octave
            .clone()
            .map(|x| maya(x.rotation, x.scale, x.translation))
    }

    pub fn prewarp_mats(&self) -> [Mat4; 4] {
        self.prewarp
            .clone()
            .map(|x| maya(x.rotation, x.scale, x.translation))
    }

    /// blobNoiseCoordXform1: rotation 73 -21 34 degrees (rock.nma).
    pub fn blob_xform1(&self) -> Mat4 {
        let r = [73.0f32, -21.0, 34.0].map(f32::to_radians);
        maya(r, [1.0; 3], self.blob_trans[0])
    }

    pub fn bkg_xforms(&self) -> [Mat4; 3] {
        std::array::from_fn(|i| maya(self.bkg_rot[i], [1.0; 3], self.bkg_trans[i]))
    }
}
