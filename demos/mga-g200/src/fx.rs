//! Effects the seabed uses: the "Krakula" caustic texture (FUN_0040b400 /
//! FUN_0040b550), the light's spark flare (FUN_0040b8d0 / FUN_0040bbb0) and
//! the expanding light rings (FUN_0040c4c0, rings FUN_0040bff0).

use crate::image::Image;
use crate::math::V3;
use crate::rng::{Rand, Rnd2};
use crate::scene::{Id, Kind, Mtl, Sprite, SpriteCloud, World};

/// 128x128 caustics, a new picture per frame.
pub struct Krakula {
    table: Vec<u16>,
    sine: Vec<i32>,
    buf: Vec<u8>,
    pub t: i32,
}

impl Krakula {
    pub fn new() -> Self {
        let r = 16384f64.sqrt();
        let mut table = vec![0u16; 65536];
        for y in 0..256i32 {
            for x in 0..256i32 {
                let d = (((x + 7 - 128) * (x + 7 - 128) + (y + 4 - 128) * (y + 4 - 128)) as f64).sqrt();
                let v = ((1.0 - d / r).powf(28.0) * 255.0) as i64 as u32;
                let hi = (v & 0xffff) >> 4;
                table[(y * 256 + x) as usize] = ((((v & 0xfff8) | (hi << 9)) << 2) | hi) as u16;
            }
        }
        let sine = (0..4096)
            .map(|i| ((31.5 - (i as f64 * 6.28318 * 0.000_244_140_625).sin() * 31.0) * 65536.0) as i64 as i32)
            .collect();
        Krakula { table, sine, buf: vec![0; 0x6720], t: 0 }
    }

    /// FUN_0040b770: advance by 30 and draw into `img` (bits 0x10).
    pub fn step(&mut self, img: &mut Image) {
        self.t += 30;
        let t = self.t;
        let s = &self.sine;
        let mut a = (t as f64 * 1.2) as i32;
        let mut b = (t as f64 * 1.7) as i32;
        let mut c = (t as f64 * -0.8) as i32;
        let mut tt = t;
        let mut o = 0;
        for _ in 0..0xa3 {
            let ab = s[(b & 0xfff) as usize].wrapping_add(s[(a & 0xfff) as usize]);
            let (mut u7, mut u6) = (tt, c);
            for _ in 0..0xa0 {
                let v = s[(u7 & 0xfff) as usize].wrapping_add(s[(u6 & 0xfff) as usize]).wrapping_add(ab);
                self.buf[o] = (v >> 16) as u8;
                o += 1;
                u6 = u6.wrapping_add(0x58);
                u7 = u7.wrapping_sub(0x3c);
            }
            a = a.wrapping_add(0x87);
            b = b.wrapping_sub(0x5d);
            c = c.wrapping_add(0x2d);
            tt = tt.wrapping_sub(0xb4);
        }
        let blend = |a: u8, b: u8, j: i32| -> u8 {
            let d = a as i32 - b as i32;
            ((d * j) / 32 + b as i32) as u8
        };
        let buf = &mut self.buf;
        let mut i = 0usize;
        for _ in 0..0xa1 {
            for j in 0..32 {
                buf[i] = blend(buf[i], buf[i + 0x80], j);
                i += 1;
            }
            i += 0x80;
        }
        let mut i = 0usize;
        for j in 0..32 {
            for _ in 0..0x82 {
                buf[i] = blend(buf[i], buf[i + 0x5000], j);
                i += 1;
            }
            i += 0x1e;
        }
        let mut p = 0usize;
        for y in 0..128 {
            for x in 0..128 {
                let c0 = buf[p];
                let dy = c0.wrapping_sub(buf[p + 0xa0]);
                let dx = c0.wrapping_sub(buf[p + 1]);
                let idx = (((dy as u16) << 8) | dx as u16).wrapping_add(0x8080);
                let px = self.table[idx as usize];
                let r = ((px >> 11) & 0x1f) as u8;
                let g = ((px >> 5) & 0x3f) as u8;
                let bb = (px & 0x1f) as u8;
                img.px[y * 128 + x] = [r << 3, g << 2, bb << 3, 255];
                p += 1;
            }
            p += 0x20;
        }
    }
}

/// The spark flare that follows the seabed's light.
pub struct Flare {
    pub node: Id,
    pub cloud: usize,
    /// +0x50 particle ages, +0x54 velocities.
    life: Vec<f32>,
    vel: Vec<V3>,
    /// +0x30 phase, +0x34 step, +0x38 emitter, +0x58 stopped,
    /// +0x5c glow size, +0x60 its decay, +0x64 glow alpha, +0x68 its decay.
    phase: f32,
    step: f32,
    pub emitter: V3,
    stopped: bool,
    size: f32,
    size_k: f32,
    alpha: f32,
    alpha_k: f32,
    path: [V3; 4],
}

/// `pow(x, n)` where the exe passed an uninitialised stack word (a heap
/// pointer, millions) as `n`.
fn pow_huge(x: f32) -> f32 {
    if x == 1.0 {
        1.0
    } else if x.abs() < 1.0 {
        0.0
    } else {
        f32::INFINITY
    }
}

