//! The merged scene: every file named by `bin/args.txt`, combined as the viewer does.
//!
//! Loading (`0x425990`): each file's top-level lists are appended to the main scene's
//! (`0x420bf0`); a node identical to one already present is dropped (`0x590530`
//! compares type and every field), and a render pass whose name exists already adds its
//! shape list to that pass (`0x420740`). The supersample file is injected after the
//! primary pass is renamed `scenePass`; see `inject_supersample`.

use crate::nma::{self, Item, Node};
use crate::nmb;
use std::collections::HashMap;

/// Read-only access to the installed files by their path below the install root.
pub trait Fs {
    fn read(&self, path: &str) -> Option<Vec<u8>>;
}

/// `..\models\x.nma` (relative to `bin/`) as a lower-case path below the install root.
pub fn norm(path: &str) -> String {
    let p = path.replace('\\', "/");
    let mut parts: Vec<&str> = vec!["bin"];
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    parts.join("/").to_ascii_lowercase()
}

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// The lines of `args.txt` (each value before its `//` comment).
#[derive(Clone, Debug, Default)]
pub struct Args {
    pub values: Vec<String>,
}

impl Args {
    pub fn parse(text: &str) -> Args {
        let values = text
            .lines()
            .map(|l| l.split("//").next().unwrap_or("").trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        Args { values }
    }
    pub fn get(&self, i: usize) -> &str {
        self.values.get(i).map(String::as_str).unwrap_or("")
    }
    pub fn nums(&self, i: usize) -> Vec<f64> {
        self.get(i)
            .split_whitespace()
            .filter_map(|w| w.parse().ok())
            .collect()
    }
    pub fn flag(&self, i: usize) -> bool {
        self.get(i) == "true"
    }
    /// The model/geometry pairs, the jet flame geometry and the animation files.
    pub fn files(&self) -> Vec<String> {
        self.values
            .iter()
            .filter(|v| v.ends_with(".gz") || v.ends_with(".nma"))
            .cloned()
            .collect()
    }
}

/// Indices of args.txt lines (`0x41cb20` reads them in this order).
pub mod arg {
    pub const BACKGROUND: usize = 1;
    pub const UI: usize = 2;
    pub const PARTICLES: usize = 3;
    pub const SUPERSAMPLE: usize = 4;
    pub const TESSELLATION: usize = 5;
    pub const SLIDERS: usize = 6;
    pub const AUDIO: usize = 7;
    pub const MAX_DRAWN_PARTICLES: usize = 8;
    pub const THRUST_SMOKE_PARTICLES: usize = 9;
    pub const SLED_DUST_PARTICLES: usize = 11;
    /// `# emitters, # particles per emitter` of the explosion and triggered dust styles.
    pub const EXPLOSION_PARTICLES: usize = 15;
    pub const SHACK_PARTICLES: usize = 16;
    pub const ARCH_PARTICLES: usize = 17;
    pub const BRIDGE_PARTICLES: usize = 18;
    pub const HEIGHTFIELDS_X: usize = 33;
    pub const HEIGHTFIELD_RES: usize = 34;
    pub const SLED_MODEL: usize = 35;
}

/// Top-level list fields of a scene file.
pub const LISTS: &[&str] = &[
    "lights",
    "cameras",
    "shaders",
    "textures",
    "renderParams",
    "renderSettings",
    "renderPasses",
    "transforms",
    "shapes",
    "constantBuffers",
    "geometries",
    "animations",
    "backgrounds",
    "simScenes",
    "simConvexMeshes",
];

#[derive(Default)]
pub struct Scene {
    /// Merged top-level lists, in load order.
    pub lists: HashMap<String, Vec<Node>>,
    /// Geometry from binary geometry files, by name.
    pub meshes: HashMap<String, nmb::Mesh>,
    pub animations: Vec<nmb::Animation>,
    pub args: Args,
    /// Shape names defined by each text scene file.
    pub file_shapes: HashMap<String, std::collections::HashSet<String>>,
}

fn node_items(items: &[Item]) -> Vec<Node> {
    let mut v = Vec::new();
    for it in items {
        match it {
            Item::Node(n) => v.push((**n).clone()),
            Item::List(l) => {
                for t in l {
                    v.extend(node_items(t));
                }
            }
            _ => {}
        }
    }
    v
}

impl Scene {
    pub fn list(&self, name: &str) -> &[Node] {
        self.lists.get(name).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn find(&self, list: &str, name: &str) -> Option<&Node> {
        self.list(list).iter().find(|n| n.name == name)
    }

    pub fn find_mut(&mut self, list: &str, name: &str) -> Option<&mut Node> {
        self.lists
            .get_mut(list)?
            .iter_mut()
            .find(|n| n.name == name)
    }

    /// Merge one parsed text scene (`0x420bf0` + `0x420740`).
    /// The file a top-level node came from (`__file`, added by `merge`).
    pub fn file_of(n: &Node) -> &str {
        n.str("__file").unwrap_or("")
    }

    /// A node of `list` by name, preferring one defined in `file` (each file's
    /// references resolve within it before the merge; same-named nodes can differ).
    pub fn find_in(&self, list: &str, name: &str, file: &str) -> Option<&Node> {
        let l = self.list(list);
        l.iter()
            .find(|n| n.name == name && Self::file_of(n) == file)
            .or_else(|| l.iter().find(|n| n.name == name))
    }

    pub fn merge(&mut self, root: &Node) {
        self.merge_from(root, "");
    }

    pub fn merge_from(&mut self, root: &Node, file: &str) {
        for (field, items) in &root.fields {
            let mut incoming = node_items(items);
            for n in &mut incoming {
                n.fields
                    .push(("__file".into(), vec![Item::Str(file.to_string())]));
            }
            let list = self.lists.entry(field.clone()).or_default();
            for n in incoming {
                if field == "renderPasses" {
                    if let Some(p) = list.iter_mut().find(|p| p.name == n.name) {
                        if !same(p, &n) {
                            let mut names: Vec<String> =
                                p.strs("shapes").iter().map(|s| s.to_string()).collect();
                            names.extend(n.strs("shapes").iter().map(|s| s.to_string()));
                            set_strs(p, "shapes", &names);
                        }
                        continue;
                    }
                } else if list.iter().any(|o| o.name == n.name && same(o, &n)) {
                    continue;
                }
                list.push(n);
            }
        }
    }

    /// Load the text twin of a `.nmb.gz` scene if it exists, else the binary file.
    pub fn load_file(&mut self, fs: &dyn Fs, path: &str) -> Result<(), Error> {
        let p = norm(path);
        let text_twin = p.strip_suffix(".nmb.gz").map(|s| format!("{s}.nma"));
        if let Some(t) = text_twin.as_ref().and_then(|t| fs.read(t)) {
            let root = nma::parse(&String::from_utf8_lossy(&t))
                .map_err(|e| Error(format!("{t:?}: {e}", t = p)))?;
            let mut names = std::collections::HashSet::new();
            for (f, items) in &root.fields {
                if f == "shapes" {
                    for n in node_items(items) {
                        n.walk(&mut |x| {
                            if x.kind == "Shape" {
                                names.insert(x.name.clone());
                            }
                        });
                    }
                }
            }
            let fname = p.rsplit('/').next().unwrap_or(&p).to_string();
            self.file_shapes.insert(fname.clone(), names);
            self.merge_from(&root, &fname);
            return Ok(());
        }
        let b = fs.read(&p).ok_or_else(|| Error(format!("missing {p}")))?;
        let b = nmb::ungzip(&b).map_err(|e| Error(format!("{p}: {e}")))?;
        if b.starts_with(b"Scene") {
            let root =
                nma::parse(&String::from_utf8_lossy(&b)).map_err(|e| Error(format!("{p}: {e}")))?;
            let fname = p.rsplit('/').next().unwrap_or(&p).to_string();
            self.merge_from(&root, &fname);
        } else {
            let f = nmb::parse(&b).map_err(|e| Error(format!("{p}: {e}")))?;
            for m in f.meshes {
                self.meshes.entry(m.name.clone()).or_insert(m);
            }
            self.animations.extend(f.animations);
        }
        Ok(())
    }

    /// The whole demo scene as `0x425990` assembles it.
    pub fn load(fs: &dyn Fs) -> Result<Scene, Error> {
        let args = Args::parse(&String::from_utf8_lossy(
            &fs.read("bin/args.txt")
                .ok_or_else(|| Error("missing bin/args.txt".into()))?,
        ));
        let mut s = Scene {
            args: args.clone(),
            ..Default::default()
        };
        // Model and geometry files, then the jet flame geometry and the animations.
        let files = args
            .values
            .get(arg::SLED_MODEL..)
            .ok_or_else(|| Error("bin/args.txt ends before the sled model list".into()))?;
        for f in files.iter().filter(|v| v.contains('.')) {
            s.load_file(fs, f)?;
        }
        // Background (absent in this install), user interface, particles.
        for i in [arg::BACKGROUND, arg::UI, arg::PARTICLES] {
            let p = args.get(i).to_string();
            if fs.read(&norm(&p)).is_some() {
                s.load_file(fs, &p)?;
            }
        }
        s.inject_supersample(fs, args.get(arg::SUPERSAMPLE))?;
        s.load_file(fs, args.get(arg::TESSELLATION))?;
        Ok(s)
    }

    /// Supersampling and post-processing (`0x425990` after the particle file): the primary
    /// pass becomes `scenePass` rendering into the big targets, the supersample file's own
    /// primary pass composites into `finalCompTarget`, a new primary pass blits that to the
    /// screen, and `depthResolvePass` moves in front of the particle passes.
    pub fn inject_supersample(&mut self, fs: &dyn Fs, path: &str) -> Result<(), Error> {
        if let Some(p) = self.find_mut("renderPasses", "nvPrimaryRenderPass") {
            p.name = "scenePass".into();
            set_strs(
                p,
                "colorTargets",
                &["bigRenderColorTarget".into(), "bigRenderVelTarget".into()],
            );
            set_strs(p, "depthTarget", &["bigRenderDepthTarget".into()]);
            set_num(p, "present", 0.0);
        }
        self.load_file(fs, path)?;
        // The composite pass renders off screen.
        let comp = Node {
            kind: "Proc2DTexture".into(),
            name: "finalCompTarget".into(),
            fields: vec![
                (
                    "dimensions".into(),
                    vec![Item::Num(2048.0), Item::Num(2048.0)],
                ),
                ("format".into(), vec![Item::Ident("rgba".into())]),
                (
                    "access".into(),
                    vec![Item::Ident("render_and_fetch".into())],
                ),
                ("numMipmaps".into(), vec![Item::Num(1.0)]),
            ],
        };
        self.lists.entry("textures".into()).or_default().push(comp);
        let passes = self.lists.entry("renderPasses".into()).or_default();
        if let Some(p) = passes.iter_mut().find(|p| p.name == "nvPrimaryRenderPass") {
            p.name = "finalCompPass".into();
            set_strs(p, "colorTargets", &["finalCompTarget".into()]);
            set_num(p, "present", 0.0);
        }
        passes.retain(|p| p.name != "crossfadeRenderPass");
        let blit = Node {
            kind: "RenderPass".into(),
            name: "nvPrimaryRenderPass".into(),
            fields: vec![
                ("clearsColor".into(), vec![Item::Num(0.0)]),
                ("clearColor".into(), vec![Item::Num(0.0); 4]),
                ("clearsDepth".into(), vec![Item::Num(1.0)]),
                ("clearDepth".into(), vec![Item::Num(1.0)]),
                ("camera".into(), vec![Item::Str("supersampleCam".into())]),
                (
                    "shapes".into(),
                    vec![Item::List(vec![vec![Item::Str("finalBlit_group".into())]])],
                ),
                (
                    "viewport".into(),
                    vec![
                        Item::Num(0.0),
                        Item::Num(0.0),
                        Item::Num(-1.0),
                        Item::Num(-1.0),
                    ],
                ),
                ("active".into(), vec![Item::Num(1.0)]),
                ("present".into(), vec![Item::Num(1.0)]),
            ],
        };
        passes.push(blit);
        if let Some(i) = passes.iter().position(|p| p.name == "depthResolvePass") {
            let mut dr = passes.remove(i);
            // Its `proj_inv` must invert the projection that drew `bigRenderDepthTarget`:
            // the main camera's. With the file's `supersampleCam` (near 0.1) view depths
            // come out a tenth of the real ones and the soft-particle test drops every
            // particle in front of anything farther than a few metres [I].
            if let Some(f) = dr.fields.iter_mut().find(|f| f.0 == "camera") {
                f.1 = vec![Item::Str("MainCamShapeShape".into())];
            }
            let at = passes
                .iter()
                .position(|p| p.name == "ParticlesRenderPassDownsampleDepth")
                .unwrap_or(passes.len());
            passes.insert(at, dr);
        }
        Ok(())
    }
}

/// Equal apart from the `__file` annotation (`0x590530` compares type and fields).
fn same(a: &Node, b: &Node) -> bool {
    let f = |n: &Node| {
        n.fields
            .iter()
            .filter(|f| f.0 != "__file")
            .cloned()
            .collect::<Vec<_>>()
    };
    a.kind == b.kind && a.name == b.name && f(a) == f(b)
}

pub fn set_strs(n: &mut Node, field: &str, v: &[String]) {
    let items = vec![Item::List(
        v.iter().map(|s| vec![Item::Str(s.clone())]).collect(),
    )];
    match n.fields.iter_mut().find(|f| f.0 == field) {
        Some(f) => f.1 = items,
        None => n.fields.push((field.into(), items)),
    }
}

pub fn set_num(n: &mut Node, field: &str, v: f64) {
    match n.fields.iter_mut().find(|f| f.0 == field) {
        Some(f) => f.1 = vec![Item::Num(v)],
        None => n.fields.push((field.into(), vec![Item::Num(v)])),
    }
}

/// A directory on disk, matched case-insensitively (the demo was written for Windows).
pub struct DirFs {
    pub files: HashMap<String, std::path::PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
pub fn installed_data_path() -> std::path::PathBuf {
    std::env::var_os("SLED_DATA")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data"))
}

impl DirFs {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(root: &std::path::Path) -> DirFs {
        fn walk(
            root: &std::path::Path,
            dir: &std::path::Path,
            out: &mut HashMap<String, std::path::PathBuf>,
        ) {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        walk(root, &p, out);
                    } else if let Ok(rel) = p.strip_prefix(root) {
                        out.insert(
                            rel.to_string_lossy()
                                .replace('\\', "/")
                                .to_ascii_lowercase(),
                            p.clone(),
                        );
                    }
                }
            }
        }
        let mut files = HashMap::new();
        walk(root, root, &mut files);
        DirFs { files }
    }
}

