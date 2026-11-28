//! What Remedy's Prism engine (e2mfc.dll) does with a chapter each frame: places every
//! part by its animation (Dawning.exe 0x4320b0, 0x439020), lights the vertices on the
//! CPU (P_VirtualObject::effects, P_PointLight::contribute), maps the secondary
//! textures (P_EnvironmentMapping, P_PhongMapping), fogs (the fog object, 0x415bd0),
//! and hands Direct3D the polygons, the opaque ones first, then the blended ones back
//! to front (P_Scene::render's sort buffers).
use crate::d3d::{self, Device, Source, TextureId, Vertex};
use crate::scene::{Anim, Blend, Chapter, Object, Primary, Secondary};

pub type M3 = [[f32; 3]; 3];

pub fn swap(v: [f32; 3]) -> [f32; 3] {
    [v[0], v[2], v[1]]
}

/// S m S with S the y/z swap: the matrix in the program's y-up space.
fn swap_m(m: &M3) -> M3 {
    [swap(m[0]), swap(m[2]), swap(m[1])]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { scale(a, 1.0 / l) } else { a }
}
pub fn mul(v: [f32; 3], m: &M3) -> [f32; 3] {
    [0, 1, 2].map(|c| v[0] * m[0][c] + v[1] * m[1][c] + v[2] * m[2][c])
}

/// A frame position as FUN_004320b0 takes it: wrapped (FUN_00435bb0), squeezed by
/// (n-1)/n when the animation neither loops nor stops between frames.
pub fn frame_pos(a: &Anim, frame: f32) -> (usize, usize, f32) {
    let n = a.vft.frames.max(1);
    let nf = n as f32;
    let mut t = if frame >= 0.0 {
        frame % nf
    } else {
        (nf - (-frame % nf)) % nf
    };
    if !a.looping && a.linear {
        t *= (nf - 1.0) / nf;
    }
    let i = t.floor();
    let f = if a.linear { t - i } else { 0.0 };
    let i = (i as usize).min(n - 1);
    (i, (i + 1) % n, f)
}

/// A part's rows and translation in the y-up space (0x439020).
pub fn node_transform(a: &Anim, node: usize, frame: f32) -> (M3, [f32; 3]) {
    let (i, j, f) = frame_pos(a, frame);
    let keys = &a.vft.node_keys[node];
    let m = |k: usize| {
        let v = a.vft.matrices[keys[k].0 as usize];
        [[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]]
    };
    let (mi, mj) = (m(i), m(j));
    let mut r = [[0.0; 3]; 3];
    for x in 0..3 {
        for y in 0..3 {
            r[x][y] = mi[x][y] * (1.0 - f) + mj[x][y] * f;
        }
    }
    let p = |k: usize| a.vft.positions[keys[k].1 as usize];
    let p = add(scale(p(i), 1.0 - f), scale(p(j), f));
    (swap_m(&r), scale(swap(p), a.scale))
}

/// A morph's place and its targets' weights this frame, both keys blended.
pub fn morph(a: &Anim, morph: usize, frame: f32) -> (M3, [f32; 3], Vec<(usize, f32)>) {
    let (i, j, f) = frame_pos(a, frame);
    let keys = &a.vft.morph_keys[morph];
    let m = |k: usize| {
        let v = a.vft.matrices[keys[k].matrix as usize];
        [[v[0], v[1], v[2]], [v[3], v[4], v[5]], [v[6], v[7], v[8]]]
    };
    let (mi, mj) = (m(i), m(j));
    let mut r = [[0.0; 3]; 3];
    for x in 0..3 {
        for y in 0..3 {
            r[x][y] = mi[x][y] * (1.0 - f) + mj[x][y] * f;
        }
    }
    let p = add(
        scale(a.vft.positions[keys[i].position as usize], 1.0 - f),
        scale(a.vft.positions[keys[j].position as usize], f),
    );
    let mut w = Vec::new();
    for (k, kf) in [(i, 1.0 - f), (j, f)] {
        let key = &keys[k];
        for t in 0..(key.count as usize).min(4) {
            w.push((key.targets[t] as usize, key.weights[t] * kf));
        }
    }
    (swap_m(&r), scale(swap(p), a.scale), w)
}