impl Flare {
    pub fn new(w: &mut World, rnd: &mut Rand, flare_tex: usize, glow_tex: usize, count: usize) -> Flare {
        let mut path = [V3::ZERO; 4];
        for p in path.iter_mut() {
            *p = rnd_point(rnd);
        }
        let mut m = Mtl { tex1: Some(flare_tex), ..Default::default() };
        m.set_mode(1);
        m.set_src(4);
        m.set_dst(1);
        let spark = w.mtl(m);
        let mut g = Mtl { tex1: Some(glow_tex), shading: 1, ..Default::default() };
        g.set_mode(1);
        g.set_src(4);
        g.set_dst(1);
        let glow = w.mtl(g);
        let mut cloud = SpriteCloud::default();
        for i in 0..count {
            cloud.sprites.push(Sprite { pos: V3(1e8, 0.0, 0.0), mtl: if i == 0 { glow } else { spark }, alpha: 0.0 });
            cloud.sizes.push(0.4);
        }
        w.clouds.push(cloud);
        let c = w.clouds.len() - 1;
        let node = w.add("", Kind::Sprites(c));
        let mut f = Flare {
            node,
            cloud: c,
            life: vec![0.0; count],
            vel: vec![V3::ZERO; count],
            phase: 0.0,
            step: 0.016,
            emitter: V3::ZERO,
            stopped: false,
            size: 0.0,
            size_k: 0.0,
            alpha: 1.0,
            alpha_k: 1.0,
            path,
        };
        for i in 0..count {
            f.life[i] = rnd.frand();
        }
        f
    }

    /// FUN_0040bef0.
    pub fn restore(&mut self, w: &mut World, rnd: &mut Rand) {
        self.stopped = false;
        self.size = 0.0;
        self.size_k = 0.0;
        self.alpha_k = 1.0;
        self.alpha = 1.0;
        let c = &mut w.clouds[self.cloud];
        for i in 0..c.sprites.len() {
            c.sprites[i].alpha = 0.0;
            c.sprites[i].pos = V3(1e8, 0.0, 0.0);
            c.sizes[i] = 0.4;
            self.life[i] = rnd.frand();
            self.vel[i] = V3::ZERO;
        }
    }

    /// FUN_0040bea0.
    pub fn stop(&mut self) {
        self.stopped = true;
    }
    /// FUN_0040bec0.
    pub fn flash(&mut self, size: f32, k: f32) {
        self.size = size;
        self.size_k = k;
    }
    /// FUN_0040bee0.
    pub fn fade(&mut self) {
        self.alpha_k = 0.96;
    }

    /// FUN_0040bbb0.
    pub fn update(&mut self, w: &mut World, rnd: &mut Rand) {
        let c = &mut w.clouds[self.cloud];
        for i in 0..c.sprites.len() {
            self.life[i] = (self.life[i] as f64 - self.step as f64 * -0.86) as f32;
            if 1.0 <= self.life[i] && !self.stopped {
                self.life[i] = 0.0;
                let a = rnd.frand() as f64 - 0.5;
                let b = rnd.frand() as f64 - 0.5;
                let cc = rnd.frand() as f64 - 0.5;
                let k = self.step * 12.3;
                self.vel[i] = V3((cc as f32) * k, (b as f32) * k, (a as f32) * k);
                c.sizes[i] = 2.4;
                c.sprites[i].pos = self.emitter;
                c.sprites[i].alpha = 0.0;
            }
            c.sizes[i] = (c.sizes[i] as f64 * 1.028) as f32;
            c.sprites[i].pos = c.sprites[i].pos + self.vel[i];
            c.sprites[i].alpha = (1.0 - self.life[i]).max(0.0);
        }
        c.sprites[0].alpha = self.alpha;
        c.sprites[0].pos = self.emitter;
        c.sizes[0] = self.size - -14.0;
        self.size *= pow_huge(self.size_k);
        self.alpha *= pow_huge(self.alpha_k);
        let p = self.step + self.phase;
        self.phase = p;
        if 1.0 <= p {
            self.phase = p - 1.0;
            self.path.rotate_left(1);
            self.path[3] = rnd_point(rnd);
        }
    }
}

/// FUN_0040bb20.
fn rnd_point(rnd: &mut Rand) -> V3 {
    let a = rnd.frand() as f64 - 0.5;
    let b = rnd.frand() as f64 - 0.5;
    let c = rnd.frand() as f64 - 0.5;
    V3(c as f32 * 100.0, b as f32 * 100.0, a as f32 * 100.0)
}

/// One expanding ring (0x70 bytes).
struct Ring {
    mesh: Id,
    n: usize,
    center: V3,
    width: f32,
    speed: f32,
    phase: f32,
}

/// A set of rings with its own scene and camera.
pub struct Rings {
    pub scene: Id,
    pub cam: Id,
    rings: Vec<Ring>,
    pub active: bool,
    pub time: f32,
}