impl Fs for DirFs {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let p = self.files.get(&path.to_ascii_lowercase())?;
        std::fs::read(p).ok()
    }
}

/// Files held in memory (the browser build), keyed by lower-case path.
#[derive(Default)]
pub struct MemFs {
    pub files: HashMap<String, Vec<u8>>,
}

impl Fs for MemFs {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.files.get(&path.to_ascii_lowercase()).cloned()
    }
}

/// Text geometries (`Mesh` nodes in `.nma` files) in the binary reader's form.
pub fn text_mesh(n: &Node) -> nmb::Mesh {
    let mut m = nmb::Mesh {
        name: n.name.clone(),
        ..Default::default()
    };
    for a in n.nodes("data") {
        let (comps, kind) = match a.kind.as_str() {
            "FloatArray" => (1, 'f'),
            "Pnt2fArray" | "Vec2fArray" => (2, 'f'),
            "Pnt3fArray" | "Vec3fArray" | "Color3fArray" => (3, 'f'),
            "Pnt4fArray" | "Color4fArray" => (4, 'f'),
            "IntArray" => (1, 'i'),
            "UintArray" => (1, 'u'),
            _ => continue,
        };
        let mut vals = a.nums("value");
        if vals.is_empty() {
            // Filled at run time (`initialMinSize ... // set in code`).
            let n = a.num("initialMinSize").unwrap_or(0.0) as usize;
            vals = vec![0.0; n * comps as usize];
        }
        let data = match kind {
            'f' => nmb::ArrayData::F32(vals.iter().map(|&v| v as f32).collect()),
            'i' => nmb::ArrayData::I32(vals.iter().map(|&v| v as i32).collect()),
            _ => nmb::ArrayData::U32(vals.iter().map(|&v| v as u32).collect()),
        };
        m.arrays.push(nmb::Array {
            kind: 0,
            channel: a.str("channelName").unwrap_or("").into(),
            comps,
            data,
        });
    }
    for g in n.nodes("indexGroups") {
        let mut group = Vec::new();
        let gname = g.name.clone();
        for ix in g.nodes("indexNodes") {
            let prim = match ix.str("primType").unwrap_or("tri_list") {
                "tri_strip" => 5,
                "point_list" => 0,
                "line_list" => 1,
                "line_strip" => 2,
                _ => 3,
            };
            if ix.kind == "VertexIndexNonIndexed" {
                group.push(nmb::IndexNode {
                    prim,
                    indices: Vec::new(),
                    count: ix.num("numVertices").map(|v| v as u32),
                });
            } else {
                group.push(nmb::IndexNode {
                    prim,
                    indices: ix.nums("indices").iter().map(|&v| v as u32).collect(),
                    count: None,
                });
            }
        }
        m.groups.push(nmb::IndexGroup {
            name: gname,
            nodes: group,
        });
    }
    m
}

/// Records every path read through it (to build the web content pack).
pub struct RecordFs<'a> {
    pub inner: &'a dyn Fs,
    pub seen: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

impl Fs for RecordFs<'_> {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let r = self.inner.read(path);
        if r.is_some() {
            self.seen.lock().unwrap().insert(path.to_ascii_lowercase());
        }
        r
    }
}
