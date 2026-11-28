//! The demo's binary formats: 3D Studio meshes (geometry), Reality_Database .rbs
//! (materials and mapping), and .vft, the compiled 3D Studio MAX VUE animations.
use crate::Error;

struct Rd<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn new(d: &'a [u8]) -> Self {
        Self { d, p: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let b = self.d.get(self.p..self.p + n).ok_or("file is cut short")?;
        self.p += n;
        Ok(b)
    }
    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn i32(&mut self) -> Result<i32, Error> {
        Ok(self.u32()? as i32)
    }
    fn f32(&mut self) -> Result<f32, Error> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn vec3(&mut self) -> Result<[f32; 3], Error> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    fn cstr(&mut self) -> Result<String, Error> {
        let n = self.d[self.p..]
            .iter()
            .position(|&c| c == 0)
            .ok_or("unterminated name")?;
        let s = self.d[self.p..self.p + n]
            .iter()
            .map(|&c| c as char)
            .collect();
        self.p += n + 1;
        Ok(s)
    }
}

// ---------------------------------------------------------------- 3DS (0x43a980)

#[derive(Debug, Default, Clone)]
pub struct Mesh3ds {
    pub name: String,
    pub verts: Vec<[f32; 3]>,
    /// Corners and the 3DS face flags.
    pub faces: Vec<[u16; 4]>,
    pub smoothing: Vec<u32>,
    pub uv: Vec<[f32; 2]>,
    /// Rows of the local axes, then the origin (0x4160).
    pub matrix: [[f32; 3]; 4],
}

fn chunks(d: &[u8], start: usize, end: usize) -> Vec<(u16, usize, usize)> {
    let mut out = Vec::new();
    let mut p = start;
    while p + 6 <= end {
        let id = u16::from_le_bytes([d[p], d[p + 1]]);
        let len = u32::from_le_bytes(d[p + 2..p + 6].try_into().unwrap()) as usize;
        if len < 6 || p + len > end {
            break;
        }
        out.push((id, p + 6, p + len));
        p += len;
    }
    out
}

pub fn read_3ds(d: &[u8]) -> Result<Vec<Mesh3ds>, Error> {
    let mut meshes = Vec::new();
    for (id, s, e) in chunks(d, 0, d.len()) {
        if id != 0x4d4d {
            continue;
        }
        for (id, s, e) in chunks(d, s, e) {
            if id != 0x3d3d {
                continue;
            }
            for (id, s, e) in chunks(d, s, e) {
                if id != 0x4000 {
                    continue;
                }
                let mut r = Rd::new(d);
                r.p = s;
                let name = r.cstr()?;
                for (id, s, e) in chunks(d, r.p, e) {
                    if id == 0x4100 {
                        meshes.push(mesh(d, name.clone(), s, e)?);
                    }
                }
            }
        }
    }
    Ok(meshes)
}

fn mesh(d: &[u8], name: String, s: usize, e: usize) -> Result<Mesh3ds, Error> {
    let mut m = Mesh3ds {
        name,
        ..Default::default()
    };
    m.matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]];
    for (id, s, e) in chunks(d, s, e) {
        let mut r = Rd::new(d);
        r.p = s;
        match id {
            0x4110 => {
                let n = r.u16()?;
                m.verts = (0..n).map(|_| r.vec3()).collect::<Result<_, _>>()?;
            }
            0x4140 => {
                let n = r.u16()?;
                m.uv = (0..n)
                    .map(|_| Ok([r.f32()?, r.f32()?]))
                    .collect::<Result<_, Error>>()?;
            }
            0x4160 => {
                for row in &mut m.matrix {
                    *row = r.vec3()?;
                }
            }
            0x4120 => {
                let n = r.u16()? as usize;
                m.faces = (0..n)
                    .map(|_| Ok([r.u16()?, r.u16()?, r.u16()?, r.u16()?]))
                    .collect::<Result<_, Error>>()?;
                for (id, s, _) in chunks(d, r.p, e) {
                    if id == 0x4150 {
                        let mut r = Rd::new(d);
                        r.p = s;
                        m.smoothing = (0..n).map(|_| r.u32()).collect::<Result<_, _>>()?;
                    }
                }
            }
            _ => {}
        }
    }
    if m.smoothing.len() != m.faces.len() {
        m.smoothing = vec![0; m.faces.len()];
    }
    Ok(m)
}

// ---------------------------------------------------------------- RBS (0x444520)

#[derive(Debug, Clone)]
pub struct RbsMaterial {
    pub name: String,
    pub values: [f32; 11],
    pub image: i32,
    pub image2: i32,
}

#[derive(Debug, Clone)]
pub struct RbsFace {
    pub material: i32,
    /// Vertex index, normal, u, v.
    pub corners: Vec<(u32, [f32; 3], [f32; 2])>,
}

#[derive(Debug, Clone, Default)]
pub struct RbsObject {
    pub name: String,
    pub verts: Vec<[f32; 3]>,
    pub faces: Vec<RbsFace>,
}

