//! Unit resources, version 60 (read order of 0x483da0).

use glam::Mat4;

use super::reader::Rd;

#[derive(Clone, Copy, Debug)]
pub struct VertexElement {
    /// 0 position, 1 normal, 2 tangent, 3 binormal, 4 texcoord, 5 color,
    /// 6 blend indices, 7 blend weights ([I] from the channel order of the units).
    pub semantic: u32,
    /// 0 float1, 1 float2, 2 float3, 3 float4, 4 ubyte4 ([I]).
    pub format: u32,
    pub set: u32,
    pub stream: u32,
    pub flag: u8,
}

#[derive(Clone, Debug)]
pub struct Batch {
    pub material: String,
    pub first_tri: u32,
    pub tris: u32,
}

#[derive(Clone, Debug)]
pub struct Mesh {
    pub vertices: Vec<u8>,
    pub vfmt: [u32; 4],
    pub elements: Vec<VertexElement>,
    /// [index size kind, ?, ?, index count]
    pub ifmt: [u32; 4],
    pub indices: Vec<u8>,
    pub batches: Vec<Batch>,
    pub bounds: [f32; 7],
}

impl Mesh {
    pub fn vertex_count(&self) -> u32 {
        self.vfmt[2]
    }
    pub fn stride(&self) -> u32 {
        self.vfmt[3]
    }
    pub fn index_count(&self) -> u32 {
        self.ifmt[3]
    }
    pub fn index32(&self) -> bool {
        self.indices.len() as u32 >= self.index_count() * 4
    }
}

#[derive(Clone, Debug)]
pub struct Skin {
    pub inv_bind: Vec<Mat4>,
    pub nodes: Vec<u32>,
}

/// A drawn mesh. `mesh_ref` and `skin_ref` index the resource list the reader
/// builds (0x480040): 0 is null, then the meshes, then the skins.
#[derive(Clone, Debug)]
pub struct MeshInstance {
    pub name: u32,
    pub node: u32,
    pub mesh_ref: u32,
    pub skin_ref: u32,
    pub flags: u32,
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub kind: u32,
    pub a: u32,
    pub b: u32,
    pub pose: Mat4,
    pub cooked: Vec<u8>,
    pub params: Vec<f32>,
}

#[derive(Clone, Debug)]
pub struct Actor {
    pub name: u32,
    pub node: u32,
    pub c: u32,
    pub pose: Mat4,
    pub shapes: Vec<Shape>,
    pub tail: [u32; 5],
    pub flag: u8,
}

#[derive(Clone, Debug)]
pub struct Camera {
    pub name: u32,
    pub node: u32,
    pub near: f32,
    pub far: f32,
    pub fov: f32,
    pub kind: u32,
}

