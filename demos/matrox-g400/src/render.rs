//! si_Render: the exe transforms and lights on the CPU and hands Direct3D 6 transformed
//! vertices (FVF 0x144, 0x244). Triangles with a vertex behind the near plane are dropped,
//! never clipped (0x44ea50); backs are culled on the CPU (0x44eb40).
use crate::d3d::{self, Device, Source, Vertex};
use crate::scene::{self, Scene};

/// The camera's projection for one pass (0x44df50) and the current model's view matrix
/// (0x44dcc0), which the exe keeps in globals.
#[derive(Clone)]
pub struct View {
    pub w: f32,
    pub h: f32,
    pub half_w: f32,
    pub half_h: f32,
    pub near: f32,
    pub far: f32,
    pub sx: f32,
    pub sy: f32,
    /// right, up, forward.
    pub basis: [[f32; 3]; 3],
    pub eye: [f32; 3],
    /// Model to view: rows, then translation (DAT_004b9f18, DAT_004b9f3c).
    pub m: [[f32; 3]; 4],
    /// 2 the main pass, 3 the water's reflection (backs flip).
    pub mode: u32,
}

impl View {
    pub fn new(cam: &scene::Camera, w: f32, h: f32, mirror: bool) -> Self {
        let aspect = h / (w * 0.75);
        let f = 1.0 / (cam.fov * 0.008_726_646).tan();
        let (half_w, half_h) = (w * 0.5, h * 0.5);
        let mut basis = cam.basis;
        let mut eye = cam.eye;
        if mirror {
            // si_Water flips the camera through y = 0 (0x453480).
            for b in &mut basis {
                b[1] = -b[1];
            }
            eye[1] = -eye[1];
        }
        Self {
            w,
            h,
            half_w,
            half_h,
            near: cam.near,
            far: cam.far,
            sx: half_w * f,
            sy: -(aspect * half_w) * f,
            basis,
            eye,
            m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]],
            mode: if mirror { 3 } else { 2 },
        }
    }

    /// The model's world matrix into view space (0x44dcc0).
    pub fn set_model(&mut self, w: &[[f32; 3]; 4]) {
        let b = self.basis;
        for r in 0..3 {
            for c in 0..3 {
                self.m[r][c] = w[r][0] * b[c][0] + w[r][1] * b[c][1] + w[r][2] * b[c][2];
            }
        }
        for c in 0..3 {
            let t = w[3][0] * b[c][0] + w[3][1] * b[c][1] + w[3][2] * b[c][2];
            self.m[3][c] =
                t - (b[c][1] * self.eye[1] + b[c][0] * self.eye[0] + b[c][2] * self.eye[2]);
        }
    }

    /// A world-space point into the current model's frame (light +0x164).
    pub fn to_local(w: &[[f32; 3]; 4], p: [f32; 3]) -> [f32; 3] {
        let d = [p[0] - w[3][0], p[1] - w[3][1], p[2] - w[3][2]];
        [0, 1, 2].map(|r| w[r][0] * d[0] + w[r][1] * d[1] + w[r][2] * d[2])
    }

    /// 0x44e4a0: screen x, y, z and 1/w, and the outcode (1 behind the near plane,
    /// 2 left, 4 right, 8 above, 0x10 below).
    pub fn project(&self, p: [f32; 3]) -> ([f32; 4], u8) {
        let m = &self.m;
        let x = m[1][0] * p[1] + m[2][0] * p[2] + m[0][0] * p[0] + m[3][0];
        let y = m[1][1] * p[1] + m[2][1] * p[2] + m[0][1] * p[0] + m[3][1];
        let z = m[1][2] * p[1] + m[2][2] * p[2] + m[0][2] * p[0] + m[3][2];
        if z <= self.near {
            return ([x, y, z, 0.0], 1);
        }
        let rhw = 1.0 / z;
        let sx = rhw * x * self.sx + self.half_w;
        let sy = rhw * y * self.sy + self.half_h;
        let mut f = 0;
        if sx < 0.0 {
            f |= 2;
        }
        if self.w < sx {
            f |= 4;
        }
        if sy < 0.0 {
            f |= 8;
        }
        if self.h < sy {
            f |= 0x10;
        }
        ([sx, sy, 1.0 - self.near * rhw, rhw], f)
    }
}

/// Lit, transformed vertices of a model, as DAT_0051d0bc holds them.
pub struct Batch {
    pub v: Vec<Vertex>,
    pub flags: Vec<u8>,
}

/// Textures on the device, by scene texture index.
pub struct Gpu<'a> {
    pub tex: &'a [d3d::TextureId],
}

