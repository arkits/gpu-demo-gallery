//! Binary scenes (`.nmb`, usually gzipped): geometry (`geo_*.nmb`) and animation files.
//!
//! A node is `u32 type`, then fields until `-4`: `-3 name` or `field id` + value.
//! Field ids are the per-type registration order of the reflected fields (`0x568010`);
//! value encodings were taken from the readers of each field type and checked by
//! parsing every shipped file to its last byte.

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug)]
pub enum ArrayData {
    F32(Vec<f32>),
    U32(Vec<u32>),
    I32(Vec<i32>),
    U8(Vec<u8>),
}

#[derive(Clone, Debug)]
pub struct Array {
    pub kind: u32,
    pub channel: String,
    pub comps: u32,
    pub data: ArrayData,
}

impl Array {
    pub fn count(&self) -> usize {
        let n = match &self.data {
            ArrayData::F32(v) => v.len(),
            ArrayData::U32(v) => v.len(),
            ArrayData::I32(v) => v.len(),
            ArrayData::U8(v) => v.len(),
        };
        n / self.comps.max(1) as usize
    }
}

#[derive(Clone, Debug)]
pub struct IndexNode {
    /// 3 triangle list, 5 strip (NRPrimitiveType).
    pub prim: i32,
    pub indices: Vec<u32>,
    /// Non-indexed draws: vertex count.
    pub count: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub name: String,
    pub arrays: Vec<Array>,
    pub groups: Vec<IndexGroup>,
}

#[derive(Clone, Debug, Default)]
pub struct IndexGroup {
    pub name: String,
    pub nodes: Vec<IndexNode>,
}

impl Mesh {
    pub fn array(&self, channel: &str) -> Option<&Array> {
        self.arrays.iter().find(|a| a.channel == channel)
    }
}

#[derive(Clone, Debug)]
pub struct Curve {
    pub start: f64,
    pub stop: f64,
    pub pre: i32,
    pub post: i32,
    pub interp: i32,
    /// time, value, then four tangent words (in x/y, out x/y in file order).
    pub keys: Vec<[f32; 6]>,
}

#[derive(Clone, Debug)]
pub enum Channel {
    /// One curve driving `fields[i][indices[i]]` of every node.
    Float {
        nodes: Vec<String>,
        fields: Vec<String>,
        indices: Vec<i32>,
        curve: Curve,
    },
    /// Per-axis curves; an axis without a curve is not animated.
    Vec3 {
        node: String,
        field: String,
        index: i32,
        curves: [Option<Curve>; 3],
    },
}

#[derive(Clone, Debug)]
pub struct Animation {
    pub name: String,
    pub start: f32,
    pub stop: f32,
    pub channels: Vec<Channel>,
}

#[derive(Default, Debug)]
pub struct File {
    pub meshes: Vec<Mesh>,
    pub animations: Vec<Animation>,
}

struct R<'a> {
    b: &'a [u8],
    p: usize,
}