impl Rings {
    /// FUN_0040c4c0; `tex` is the ring texture (grad1/grad2, 0x10, 1).
    pub fn new(w: &mut World, rnd: &mut Rand, rnd2: &mut Rnd2, tex: usize, count: usize, extra: f32, base_addr: usize) -> Rings {
        rnd.srand(0x5b);
        let scene = w.scene();
        let cam = w.camera();
        w.attach(cam, scene);
        {
            let c = w.cam(cam);
            c.near = 0.0;
            c.far = 1000.0;
            c.viewport(0.0, 0.0, 1.0, 1.0);
        }
        w.nodes[cam].local = crate::math::M34::IDENTITY;
        w.nodes[cam].local.t = V3(0.0, 3.0, -10.0);
        {
            let s = w.scene_p(scene);
            s.fog_mode = 0;
            s.ambient = [0.1, 0.15, 0.25];
        }
        let mut rings = vec![];
        for i in 0..count {
            let a = rnd2.fold(1.0);
            let b = rnd2.fold(0.050_000_000_745_058_06) - -0.02;
            let width = (9.0 - a * -8.2) as f32;
            let speed = (b as f32) + extra;
            rings.push(Ring::new(w, rnd2, tex, 15, width, speed, base_addr + i * 0x78));
            let m = rings.last().expect("ring").mesh;
            w.attach(m, scene);
        }
        Rings { scene, cam, rings, active: false, time: 0.0 }
    }

    /// FUN_0040c840.
    pub fn reset(&mut self, w: &mut World) {
        for r in &self.rings {
            r.reset(w);
        }
        self.time = 0.0;
        self.active = false;
    }

    /// FUN_0040c8b0 without its draw (rings attached elsewhere draw with that
    /// scene); returns whether the exe would render its own scene.
    pub fn update(&mut self, w: &mut World, step: f32) {
        if !self.active {
            return;
        }
        self.time += step;
        for r in &self.rings {
            r.update(w, self.time as i32);
        }
    }
}

impl Ring {
    fn new(w: &mut World, rnd2: &mut Rnd2, tex: usize, n: usize, p3: f32, p4: f32, addr: usize) -> Ring {
        let mut m = Mtl { tex1: Some(tex), ..Default::default() };
        m.set_src(4);
        m.set_dst(1);
        m.set_mode(1);
        let mtl = w.mtl(m);
        let speed = p4 * 3.0;
        let width = p3 * 3.0;
        let x = (rnd2.fold(48.0) - 24.0) as f32;
        let z = (rnd2.fold(48.0) - 24.0) as f32;
        let y = (rnd2.fold(1.200_000_017_881_393_4) - -1.0) as f32;
        let mut md = crate::scene::MeshData::default();
        md.verts = vec![Default::default(); n * 2];
        for i in 0..n {
            md.faces.push(crate::scene::Face {
                v: vec![i, i + n, (i + 1) % n + n, (i + 1) % n],
                mtl: Some(mtl),
                uv: vec![[0.0, 1.0], [0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
                uv2: vec![[0.0; 2]; 4],
                alpha: 1.0,
                emis: [0.0; 3],
            });
        }
        w.meshes.push(md);
        let mi = w.meshes.len() - 1;
        let mesh = w.add("", Kind::Mesh(mi));
        let r = Ring { mesh, n, center: V3(x, y, z), width, speed, phase: addr as f32 * 0.0002 };
        r.shape(w, 0.0);
        r
    }

    /// FUN_0040c1a0: inner and outer circles; y is the centre's twice over.
    fn shape(&self, w: &mut World, radius: f32) {
        let mi = w.mesh_of(self.mesh);
        let md = &mut w.meshes[mi];
        let step = 6.283_185_482_025_146_5f32 / self.n as f32;
        let mut a = self.phase as f64;
        for i in 0..self.n {
            let (s, c) = a.sin_cos();
            let y = self.center.1 + self.center.1;
            md.verts[i].p = V3((s * radius as f64 + self.center.0 as f64) as f32, y, (c * radius as f64 + self.center.2 as f64) as f32);
            let r2 = radius + self.width;
            md.verts[i + self.n].p = V3(self.center.0 + s as f32 * r2, y, c as f32 * r2 + self.center.2);
            a += step as f64;
        }
        md.normals();
        md.bounds();
    }

    fn reset(&self, w: &mut World) {
        self.shape(w, 0.0);
        let mi = w.mesh_of(self.mesh);
        for f in &mut w.meshes[mi].faces {
            f.alpha = 1.0;
        }
    }

    /// FUN_0040c3c0.
    fn update(&self, w: &mut World, t: i32) {
        let tf = t as f32;
        let r = tf * 0.03f32 - (1.0 - 1.0 / (tf * 0.0012f32 - -1.0)) * self.speed * -424.0;
        self.shape(w, r);
        if 2000 < t {
            let a = (1.0 - (t - 2000) as f32 * 0.0005f32).max(0.0);
            let mi = w.mesh_of(self.mesh);
            for f in &mut w.meshes[mi].faces {
                f.alpha = a * a;
            }
        }
    }
}