/// Keeps triangles with no vertex behind the near plane and not all off one side
/// (0x44ea50); with `cull`, also only those facing the camera (0x44eb40).
pub fn visible(b: &Batch, idx: &[u16], cull: Option<bool>) -> Vec<u16> {
    let mut out = Vec::with_capacity(idx.len());
    for t in idx.chunks_exact(3) {
        let (a, bb, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let (fa, fb, fc) = (b.flags[a], b.flags[bb], b.flags[c]);
        if (fa | fb | fc) & 1 != 0 || fa & fb & fc & 0x1e != 0 {
            continue;
        }
        if let Some(normal) = cull {
            let (p0, p1, p2) = (b.v[a].pos, b.v[bb].pos, b.v[c].pos);
            let cross = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p2[0] - p0[0]) * (p1[1] - p0[1]);
            // DAT_004b9ec0: the sign bit kept is the inverse of the mode's.
            let keep = if normal {
                cross.to_bits() >> 31 == 1
            } else {
                cross.to_bits() >> 31 == 0
            };
            if !keep {
                continue;
            }
        }
        out.extend_from_slice(t);
    }
    out
}

/// The lights that reach a lit model (0x44ed20), in the model's frame.
pub struct LocalLight {
    pub pos: [f32; 3],
    pub color: [f32; 3],
    pub inv_outer: f32,
}