#[derive(Debug, Default)]
pub struct Rbs {
    pub images: Vec<(i32, String)>,
    pub materials: Vec<(i32, RbsMaterial)>,
    pub objects: Vec<RbsObject>,
}

impl Rbs {
    pub fn image(&self, id: i32) -> Option<&str> {
        self.images
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, n)| n.as_str())
    }
    pub fn material(&self, id: i32) -> Option<&RbsMaterial> {
        self.materials
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, m)| m)
    }
}

impl Rd<'_> {
    /// FUN_00444ed0: a "quoted" word.
    fn quoted(&mut self) -> Result<String, Error> {
        let n = self.d[self.p + 1..]
            .iter()
            .position(|&c| c == b'"')
            .ok_or("bad tag")?;
        let s = self.d[self.p + 1..self.p + 1 + n]
            .iter()
            .map(|&c| c as char)
            .collect();
        self.p += n + 2;
        Ok(s)
    }
    /// FUN_00444e50: a length, then the string quoted with backslash escapes.
    fn lstr(&mut self) -> Result<String, Error> {
        let n = self.i32()?;
        if n <= 0 {
            return Ok(String::new());
        }
        let mut out = String::new();
        let mut k = 1;
        while out.len() < n as usize - 1 {
            let mut c = *self.d.get(self.p + k).ok_or("cut short")?;
            if c == b'\\' {
                k += 1;
                c = self.d[self.p + k];
            }
            out.push(c as char);
            k += 1;
        }
        while *self.d.get(self.p + k).ok_or("cut short")? != b'"' {
            if self.d[self.p + k] == b'\\' {
                k += 1;
            }
            k += 1;
        }
        self.p += k + 1;
        Ok(out)
    }
}