#[derive(Clone, Debug)]
pub struct Light {
    pub name: u32,
    pub node: u32,
    pub v: [f32; 8],
    pub kind: u32,
    pub w: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Unit {
    pub meshes: Vec<Mesh>,
    pub skins: Vec<Skin>,
    pub local: Vec<Mat4>,
    pub world: Vec<Mat4>,
    pub parents: Vec<i32>,
    pub node_names: Vec<u32>,
    pub objects: Vec<(u32, u32)>,
    pub instances: Vec<MeshInstance>,
    pub actors: Vec<Actor>,
    pub cameras: Vec<Camera>,
    pub lights: Vec<Light>,
    pub joints: usize,
    pub movers: Vec<[u32; 7]>,
    pub pairs: Vec<(u32, u32)>,
    /// Named data blobs: animation events and script data.
    pub data: Vec<(u32, Vec<u8>, Vec<u8>)>,
    pub state_machine: String,
    pub bones: String,
    pub extra: Vec<u8>,
    pub groups: Vec<(u32, Vec<u32>)>,
}

fn mesh(r: &mut Rd) -> Mesh {
    let vertices = r.blob().to_vec();
    let vfmt = [r.u32(), r.u32(), r.u32(), r.u32()];
    let elements = r.list(|r| VertexElement {
        semantic: r.u32(),
        format: r.u32(),
        set: r.u32(),
        stream: r.u32(),
        flag: r.u8(),
    });
    let ifmt = [r.u32(), r.u32(), r.u32(), r.u32()];
    let indices = r.blob().to_vec();
    let batches = r.list(|r| Batch {
        material: r.string(),
        first_tri: r.u32(),
        tris: r.u32(),
    });
    let bounds = r.fs::<7>();
    Mesh {
        vertices,
        vfmt,
        elements,
        ifmt,
        indices,
        batches,
        bounds,
    }
}

fn shape(r: &mut Rd) -> Shape {
    let kind = r.u32();
    let a = r.u32();
    let b = r.u32();
    let pose = r.mat4();
    let cooked = r.blob().to_vec();
    let n = match kind {
        0 => 1,
        1 => 3,
        2 => 2,
        _ => 0,
    };
    let params = (0..n).map(|_| r.f32()).collect();
    Shape {
        kind,
        a,
        b,
        pose,
        cooked,
        params,
    }
}

fn joint(r: &mut Rd) {
    r.u32();
    r.u8();
    for _ in 0..29 {
        r.u32();
    }
    let kind = r.u32();
    let n = match kind {
        0 => 15,
        1 => 7,
        5 => 5,
        _ => 0,
    };
    for _ in 0..n {
        r.u32();
    }
}

pub fn parse(d: &[u8]) -> Result<Unit, String> {
    let mut r = Rd::new(d);
    let v = r.u32();
    if v != 60 {
        return Err(format!("unit version {v}"));
    }
    let mut u = Unit {
        meshes: r.list(mesh),
        skins: r.list(|r| Skin {
            inv_bind: r.list(|r| r.mat4()),
            nodes: r.list(|r| r.u32()),
        }),
        local: r.list(|r| r.mat4()),
        world: r.list(|r| r.mat4()),
        parents: r.list(|r| r.i32()),
        node_names: r.list(|r| r.u32()),
        objects: r.list(|r| (r.u32(), r.u32())),
        ..Default::default()
    };
    u.instances = r.list(|r| MeshInstance {
        name: r.u32(),
        node: r.u32(),
        mesh_ref: r.u32(),
        skin_ref: r.u32(),
        flags: r.u32(),
    });
    u.actors = r.list(|r| Actor {
        name: r.u32(),
        node: r.u32(),
        c: r.u32(),
        pose: r.mat4(),
        shapes: r.list(shape),
        tail: [r.u32(), r.u32(), r.u32(), r.u32(), r.u32()],
        flag: r.u8(),
    });
    u.cameras = r.list(|r| {
        let name = r.u32();
        let node = r.u32();
        let [near, far, fov] = r.fs::<3>();
        Camera {
            name,
            node,
            near,
            far,
            fov,
            kind: r.u32(),
        }
    });
    u.lights = r.list(|r| Light {
        name: r.u32(),
        node: r.u32(),
        v: r.fs::<8>(),
        kind: r.u32(),
        w: r.f32(),
    });
    u.joints = r.count();
    for _ in 0..u.joints {
        joint(&mut r);
    }
    u.movers = r.list(|r| std::array::from_fn(|_| r.u32()));
    u.pairs = r.list(|r| (r.u32(), r.u32()));
    u.data = r.list(|r| (r.u32(), r.blob().to_vec(), r.blob().to_vec()));
    u.state_machine = r.string();
    u.bones = r.string();
    u.extra = r.blob().to_vec();
    u.groups = r.list(|r| (r.u32(), r.list(|r| r.u32())));
    if !r.done() {
        return Err(format!("unit parse ended at {} of {}", r.p, d.len()));
    }
    Ok(u)
}

impl Unit {
    pub fn instance_mesh(&self, i: &MeshInstance) -> Option<usize> {
        (i.mesh_ref as usize)
            .checked_sub(1)
            .filter(|&m| m < self.meshes.len())
    }
    pub fn instance_skin(&self, i: &MeshInstance) -> Option<usize> {
        (i.skin_ref as usize)
            .checked_sub(1 + self.meshes.len())
            .filter(|&s| s < self.skins.len())
    }
    pub fn node(&self, name: u32) -> Option<usize> {
        self.node_names.iter().position(|&n| n == name)
    }
}