/// A camera's place from its VUE track (0x439c20, 0x43a280): rows right, up, forward
/// and the eye.
pub fn camera(a: &Anim, frame: f32) -> (M3, [f32; 3]) {
    let (i, j, f) = frame_pos(a, frame);
    let at = |k: usize| {
        let (p, t, roll, _) = a.vft.camera[k];
        let eye = scale(swap(a.vft.positions[p as usize]), a.scale);
        let target = scale(swap(a.vft.positions[t as usize]), a.scale);
        let fwd = norm(sub(target, eye));
        let up = norm(sub([0.0, 1.0, 0.0], scale(fwd, fwd[1])));
        let right = cross(up, fwd);
        let ang = roll * -0.017_453_292;
        let (s, c) = ang.sin_cos();
        let r0 = add(scale(right, c), scale(up, s));
        let r1 = add(scale(right, -s), scale(up, c));
        ([r0, r1, fwd], eye)
    };
    let ((mi, ei), (mj, ej)) = (at(i), at(j));
    let mut r = [[0.0; 3]; 3];
    for x in 0..3 {
        for y in 0..3 {
            r[x][y] = mi[x][y] * (1.0 - f) + mj[x][y] * f;
        }
    }
    (r, add(scale(ei, 1.0 - f), scale(ej, f)))
}

/// A light this frame: where, its color (negated for negative brightness), and ranges.
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub pos: [f32; 3],
    pub color: [f32; 3],
    pub brightness: f32,
    pub hotspot2: f32,
    pub falloff2: f32,
    pub flare: bool,
    pub flare_scale: f32,
    pub on: bool,
}

/// What the timeline says about one object this frame.
#[derive(Clone, Debug)]
pub struct State {
    pub anim: usize,
    pub frame: f32,
    pub visible: bool,
    pub part_visible: Vec<bool>,
    /// The vertex alpha object, 0 to 1.
    pub alpha: f32,
    pub uv_offset: Vec<[f32; 2]>,
}

impl State {
    pub fn new(o: &Object) -> Self {
        let first = o.anims.iter().position(Option::is_some).unwrap_or(0);
        Self {
            anim: first,
            frame: 0.0,
            visible: true,
            part_visible: vec![true; o.parts.len()],
            alpha: 1.0,
            uv_offset: vec![[0.0; 2]; o.parts.len()],
        }
    }
    pub fn anim<'a>(&self, o: &'a Object) -> Option<&'a Anim> {
        o.anims
            .get(self.anim)
            .and_then(Option::as_ref)
            .or_else(|| o.anims.iter().flatten().next())
    }
}

pub struct View {
    pub rows: M3,
    pub eye: [f32; 3],
    pub front: f32,
    pub back: f32,
    /// tan of half the horizontal field of view.
    pub tan_x: f32,
    pub aspect: f32,
}

impl View {
    pub fn to_view(&self, p: [f32; 3]) -> [f32; 3] {
        let d = sub(p, self.eye);
        [
            dot(d, self.rows[0]),
            dot(d, self.rows[1]),
            dot(d, self.rows[2]),
        ]
    }
    pub fn matrices(&self) -> (glam::Mat4, glam::Mat4) {
        let r = self.rows;
        let t = [
            -dot(self.eye, r[0]),
            -dot(self.eye, r[1]),
            -dot(self.eye, r[2]),
        ];
        let view = d3d::d3d_matrix([
            r[0][0], r[1][0], r[2][0], 0.0, r[0][1], r[1][1], r[2][1], 0.0, r[0][2], r[1][2],
            r[2][2], 0.0, t[0], t[1], t[2], 1.0,
        ]);
        let sx = 1.0 / self.tan_x;
        let sy = sx * self.aspect;
        let (n, f) = (self.front, self.back);
        let q = f / (f - n);
        let proj = d3d::d3d_matrix([
            sx,
            0.0,
            0.0,
            0.0,
            0.0,
            sy,
            0.0,
            0.0,
            0.0,
            0.0,
            q,
            1.0,
            0.0,
            0.0,
            -q * n,
            0.0,
        ]);
        (view, proj)
    }
}

fn pack(c: [f32; 4]) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    b(c[3]) << 24 | b(c[0]) << 16 | b(c[1]) << 8 | b(c[2])
}

/// One triangle waiting in a sort buffer.
struct Tri {
    depth: f32,
    material: (usize, usize),
    v: [Vertex; 3],
}

pub struct Frame<'a> {
    pub chapter: &'a Chapter,
    pub states: &'a [State],
    pub lights: &'a [Light],
    pub view: &'a View,
    pub tex: &'a [TextureId],
    pub white: TextureId,
    pub time: f32,
}

const FVF: u32 = d3d::FVF_XYZ | d3d::FVF_DIFFUSE | d3d::FVF_SPECULAR | 0x200;