pub fn read_rbs(d: &[u8]) -> Result<Rbs, Error> {
    let mut r = Rd::new(d);
    r.quoted()?;
    r.quoted()?;
    r.take(10)?;
    r.lstr()?;
    let mut out = Rbs::default();
    while r.p < d.len() {
        match r.quoted()?.as_str() {
            "IMAGE" => {
                let id = r.i32()?;
                let name = r.lstr()?;
                r.i32()?;
                r.lstr()?;
                r.take(16)?;
                out.images.push((id, name));
            }
            "MATERIAL" => {
                let id = r.i32()?;
                let mut values = [0.0; 11];
                for v in &mut values {
                    *v = r.f32()?;
                }
                let (image, image2) = (r.i32()?, r.i32()?);
                let name = r.lstr()?;
                out.materials.push((
                    id,
                    RbsMaterial {
                        name,
                        values,
                        image,
                        image2,
                    },
                ));
            }
            "OBJECT" => {
                r.i32()?;
                let name = r.lstr()?;
                r.i32()?;
                let mut o = RbsObject {
                    name,
                    ..Default::default()
                };
                for _ in 0..r.i32()? {
                    r.i32()?;
                    let base = o.verts.len() as u32;
                    for _ in 0..r.i32()? {
                        o.verts.push(r.vec3()?);
                    }
                    for _ in 0..r.i32()? {
                        let material = r.i32()?;
                        let mut corners = Vec::new();
                        for _ in 0..r.i32()? {
                            let i = r.u32()?;
                            let n = r.vec3()?;
                            corners.push((base + i, n, [r.f32()?, r.f32()?]));
                        }
                        r.i32()?;
                        o.faces.push(RbsFace { material, corners });
                    }
                    r.i32()?;
                }
                let n = r.i32()?;
                r.take(4 * n.max(0) as usize)?;
                out.objects.push(o);
            }
            "PATH" => {
                r.i32()?;
                r.lstr()?;
                r.take(8)?;
                let n = r.i32()?;
                r.take(4 + 64 * n.max(0) as usize)?;
            }
            "INSTANCE" => {
                r.take(8)?;
                r.lstr()?;
                r.take(0x54)?;
            }
            // Lights, cameras and views follow the objects; the demo takes none of them.
            _ => break,
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- VFT (0x43e3f0)

#[derive(Debug, Clone, Copy, Default)]
pub struct MorphKey {
    pub count: u8,
    /// Target mesh indices into the 3DS file and their weights.
    pub targets: [u32; 4],
    pub weights: [f32; 4],
    pub matrix: u32,
    pub position: u32,
}

#[derive(Debug, Default, Clone)]
pub struct Vft {
    pub frames: usize,
    pub nodes: Vec<String>,
    pub lights: Vec<String>,
    pub morphs: Vec<String>,
    /// Per node, per frame: (matrix, position) indices.
    pub node_keys: Vec<Vec<(u32, u32)>>,
    /// Per light, per frame: (position, color) indices.
    pub light_keys: Vec<Vec<(u32, u32)>>,
    pub morph_keys: Vec<Vec<MorphKey>>,
    pub matrices: Vec<[f32; 9]>,
    pub positions: Vec<[f32; 3]>,
    pub colors: Vec<[f32; 3]>,
    /// Per frame: (position, target) indices, roll and fov in degrees.
    pub camera: Vec<(u32, u32, f32, f32)>,
}

pub fn read_vft(d: &[u8]) -> Result<Vft, Error> {
    let mut r = Rd::new(d);
    let h: Vec<u32> = (0..12).map(|_| r.u32()).collect::<Result<_, _>>()?;
    if h[0] != 0x1000a {
        return Err("VFT version is too old".into());
    }
    let frames = h[4] as usize;
    let (nmat, npos, ncol) = (h[5] as usize, h[6] as usize, h[7] as usize);
    let (nnode, nlight, hascam, nmorph) = (h[8] as usize, h[9] as usize, h[10], h[11] as usize);
    let mut names = |n: usize| -> Result<Vec<String>, Error> {
        (0..n)
            .map(|_| {
                let b = r.take(24)?;
                let e = b.iter().position(|&c| c == 0).unwrap_or(24);
                Ok(b[..e].iter().map(|&c| c as char).collect())
            })
            .collect()
    };
    let nodes = names(nnode)?;
    let lights = names(nlight)?;
    let morphs = names(nmorph)?;
    let mut pairs = |n: usize| -> Result<Vec<Vec<(u32, u32)>>, Error> {
        (0..n)
            .map(|_| (0..frames).map(|_| Ok((r.u32()?, r.u32()?))).collect())
            .collect()
    };
    let node_keys = pairs(nnode)?;
    let light_keys = pairs(nlight)?;
    let mut morph_keys = Vec::new();
    for _ in 0..nmorph {
        let mut keys = Vec::new();
        for _ in 0..frames {
            let b = r.take(57)?;
            let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
            keys.push(MorphKey {
                count: b[0],
                // +1 holds the loader's pointers; the mesh indices follow at +0x11.
                targets: [u(0x11), u(0x15), u(0x19), u(0x1d)],
                weights: [0x21, 0x25, 0x29, 0x2d].map(|o| f32::from_bits(u(o))),
                matrix: u(0x31),
                position: u(0x35),
            });
        }
        morph_keys.push(keys);
    }
    let mut matrices = Vec::with_capacity(nmat);
    for _ in 0..nmat {
        let mut m = [0.0; 9];
        for v in &mut m {
            *v = r.f32()?;
        }
        matrices.push(m);
    }
    let positions = (0..npos).map(|_| r.vec3()).collect::<Result<_, _>>()?;
    let colors = (0..ncol).map(|_| r.vec3()).collect::<Result<_, _>>()?;
    let mut camera = Vec::new();
    if hascam != 0 {
        for _ in 0..frames {
            camera.push((r.u32()?, r.u32()?, r.f32()?, r.f32()?));
        }
    }
    Ok(Vft {
        frames,
        nodes,
        lights,
        morphs,
        node_keys,
        light_keys,
        morph_keys,
        matrices,
        positions,
        colors,
        camera,
    })
}

// ---------------------------------------------------------------- SKD (0x434a10)

/// guard.skd: which bones move each vertex of the skin, and how much.
#[derive(Debug, Default, Clone)]
pub struct Skd {
    pub skins: Vec<String>,
    pub bones: Vec<String>,
    /// Vertex, bone, weight: one-bone vertices, then first and further weights.
    pub records: Vec<(u16, u8, f32)>,
    /// Per vertex, added to its place before binding.
    pub offsets: Vec<[f32; 3]>,
}

pub fn read_skd(d: &[u8]) -> Result<Skd, Error> {
    if !d.starts_with(b"Vertex Animation Data\0") {
        return Err("not skin data".into());
    }
    let mut r = Rd::new(d);
    r.p = 0x1a;
    let (n1, ni, na, ns, nb) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?);
    let tag = |r: &mut Rd, t: &[u8]| -> Result<(), Error> {
        if r.take(t.len())? != t {
            return Err("skin data is damaged".into());
        }
        Ok(())
    };
    let name = |r: &mut Rd| -> Result<String, Error> {
        let b = r.take(24)?;
        Ok(b[..b.iter().position(|&c| c == 0).unwrap_or(24)]
            .iter()
            .map(|&c| c as char)
            .collect())
    };
    tag(&mut r, b"Skin Object Names:\0")?;
    let skins = (0..ns).map(|_| name(&mut r)).collect::<Result<_, _>>()?;
    tag(&mut r, b"Bone Object Names:\0")?;
    let bones = (0..nb).map(|_| name(&mut r)).collect::<Result<_, _>>()?;
    let mut records = Vec::new();
    for (t, n) in [
        (&b"Vertices with only one bone:\0"[..], n1),
        (b"Vertices with init weight:\0", ni),
        (b"Vertices with additional weight:\0", na),
    ] {
        if n == 0 {
            continue;
        }
        tag(&mut r, t)?;
        for _ in 0..n {
            let v = r.u16()?;
            let b = r.take(1)?[0];
            records.push((v, b, r.f32()?));
        }
    }
    let mut offsets = Vec::new();
    if r.p < d.len() {
        tag(&mut r, b"Vertex Offsets:\0")?;
        for _ in 0..n1 + ni {
            offsets.push(r.vec3()?);
        }
    }
    Ok(Skd {
        skins,
        bones,
        records,
        offsets,
    })
}