/// Adds a point light to a vertex colour (0x4483c0): (1/d - 1/outer) times the unnormal-
/// ized facing, times 255 and the light colour, saturating per channel.
fn light_vertex(color: &mut u32, p: [f32; 3], n: [f32; 3], l: &LocalLight) {
    let d = [p[0] - l.pos[0], p[1] - l.pos[1], p[2] - l.pos[2]];
    let facing = -(d[2] * n[2] + d[1] * n[1] + d[0] * n[0]);
    if facing < 0.0 {
        return;
    }
    let near = 1.0 / (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - l.inv_outer;
    if near < 0.0 {
        return;
    }
    let k = near * facing * 255.0;
    let add = |shift: u32, c: f32, col: &mut u32| {
        let v = ((*col >> shift) & 0xff) + (k * c) as i32 as u32;
        let v = v.min(255);
        *col = (*col & !(0xff << shift)) | (v << shift);
    };
    add(16, l.color[0], color);
    add(8, l.color[1], color);
    add(0, l.color[2], color);
}

/// si_Render's model draw (0x44eed0).
pub fn draw_model(
    dev: &mut Device,
    gpu: &Gpu,
    scene: &Scene,
    view: &View,
    model: usize,
    lights: &[usize],
) -> (usize, usize) {
    let m = &scene.models[model];
    let Some(mesh) = &m.mesh else { return (0, 0) };
    let mut tris = 0;
    // Lights within reach of the model's bounding sphere (local frame).
    let mut near = Vec::new();
    if m.flags & scene::LIT != 0 {
        for &li in lights {
            let l = &scene.lights[li];
            let lp = View::to_local(&m.world, l.pos);
            let c = mesh.center;
            let d =
                ((c[1] - lp[1]).powi(2) + (c[0] - lp[0]).powi(2) + (c[2] - lp[2]).powi(2)).sqrt();
            if d - mesh.radius - l.outer < 0.0 {
                near.push(LocalLight {
                    pos: lp,
                    color: l.color,
                    inv_outer: l.inv_outer,
                });
            }
        }
    }
    let bump_light = m.bump_light.filter(|_| scene.config.bumpmapping);
    let bumpy = bump_light.is_some()
        && mesh.groups.iter().any(|(s, i)| {
            !i.is_empty() && scene.materials[m.materials[*s]].flags & scene::BUMP != 0
        });
    // Transform (0x44e5d0) or, for bump models, transform with a second, planar uv set
    // facing the light (0x44e8c0).
    let mut b = Batch {
        v: Vec::with_capacity(mesh.vertices.len()),
        flags: Vec::with_capacity(mesh.vertices.len()),
    };
    let (mut ku, mut kv, mut kd) = (0.0, 0.0, 0.0);
    let basis = m.bump_basis;
    if bumpy && let Some(li) = bump_light {
        let lp = scene.lights[li].pos;
        let o = basis[3];
        let d = [lp[0] - o[0], lp[1] - o[1], lp[2] - o[2]];
        let a = basis[0];
        ku = d[1] * a[1] + d[2] * a[2] + d[0] * a[0];
        if Some(li) == scene.bumpchest {
            kd = 0.4;
            ku -= 0.3;
        } else {
            let n = basis[1];
            kd = (d[0] * n[0] + d[1] * n[1] + d[2] * n[2]) * 0.2;
        }
        let bb = basis[2];
        kv = d[1] * bb[1] + d[2] * bb[2] + d[0] * bb[0];
    }
    for v in &mesh.vertices {
        let (pos, f) = view.project(v.p);
        let mut tl = Vertex {
            pos,
            normal: [0.0; 3],
            diffuse: v.color,
            specular: 0,
            uv: [[0.0; 2]; d3d::STAGES],
        };
        tl.uv[0] = [m.uv[0] + v.uv[0], m.uv[1] + v.uv[1]];
        if bumpy {
            let o = basis[3];
            let d = [v.p[0] - o[0], v.p[1] - o[1], v.p[2] - o[2]];
            let (a, bb) = (basis[0], basis[2]);
            tl.uv[1] = [
                ((d[1] * a[1] + d[2] * a[2] + d[0] * a[0]) - ku) * kd + 0.5,
                ((d[1] * bb[1] + d[2] * bb[2] + d[0] * bb[0]) - kv) * kd + 0.5,
            ];
        }
        b.v.push(tl);
        b.flags.push(f);
    }
    // Per-frame lit marks on the colour's low bit (0x44ec90).
    let normal = view.mode == 2;
    let cpu_cull = true; // DAT_004ad208
    dev.set_render_state(d3d::CULLMODE, 1);
    dev.set_render_state(d3d::SRCBLEND, 5);
    dev.set_render_state(d3d::DESTBLEND, 6);
    dev.set_render_state(d3d::ALPHAREF, 1);
    dev.set_render_state(d3d::ALPHAFUNC, 7);
    let mut any = false;
    for (slot, idx) in &mesh.groups {
        if idx.is_empty() {
            continue;
        }
        let mat = &scene.materials[m.materials[*slot]];
        let cull = if bumpy || !cpu_cull || mat.flags & scene::TWO_SIDED != 0 {
            None
        } else {
            Some(normal)
        };
        let list = visible(&b, idx, cull);
        if !bumpy {
            for &i in &list {
                let i = i as usize;
                if b.v[i].diffuse & 1 == 0 {
                    let src = &mesh.vertices[i];
                    for l in &near {
                        light_vertex(&mut b.v[i].diffuse, src.p, src.n, l);
                    }
                    b.v[i].diffuse |= 1;
                }
            }
        }
        if list.is_empty() {
            continue;
        }
        tris += list.len() / 3;
        any = true;
        let tex = |t: Option<usize>| t.map(|t| gpu.tex[t]);
        if bumpy {
            bump_stages(
                dev,
                gpu,
                scene,
                mat,
                Some(m.bump_light) == Some(scene.bumpchest),
                scene.time,
            );
            dev.draw(d3d::TRIANGLELIST, 0x244, Source::Data(&b.v), Some(&list));
            // 0x44e260
            dev.set_texture_stage_state(0, d3d::COLOROP, 5);
            dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
            for s in 1..3 {
                dev.set_texture_stage_state(s, d3d::COLOROP, 1);
                dev.set_texture_stage_state(s, d3d::ALPHAOP, 1);
                dev.set_texture(s, None);
            }
        } else {
            // 0x44e300
            dev.set_texture(0, tex(mat.texture));
            if mat.flags & scene::BLEND != 0 {
                dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
                dev.set_render_state(d3d::ALPHATESTENABLE, 1);
                if mat.flags & scene::ADDITIVE != 0 {
                    dev.set_render_state(d3d::SRCBLEND, 2);
                    dev.set_render_state(d3d::DESTBLEND, 2);
                    dev.set_render_state(d3d::ZWRITEENABLE, 0);
                }
            }
            if mat.flags & scene::TWO_SIDED != 0 {
                dev.set_render_state(d3d::CULLMODE, 1);
            }
            for s in 1..3 {
                dev.set_texture(s, None);
                dev.set_texture_stage_state(s, d3d::COLOROP, 1);
                dev.set_texture_stage_state(s, d3d::ALPHAOP, 1);
            }
            dev.draw(d3d::TRIANGLELIST, 0x144, Source::Data(&b.v), Some(&list));
            // 0x44e430
            if mat.flags & scene::BLEND != 0 {
                dev.set_render_state(d3d::ALPHATESTENABLE, 0);
                dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
                if mat.flags & scene::ADDITIVE != 0 {
                    dev.set_render_state(d3d::SRCBLEND, 5);
                    dev.set_render_state(d3d::DESTBLEND, 6);
                    dev.set_render_state(d3d::ZWRITEENABLE, 1);
                }
            }
        }
    }
    (tris, usize::from(any))
}

/// The bump stages (0x44e000): base texture, then the bump map lighting the environment
/// picture by luminance, the environment picture brightened four times.
fn bump_stages(
    dev: &mut Device,
    gpu: &Gpu,
    scene: &Scene,
    mat: &scene::Material,
    chest: bool,
    t: f32,
) {
    let (Some(base), Some(bump), Some(env)) = (mat.texture, mat.bump, mat.envmap) else {
        return;
    };
    // For bumpstone the exe passes its stack argument's bits as the scale: a pointer,
    // a denormal float, so the matrix is in effect zero; the env map is clamped.
    let s = if chest {
        (t * 3.0).sin() + 1.0
    } else {
        dev.set_texture_stage_state(2, d3d::ADDRESS, 3);
        0.0
    } * 0.35;
    dev.set_texture(0, Some(gpu.tex[base]));
    dev.set_texture(1, Some(gpu.tex[bump]));
    let _ = scene;
    dev.set_texture_stage_state(1, d3d::TEXCOORDINDEX, 0);
    dev.set_texture_stage_state(1, d3d::COLOROP, d3d::BUMPENVMAPLUMINANCE);
    dev.set_texture_stage_state(1, d3d::COLORARG1, 2);
    dev.set_texture_stage_state(1, d3d::COLORARG2, 1);
    dev.set_texture_stage_state(1, d3d::BUMPENVMAT00, s.to_bits());
    dev.set_texture_stage_state(1, d3d::BUMPENVMAT01, 0);
    dev.set_texture_stage_state(1, d3d::BUMPENVMAT10, 0);
    dev.set_texture_stage_state(1, d3d::BUMPENVMAT11, s.to_bits());
    dev.set_texture_stage_state(1, d3d::BUMPENVLSCALE, 1.0f32.to_bits());
    dev.set_texture_stage_state(1, d3d::BUMPENVLOFFSET, 20.0f32.to_bits());
    dev.set_texture(2, Some(gpu.tex[env]));
    dev.set_texture_stage_state(2, d3d::TEXCOORDINDEX, 1);
    dev.set_texture_stage_state(2, d3d::COLOROP, 6);
    dev.set_texture_stage_state(2, d3d::COLORARG1, 2);
    dev.set_texture_stage_state(2, d3d::COLORARG2, 1);
}

/// The frustum test (0x44ee30): not every corner of the box off the same side, and the
/// box centre's screen depth for sorting.
pub fn in_view(view: &View, mesh: &scene::Mesh) -> Option<f32> {
    let mut all = 0xffu8;
    for c in &mesh.corners {
        all &= view.project(*c).1;
    }
    if all & 0x1f != 0 {
        return None;
    }
    Some(view.project(mesh.center).0[2])
}

/// The full-screen black quad that starts every pass (0x44f200), at depth 0.999 with
/// the depth test off: it clears colour and sets depth.
pub fn background(dev: &mut Device, view: &View) {
    dev.set_texture(0, None);
    dev.set_render_state(d3d::ZFUNC, 8);
    let v = |x: f32, y: f32| Vertex::screen(x, y, 0.999, 0.001).color(0xff00_0000);
    let q = [
        v(0.0, 0.0),
        v(view.w, 0.0),
        v(view.w, view.h),
        v(0.0, view.h),
    ];
    dev.draw(
        d3d::TRIANGLELIST,
        0x1c4,
        Source::Data(&q),
        Some(&[0, 1, 2, 0, 2, 3]),
    );
}

/// Shape animation (0x449550): positions between two shape keys, written into the mesh.
pub fn shape(mesh: &mut scene::Mesh, shapes: &[scene::Mesh], x: f32) {
    let n = shapes.len() as u32;
    if n == 0 {
        return;
    }
    let f = x.floor().max(0.0) as u32;
    let c = x.ceil().max(0.0) as u32;
    let (a, b) = (&shapes[(f % n) as usize], &shapes[(c % n) as usize]);
    let t = x - (f % n) as f32;
    let g = 1.0 - t;
    for (i, v) in mesh.vertices.iter_mut().enumerate() {
        let (Some(pa), Some(pb)) = (a.vertices.get(i), b.vertices.get(i)) else {
            break;
        };
        for k in 0..3 {
            v.p[k] = g * pa.p[k] + t * pb.p[k];
        }
    }
}