struct Lists {
    opaque: Vec<Vec<Vertex>>,
    opaque_keys: Vec<(usize, usize)>,
    sorted: Vec<Tri>,
}

/// Every visible part's polygons, lit and mapped, into the device.
pub fn draw(f: &Frame, dev: &mut Device) {
    let ch = f.chapter;
    let mut lists = Lists {
        opaque: Vec::new(),
        opaque_keys: Vec::new(),
        sorted: Vec::new(),
    };
    for (oi, (o, st)) in ch.objects.iter().zip(f.states).enumerate() {
        if !st.visible {
            continue;
        }
        let Some(a) = st.anim(o) else { continue };
        let place = |pi: usize| -> Option<(M3, [f32; 3])> {
            let node = a.nodes.get(pi).copied().flatten().filter(|&n| n < 0x1000)?;
            let (r, t) = node_transform(a, node, st.frame);
            Some((if o.orthonormal { orthonormal(r) } else { r }, t))
        };
        if let Some(sk) = &o.skin {
            // The skeleton's parts are bones; its skin is what is seen (0x42feb0).
            let bones: Vec<Option<(M3, [f32; 3])>> = (0..o.parts.len()).map(place).collect();
            let so = &ch.objects[sk.object];
            let sp = &so.parts[sk.part];
            let mut pos = vec![[0.0f32; 3]; sp.local.len()];
            for &(v, bp, w, local) in &sk.weights {
                if let Some((r, t)) = bones[bp] {
                    pos[v as usize] = add(pos[v as usize], scale(add(mul(local, &r), t), w));
                }
            }
            let world: Vec<[f32; 3]> = sp.source.iter().map(|&v| pos[v as usize]).collect();
            let normal: Vec<[f32; 3]> = sk
                .normals
                .iter()
                .map(|list| {
                    let mut n = [0.0; 3];
                    for &(bp, w, nl) in list {
                        if let Some((r, _)) = bones[bp] {
                            n = add(n, scale(mul(nl, &r), w));
                        }
                    }
                    norm(n)
                })
                .collect();
            emit(
                f, &mut lists, sk.object, sp, &world, &normal, st, [0.0; 2], true,
            );
            continue;
        }
        if o.hidden {
            continue;
        }
        for (pi, part) in o.parts.iter().enumerate() {
            if !st.part_visible[pi] {
                continue;
            }
            if let Some(node) = a.nodes.get(pi).copied().flatten()
                && node >= 0x1000
            {
                // Vertex morphing (0x439020): the targets' shapes mixed by weight.
                let (r, t, weights) = morph(a, node - 0x1000, st.frame);
                let mut local = vec![[0.0f32; 3]; part.local.len()];
                for (mesh, w) in weights {
                    if let Some(src) = o.morph_local.get(mesh) {
                        for (v, l) in local.iter_mut().zip(src) {
                            *v = add(*v, scale(*l, w));
                        }
                    }
                }
                let faces: Vec<[usize; 3]> = part
                    .source
                    .chunks_exact(3)
                    .map(|c| [c[0] as usize, c[1] as usize, c[2] as usize])
                    .collect();
                let n = crate::scene::normals(&local, &faces, &o.meshes[part.mesh].smoothing);
                let world: Vec<[f32; 3]> = part
                    .source
                    .iter()
                    .map(|&v| add(mul(local[v as usize], &r), t))
                    .collect();
                let normal: Vec<[f32; 3]> = n.iter().flatten().map(|n| norm(mul(*n, &r))).collect();
                emit(
                    f,
                    &mut lists,
                    oi,
                    part,
                    &world,
                    &normal,
                    st,
                    st.uv_offset[pi],
                    false,
                );
                continue;
            }
            let Some((r, mut t)) = place(pi) else {
                continue;
            };
            if o.world {
                t = add(t, f.view.eye);
            }
            let world: Vec<[f32; 3]> = part.pos.iter().map(|p| add(mul(*p, &r), t)).collect();
            let normal: Vec<[f32; 3]> = part.normal.iter().map(|n| norm(mul(*n, &r))).collect();
            emit(
                f,
                &mut lists,
                oi,
                part,
                &world,
                &normal,
                st,
                st.uv_offset[pi],
                false,
            );
        }
    }
    let Lists {
        opaque,
        opaque_keys,
        mut sorted,
    } = lists;
    for (key, verts) in opaque_keys.iter().zip(&opaque) {
        set_material(f, dev, *key);
        dev.draw(d3d::TRIANGLELIST, FVF, Source::Data(verts), None);
    }
    sorted.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    let mut i = 0;
    while i < sorted.len() {
        let key = sorted[i].material;
        let mut verts = Vec::new();
        while i < sorted.len() && sorted[i].material == key {
            verts.extend(sorted[i].v);
            i += 1;
        }
        set_material(f, dev, key);
        dev.draw(d3d::TRIANGLELIST, FVF, Source::Data(&verts), None);
    }
}