impl R<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8], Error> {
        let s = self
            .b
            .get(self.p..self.p + n)
            .ok_or_else(|| Error(format!("short read at {:#x}", self.p)))?;
        self.p += n;
        Ok(s)
    }
    fn i(&mut self) -> Result<i32, Error> {
        Ok(i32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn u(&mut self) -> Result<u32, Error> {
        Ok(self.i()? as u32)
    }
    fn f(&mut self) -> Result<f32, Error> {
        Ok(f32::from_bits(self.u()?))
    }
    fn d(&mut self) -> Result<f64, Error> {
        Ok(f64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    fn count(&mut self) -> Result<usize, Error> {
        let n = self.i()?;
        if n < 0 || n as usize > self.b.len() {
            return Err(Error(format!("bad count {n} at {:#x}", self.p)));
        }
        Ok(n as usize)
    }
    fn s(&mut self) -> Result<String, Error> {
        let n = self.count()?;
        Ok(String::from_utf8_lossy(self.bytes(n)?).into_owned())
    }
    fn f32s(&mut self, n: usize) -> Result<Vec<f32>, Error> {
        let b = self.bytes(n * 4)?;
        Ok(b.chunks_exact(4)
            .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
            .collect())
    }
    fn u32s(&mut self, n: usize) -> Result<Vec<u32>, Error> {
        let b = self.bytes(n * 4)?;
        Ok(b.chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect())
    }

    /// Reads a node header; returns its type. Fields follow.
    fn fields(
        &mut self,
        mut f: impl FnMut(&mut Self, i32) -> Result<(), Error>,
    ) -> Result<String, Error> {
        let mut name = String::new();
        loop {
            let id = self.i()?;
            match id {
                -4 => return Ok(name),
                -3 => name = self.s()?,
                _ => f(self, id)?,
            }
        }
    }

    fn array(&mut self, t: u32) -> Result<Array, Error> {
        let (comps, kind) = match t & 0xff {
            0x20 => (1, 'f'),
            0x21 | 0x24 => (2, 'f'),
            0x22 | 0x25 | 0x26 => (3, 'f'),
            0x23 | 0x27 => (4, 'f'),
            0x28 => (4, 'b'),
            0x2a => (1, 'u'),
            0x2b => (2, 'u'),
            0x2c => (3, 'u'),
            0x2d => (4, 'u'),
            0x2e => (1, 'i'),
            x => return Err(Error(format!("array kind {x:#x}"))),
        };
        let mut a = Array {
            kind: t,
            channel: String::new(),
            comps,
            data: ArrayData::F32(Vec::new()),
        };
        self.fields(|r, id| {
            match id {
                0 => a.channel = r.s()?,
                1 | 3 => {
                    r.i()?;
                }
                2 => {
                    let n = r.count()? * comps as usize;
                    a.data = match kind {
                        'f' => ArrayData::F32(r.f32s(n)?),
                        'u' => ArrayData::U32(r.u32s(n)?),
                        'i' => ArrayData::I32(r.u32s(n)?.into_iter().map(|x| x as i32).collect()),
                        _ => ArrayData::U8(r.bytes(n)?.to_vec()),
                    }
                }
                _ => return Err(Error(format!("array field {id}"))),
            }
            Ok(())
        })?;
        Ok(a)
    }

    fn mesh(&mut self) -> Result<Mesh, Error> {
        let mut m = Mesh::default();
        let name = self.fields(|r, id| {
            match id {
                0 => {
                    for _ in 0..r.count()? {
                        let t = r.u()?;
                        m.arrays.push(r.array(t)?);
                    }
                }
                1 => {
                    for _ in 0..r.count()? {
                        let t = r.u()?;
                        if t != 0x7005_0002 {
                            return Err(Error(format!("index group type {t:#x}")));
                        }
                        let mut g = Vec::new();
                        let gname = r.fields(|r, id| {
                            if id != 0 {
                                return Err(Error("index group field".into()));
                            }
                            for _ in 0..r.count()? {
                                let t = r.u()?;
                                let mut n = IndexNode {
                                    prim: 3,
                                    indices: Vec::new(),
                                    count: None,
                                };
                                r.fields(|r, id| {
                                    match (t, id) {
                                        (_, 0) => n.prim = r.i()?,
                                        (0x7005_0000, 1) => {
                                            let c = r.count()?;
                                            n.indices = r.u32s(c)?;
                                        }
                                        (0x7005_0001, 1) => n.count = Some(r.u()?),
                                        _ => {
                                            return Err(Error(format!(
                                                "index node {t:#x} field {id}"
                                            )));
                                        }
                                    }
                                    Ok(())
                                })?;
                                g.push(n);
                            }
                            Ok(())
                        })?;
                        m.groups.push(IndexGroup {
                            name: gname,
                            nodes: g,
                        });
                    }
                }
                2 | 3 => {
                    r.bytes(1)?;
                }
                _ => return Err(Error(format!("mesh field {id}"))),
            }
            Ok(())
        })?;
        m.name = name;
        Ok(m)
    }

    fn curve(&mut self) -> Result<Curve, Error> {
        let t = self.u()?;
        if t != 0xa000_0111 {
            return Err(Error(format!("curve type {t:#x}")));
        }
        let mut c = Curve {
            start: 0.0,
            stop: 0.0,
            pre: 0,
            post: 0,
            interp: 0,
            keys: Vec::new(),
        };
        self.fields(|r, id| {
            match id {
                0 => c.start = r.d()?,
                1 => c.stop = r.d()?,
                2 => c.pre = r.i()?,
                3 => c.post = r.i()?,
                4 => c.interp = r.i()?,
                5 => {
                    let n = r.count()?;
                    let v = r.f32s(n * 6)?;
                    c.keys = v.chunks_exact(6).map(|k| k.try_into().unwrap()).collect();
                }
                _ => return Err(Error(format!("curve field {id}"))),
            }
            Ok(())
        })?;
        Ok(c)
    }

    fn channel(&mut self, t: u32) -> Result<Channel, Error> {
        match t {
            0xa000_0311 => {
                let (mut nodes, mut fields, mut indices, mut curve) =
                    (Vec::new(), Vec::new(), Vec::new(), None);
                self.fields(|r, id| {
                    match id {
                        0 => nodes = (0..r.count()?).map(|_| r.s()).collect::<Result<_, _>>()?,
                        1 => fields = (0..r.count()?).map(|_| r.s()).collect::<Result<_, _>>()?,
                        2 => {
                            let n = r.count()?;
                            indices = r.u32s(n)?.into_iter().map(|x| x as i32).collect();
                        }
                        3 => curve = Some(r.curve()?),
                        _ => return Err(Error(format!("float channel field {id}"))),
                    }
                    Ok(())
                })?;
                Ok(Channel::Float {
                    nodes,
                    fields,
                    indices,
                    curve: curve.ok_or_else(|| Error("no curve".into()))?,
                })
            }
            0xa000_0312 => {
                let (mut node, mut field, mut index) = (String::new(), String::new(), 0);
                let mut curves: [Option<Curve>; 3] = [None, None, None];
                self.fields(|r, id| {
                    match id {
                        0 => node = r.s()?,
                        1 => field = r.s()?,
                        2 => index = r.i()?,
                        3..=5 => curves[(id - 3) as usize] = Some(r.curve()?),
                        _ => return Err(Error(format!("vec3 channel field {id}"))),
                    }
                    Ok(())
                })?;
                Ok(Channel::Vec3 {
                    node,
                    field,
                    index,
                    curves,
                })
            }
            _ => Err(Error(format!("channel type {t:#x}"))),
        }
    }

    fn skip_node(&mut self, t: u32) -> Result<(), Error> {
        // Only empty SimScenes appear beside animations.
        if t != 0xf000_0030 {
            return Err(Error(format!("unexpected node {t:#x}")));
        }
        self.fields(|r, _| {
            for _ in 0..r.count()? {
                let t = r.u()?;
                r.skip_node(t)?;
            }
            Ok(())
        })?;
        Ok(())
    }
}

/// Inflate gzip if needed (some `.gz` files are stored raw).
pub fn ungzip(b: &[u8]) -> Result<Vec<u8>, Error> {
    if b.len() > 2 && b[0] == 0x1f && b[1] == 0x8b {
        let mut out = Vec::new();
        let mut d = flate2::read::GzDecoder::new(b);
        std::io::Read::read_to_end(&mut d, &mut out).map_err(|e| Error(e.to_string()))?;
        Ok(out)
    } else {
        Ok(b.to_vec())
    }
}

pub fn parse(bytes: &[u8]) -> Result<File, Error> {
    let b = ungzip(bytes)?;
    let mut r = R { b: &b, p: 0 };
    let mut out = File::default();
    if r.u()? != 1 {
        return Err(Error("not a scene".into()));
    }
    r.fields(|r, _id| {
        for _ in 0..r.count()? {
            let t = r.u()?;
            match t {
                0x7000_0031 => out.meshes.push(r.mesh()?),
                0xa000_0000 => {
                    let mut a = Animation {
                        name: String::new(),
                        start: 0.0,
                        stop: 0.0,
                        channels: Vec::new(),
                    };
                    a.name = r.fields(|r, id| {
                        match id {
                            0 => a.start = r.f()?,
                            1 => a.stop = r.f()?,
                            2 | 3 => {
                                for _ in 0..r.count()? {
                                    let t = r.u()?;
                                    a.channels.push(r.channel(t)?);
                                }
                            }
                            _ => return Err(Error(format!("animation field {id}"))),
                        }
                        Ok(())
                    })?;
                    out.animations.push(a);
                }
                _ => r.skip_node(t)?,
            }
        }
        Ok(())
    })?;
    if r.p != b.len() {
        return Err(Error(format!("{} bytes left", b.len() - r.p)));
    }
    Ok(out)
}