/// Gram-Schmidt on the rows (CrossMode orthonormalized).
pub fn orthonormal(m: M3) -> M3 {
    let x = norm(m[0]);
    let y = norm(sub(m[1], scale(x, dot(x, m[1]))));
    let z = cross(x, y);
    let z = if dot(z, m[2]) < 0.0 {
        scale(z, -1.0)
    } else {
        z
    };
    [x, y, z]
}

/// One part's faces, lit, fogged and mapped (P_VirtualObject::effects), into the
/// opaque batches or the sort buffer.
fn emit(
    f: &Frame,
    lists: &mut Lists,
    oi: usize,
    part: &crate::scene::Part,
    world: &[[f32; 3]],
    normal: &[[f32; 3]],
    st: &State,
    off: [f32; 2],
    skinned: bool,
) {
    let ch = f.chapter;
    let o = &ch.objects[oi];
    let fog_start = ch.front + (ch.back - ch.front) * ch.fog_coeff;
    for fi in 0..part.face_material.len() {
        let mi = part.face_material[fi];
        if mi == u16::MAX || part.face_hidden[fi] {
            continue;
        }
        let m = &o.materials[mi as usize];
        if m.p.hide_object && !skinned {
            continue;
        }
        let mut tri = [Vertex::default(); 3];
        for c in 0..3 {
            let k = fi * 3 + c;
            let (p, nrm) = (world[k], normal[k]);
            let mut col = [1.0f32; 4];
            if m.p.gouraud && m.p.primary != Primary::None {
                let mut s = ch.ambient;
                for l in f.lights.iter().filter(|l| l.on) {
                    let d = sub(l.pos, p);
                    let d2 = dot(d, d);
                    if d2 >= l.falloff2 {
                        continue;
                    }
                    let ndl = dot(nrm, d);
                    if ndl <= 0.0 {
                        continue;
                    }
                    let att = if d2 > l.hotspot2 {
                        1.0 - (d2 - l.hotspot2) / (l.falloff2 - l.hotspot2)
                    } else {
                        1.0
                    };
                    let i = (l.brightness * ndl / d2.sqrt() * att).min(1.0);
                    for ch in 0..3 {
                        s[ch] += l.color[ch] * i;
                    }
                }
                col = [s[0], s[1], s[2], 1.0];
            }
            if m.p.primary == Primary::Solid {
                let sc = m.p.color.map(|v| v as f32 / 255.0);
                for ch in 0..3 {
                    col[ch] *= sc[ch];
                }
            }
            col[3] = if m.p.vertex_alpha { st.alpha } else { 1.0 };
            let fog = if m.p.fog() && ch.fogging {
                let d = dot(sub(p, f.view.eye), sub(p, f.view.eye)).sqrt();
                ((d - fog_start) / (ch.back - fog_start)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let uv = part.uv[k];
            let mut v = Vertex::at(glam_v(p));
            v.diffuse = pack(col);
            v.specular = pack([0.0, 0.0, 0.0, 1.0 - fog]);
            v.uv[0] = [uv[0] + off[0], uv[1] + off[1]];
            v.uv[1] = match m.p.secondary {
                Secondary::None => [0.0; 2],
                Secondary::Environment => [(nrm[0] + 1.0) * 0.5, 0.5 - nrm[1] * 0.5],
                Secondary::Phong => {
                    let nv = [dot(nrm, f.view.rows[0]), dot(nrm, f.view.rows[1])];
                    [(nv[0] + 1.0) * 0.5, 0.5 - nv[1] * 0.5]
                }
            };
            tri[c] = v;
        }
        let key = (oi, mi as usize);
        if m.p.blend == Blend::None && !m.p.vertex_alpha {
            let at = match lists.opaque_keys.iter().position(|k| *k == key) {
                Some(i) => i,
                None => {
                    lists.opaque_keys.push(key);
                    lists.opaque.push(Vec::new());
                    lists.opaque.len() - 1
                }
            };
            lists.opaque[at].extend(tri);
        } else {
            let c = scale(
                add(add(world[fi * 3], world[fi * 3 + 1]), world[fi * 3 + 2]),
                1.0 / 3.0,
            );
            lists.sorted.push(Tri {
                depth: f.view.to_view(c)[2],
                material: key,
                v: tri,
            });
        }
    }
}

fn glam_v(p: [f32; 3]) -> glam::Vec3 {
    glam::Vec3::new(p[0], p[1], p[2])
}

/// The material's layers as texture stages and blending (FUN_004433b0 and the driver).
fn set_material(f: &Frame, dev: &mut Device, (oi, mi): (usize, usize)) {
    let m = &f.chapter.objects[oi].materials[mi];
    let p = &m.p;
    let tex0 = match p.primary {
        Primary::Texture | Primary::TexturePs => Some(m.texture.map_or(f.white, |t| f.tex[t])),
        _ => None,
    };
    let filter = if p.primary == Primary::TexturePs {
        1
    } else {
        2
    };
    dev.set_texture(0, Some(tex0.unwrap_or(f.white)));
    dev.set_texture_stage_state(0, d3d::MAGFILTER, filter);
    dev.set_texture_stage_state(0, d3d::MINFILTER, filter);
    dev.set_texture_stage_state(0, d3d::MIPFILTER, if m.mipmaps > 1 { 1 } else { 0 });
    dev.set_texture_stage_state(0, d3d::COLOROP, d3d::MODULATE);
    dev.set_texture_stage_state(0, d3d::COLORARG1, d3d::TA_TEXTURE);
    dev.set_texture_stage_state(0, d3d::COLORARG2, d3d::TA_DIFFUSE);
    dev.set_texture_stage_state(0, d3d::ALPHAOP, d3d::MODULATE);
    dev.set_texture_stage_state(0, d3d::ALPHAARG1, d3d::TA_TEXTURE);
    dev.set_texture_stage_state(0, d3d::ALPHAARG2, d3d::TA_DIFFUSE);
    dev.set_texture_stage_state(0, d3d::TEXCOORDINDEX, 0);
    match (p.secondary, m.texture2) {
        (Secondary::None, _) | (_, None) => {
            dev.set_texture(1, None);
            dev.set_texture_stage_state(1, d3d::COLOROP, d3d::DISABLE);
            dev.set_texture_stage_state(1, d3d::ALPHAOP, d3d::DISABLE);
        }
        (_, Some(t2)) => {
            let filter = if p.secondary_filtered { 2 } else { 1 };
            dev.set_texture(1, Some(f.tex[t2]));
            dev.set_texture_stage_state(1, d3d::MAGFILTER, filter);
            dev.set_texture_stage_state(1, d3d::MINFILTER, filter);
            dev.set_texture_stage_state(1, d3d::MIPFILTER, 0);
            dev.set_texture_stage_state(
                1,
                d3d::COLOROP,
                if p.combine_mul {
                    d3d::MODULATE
                } else {
                    d3d::ADD
                },
            );
            dev.set_texture_stage_state(1, d3d::COLORARG1, d3d::TA_TEXTURE);
            dev.set_texture_stage_state(1, d3d::COLORARG2, d3d::TA_CURRENT);
            dev.set_texture_stage_state(1, d3d::ALPHAOP, d3d::SELECTARG2);
            dev.set_texture_stage_state(1, d3d::ALPHAARG2, d3d::TA_CURRENT);
            dev.set_texture_stage_state(1, d3d::TEXCOORDINDEX, 1);
        }
    }
    let (blend, src, dst) = match p.blend {
        Blend::None if p.vertex_alpha => (true, 5, 6),
        Blend::None => (false, 2, 1),
        Blend::Add => (true, 2, 2),
        Blend::Mul => (true, 1, 3),
        Blend::Alpha => (true, 5, 6),
    };
    dev.set_render_state(d3d::ALPHABLENDENABLE, blend as u32);
    dev.set_render_state(d3d::SRCBLEND, src);
    dev.set_render_state(d3d::DESTBLEND, dst);
    dev.set_render_state(d3d::ZWRITEENABLE, (!blend) as u32);
    dev.set_render_state(d3d::CULLMODE, if p.culling { 3 } else { 1 });
    dev.set_render_state(d3d::FOGENABLE, (p.fog() && f.chapter.fogging) as u32);
    let fc = f.chapter.fog_color;
    dev.set_render_state(d3d::FOGCOLOR, pack([fc[0], fc[1], fc[2], 1.0]));
    dev.set_render_state(d3d::FOGVERTEXMODE, 0);
    dev.set_render_state(d3d::FOGTABLEMODE, 0);
}
