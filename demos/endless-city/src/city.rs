//! Expansion of the shipped L-system and the part attachment hierarchy.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::{EulerRot, IVec2, Mat4, Quat, Vec3};

use crate::{
    Error,
    assets::Assets,
    geometry::{self, Mesh},
    nma::{self, Node},
};

pub const BLOCK_SIZE: f32 = 358.0;
const INSTANCE_LIMIT: usize = 180_000;

pub struct Part {
    pub mesh: Mesh,
    pub map: Option<usize>,
    pub color: Vec3,
    pub smoke: bool,
    pub center: Vec3,
    pub radius: f32,
    pub tess_factor: f32,
    /// Object-space bounds, used for the traffic collision boxes.
    pub bounds: (Vec3, Vec3),
}

pub struct City {
    pub parts: Vec<Part>,
    pub map_names: Vec<String>,
    pub car: usize,
    rules: HashMap<String, Rule>,
    root: String,
    levels: u32,
}

#[derive(Clone)]
struct Attachment {
    name: String,
    transform: Mat4,
}

enum Operation {
    Sequence,
    Pick,
    Seed(u32, bool),
    Transform(Mat4),
    Reset(String),
    Material(i32, String),
    Limit(u32, u32),
    Level {
        threshold: u32,
        reverse: bool,
        less: Vec<String>,
        greater: Vec<String>,
    },
    Rotate {
        axis: Vec3,
        start: f32,
        stop: f32,
        min: u32,
        max: u32,
        same_seed: bool,
    },
    Box {
        min: Vec3,
        max: Vec3,
        rot_min: Vec3,
        rot_max: Vec3,
        scale_min: Vec3,
        scale_max: Vec3,
        uniform_scale: bool,
        count: [u32; 3],
        max_count: Option<[u32; 3]>,
        random: u32,
        max_random: u32,
        edge: Option<[u32; 3]>,
        brick_x: bool,
        brick_z: bool,
        same_seed: bool,
    },
    AttachTransform(String),
    AttachPlace(String, bool),
    Shape {
        meshes: Vec<(usize, Mat4)>,
        points: Vec<Attachment>,
    },
    Light(bool),
    Spot,
    Sound(usize),
    Skip,
}

struct Rule {
    operation: Operation,
    words: Vec<String>,
    count_as_level: bool,
}

#[derive(Clone, Copy)]
struct State<'a> {
    /// The product of the enclosing frames' transform records.
    base: Mat4,
    /// `base` with this frame's one pending record applied. A transform,
    /// inverse, attachment transform or reset op replaces that record
    /// (0x6dec60, 0x6deb00, 0x6df720, 0x6e0130); it does not compose with it.
    transform: Mat4,
    attachment: Option<&'a [Attachment]>,
    material: i32,
    depth: u32,
    limit: u32,
    limit_start: u32,
    parent_seed: Option<u32>,
}

#[derive(Clone, Copy)]
pub struct Placed {
    pub part: usize,
    pub transform: Mat4,
    pub material: i32,
}

#[derive(Default)]
pub struct District {
    pub parts: Vec<Placed>,
    pub lights: Vec<(Vec3, i32, bool)>,
    pub spots: Vec<(Mat4, i32)>,
    pub sounds: Vec<(Vec3, usize)>,
    pub unresolved: BTreeSet<String>,
}

// GenerateBlockTask (0x6fd640) folds signed X into the low halfword and
// multiplies signed Z by the original tile stride before offsetting every seed.
fn block_seed(coord: IVec2) -> u32 {
    (coord.x as u32 & 0xffff) | (coord.y as u32).wrapping_mul(0x0123_0000)
}

struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(0x41c64e6d).wrapping_add(0x3039);
        self.0
    }

    /// `min` plus an inclusive draw over `max - min` (0x6397f0). An unset
    /// maximum reads as 0 and draws nothing. The original subtracts without
    /// checking, so a maximum below the minimum still draws over the wrapped
    /// range: RotationPlacer `count 6 maxCount 4` yields 6 or 7.
    fn between(&mut self, min: u32, max: u32) -> u32 {
        if max == 0 || max == min {
            return min;
        }
        min.wrapping_add(self.index(max.wrapping_sub(min).wrapping_add(1)))
    }

    fn index(&mut self, count: u32) -> u32 {
        // The shift wraps like the original's `(0x1e - bits) & 0x1f`.
        let shift = 30u32.wrapping_sub(count.ilog2()) & 31;
        (self.next() >> shift) % count
    }

    fn nested_seed(seed: u32, index: u32) -> u32 {
        let mut rng = Self(seed);
        let first = rng.next();
        rng = Self(index);
        first ^ rng.next()
    }

    fn unit(&mut self) -> f32 {
        (self.next().wrapping_shl(2) as f64 / 4294967296.0) as f32
    }

    fn vec_zyx(&mut self, min: Vec3, max: Vec3) -> Vec3 {
        let z = self.unit();
        let y = self.unit();
        let x = self.unit();
        min + (max - min) * Vec3::new(x, y, z)
    }
}

fn vector(node: &Node, field: &str) -> Vec3 {
    Vec3::from_array(std::array::from_fn(|i| node.num(field, i) as f32))
}

fn scale(node: &Node) -> Vec3 {
    if node.get("scale").is_some() {
        vector(node, "scale")
    } else {
        Vec3::ONE
    }
}

fn angles(a: Vec3) -> Quat {
    Quat::from_euler(EulerRot::XYZEx, a.x, a.y, a.z)
}

fn transform(node: &Node) -> Mat4 {
    let t = Mat4::from_translation;
    let sp = vector(node, "scalePivot");
    let rp = vector(node, "rotationPivot");
    t(vector(node, "translation"))
        * t(rp + vector(node, "rotationPivotTranslate"))
        * Mat4::from_quat(angles(vector(node, "rotation")))
        * Mat4::from_quat(angles(vector(node, "rotationOrientation")))
        * t(-rp)
        * t(sp + vector(node, "scalePivotTranslate"))
        * Mat4::from_scale(scale(node))
        * t(-sp)
}

fn words(definition: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut start = 0;
    for (i, c) in definition.char_indices() {
        if c.is_whitespace() || c == '[' || c == ']' {
            if i > start {
                terms.push(definition[start..i].to_owned());
            }
            if c == '[' || c == ']' {
                terms.push(c.to_string());
            }
            start = i + c.len_utf8();
        }
    }
    if start < definition.len() {
        terms.push(definition[start..].to_owned());
    }
    terms
}

fn gather<'a>(nodes: &'a [Node], kind: &str, out: &mut BTreeMap<&'a str, &'a Node>) {
    for node in nodes {
        if node.kind == kind {
            out.insert(&node.name, node);
        }
        gather(node.nodes("children"), kind, out);
    }
}

fn part_map(shape: &Node) -> Option<usize> {
    shape
        .nodes("vShaderParams")
        .iter()
        .flat_map(|buffer| buffer.nodes("constants"))
        .find(|node| node.text("paramName") == "_partTypeID")
        .map(|node| node.num("value", 0) as usize)
}

impl City {
    pub fn read(assets: &Assets) -> Result<Self, Error> {
        let scene = |name| {
            nma::read_text(assets.get(name)?)
                .map_err(|e| -> Error { format!("{name}: {e}").into() })
        };
        let parts: Node = scene("models/parts.nma")?;
        let background: Node = scene("models/background.nma")?;
        let shape_params = std::str::from_utf8(assets.get("models/basesliders_shape_params.txt")?)?;
        let tess_factors: HashMap<_, f32> = shape_params
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let shape = words.next()?.strip_suffix("/shapeTessFactor")?;
                Some((shape, words.next()?.parse().ok()?))
            })
            .collect();
        let lsystem: Node = scene("models/lsystem.nma")?;
        let lists: [Node; 2] = [
            scene("models/partslist.nma")?,
            scene("models/partslist_lights.nma")?,
        ];
        let mut meshes = geometry::read(assets.get("models/geo_parts.nmb.gz")?)?;
        meshes.extend(geometry::read(assets.get("models/geo_background.nmb.gz")?)?);

        let mut transforms = BTreeMap::new();
        gather(parts.nodes("transforms"), "MayaTransform", &mut transforms);
        gather(lsystem.nodes("miscNodes"), "MayaTransform", &mut transforms);

        let mut shapes = BTreeMap::new();
        gather(parts.nodes("shapes"), "Shape", &mut shapes);
        gather(background.nodes("shapes"), "Shape", &mut shapes);
        let map_names: Vec<_> = parts
            .nodes("textures")
            .iter()
            .find(|n| n.name == "prim_dispTexArray")
            .ok_or("Missing displacement textures")?
            .strs("filenames")
            .iter()
            .map(|name| {
                name.rsplit('\\')
                    .next()
                    .unwrap()
                    .trim_end_matches("_disp.dds")
                    .to_ascii_lowercase()
            })
            .collect();

        let mut geometry_parts = Vec::new();
        let mut part_ids = HashMap::new();
        let mut add_part = |shape_name: &str| -> Result<usize, Error> {
            if let Some(id) = part_ids.get(shape_name) {
                return Ok(*id);
            }
            let shape = shapes
                .get(shape_name)
                .ok_or_else(|| format!("Missing shape {shape_name}"))?;
            let geometry = shape.text("geometry");
            let mesh = meshes
                .remove(geometry)
                .ok_or_else(|| format!("Missing geometry {geometry}"))?;
            let map = part_map(shape).filter(|i| *i < map_names.len());
            let color = shape
                .nodes("fShaderParams")
                .iter()
                .flat_map(|node| node.nodes("constants"))
                .find(|node| node.text("paramName") == "diffuseColor")
                .map_or(Vec3::splat(0.217637), |node| vector(node, "value"));
            let id = geometry_parts.len();
            let bounds = mesh.vertices.iter().fold(
                (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
                |(lo, hi), v| {
                    let p = Vec3::from(v.position);
                    (lo.min(p), hi.max(p))
                },
            );
            geometry_parts.push(Part {
                mesh,
                map,
                color,
                smoke: shape.text("renderSettings") == "rs_smoke",
                center: vector(shape, "sphereCenter"),
                radius: (shape.num("sphereRadius", 0) as f32).max(0.5),
                tess_factor: tess_factors.get(shape_name).copied().unwrap_or(1.0),
                bounds,
            });
            part_ids.insert(shape_name.to_owned(), id);
            Ok(id)
        };

        let mut rules = HashMap::new();
        for node in lists
            .iter()
            .chain([&lsystem])
            .flat_map(|doc| doc.nodes("tokens"))
        {
            let name = node.text("token");
            let number = |field| node.num(field, 0) as u32;
            let boolean = |field, default| node.get(field).map_or(default, |_| number(field) != 0);
            let n3 = |field| vector(node, field).to_array().map(|v| v.max(0.0) as u32);
            let operation = match node.kind.as_str() {
                "Production" => Operation::Sequence,
                "RandomPicker" => Operation::Pick,
                "RandomSeed" => Operation::Seed(number("seed"), boolean("relative", false)),
                "TransformConstant" => Operation::Transform(transform(
                    transforms
                        .get(node.text("transform"))
                        .ok_or_else(|| format!("Missing transform for rule {name}"))?,
                )),
                "SpecialConstant" => Operation::Reset(node.ident("type").to_owned()),
                "MaterialIDConstant" => Operation::Material(
                    node.num("materialID", 0) as i32,
                    node.ident("operation").to_owned(),
                ),
                "LocalEvalLimit" => Operation::Limit(number("evalLevels"), number("maxEvalLevels")),
                "LevelAwareProduction" => Operation::Level {
                    threshold: number("evalLevel"),
                    reverse: boolean("reverseEvalLevelCount", false),
                    less: words(node.text("definitionLess")),
                    greater: words(node.text("definitionGreater")),
                },
                "RotationPlacer" => Operation::Rotate {
                    axis: vector(node, "axis").normalize_or_zero(),
                    start: (node.num("startAngle", 0) as f32).to_radians(),
                    stop: (node.num("stopAngle", 0) as f32).to_radians(),
                    min: number("count"),
                    max: number("maxCount"),
                    same_seed: boolean("sameRandomSeed", false),
                },
                "BoxPlacer" => Operation::Box {
                    min: vector(node, "min"),
                    max: vector(node, "max"),
                    rot_min: vector(node, "minRotation") * std::f32::consts::PI / 180.0,
                    rot_max: vector(node, "maxRotation") * std::f32::consts::PI / 180.0,
                    scale_min: node
                        .get("minScale")
                        .map_or(Vec3::ONE, |_| vector(node, "minScale")),
                    scale_max: node
                        .get("maxScale")
                        .map_or(Vec3::ONE, |_| vector(node, "maxScale")),
                    uniform_scale: boolean("uniformScale", false),
                    count: n3("regularCount"),
                    max_count: node.get("maxRegularCount").map(|_| n3("maxRegularCount")),
                    random: number("randomCount"),
                    max_random: number("maxRandomCount"),
                    edge: node.get("edgeWidth").map(|_| n3("edgeWidth")),
                    brick_x: boolean("brickX", false),
                    brick_z: boolean("brickZ", false),
                    same_seed: boolean("sameRandomSeed", false),
                },
                "AttachmentTransformConstant" => {
                    Operation::AttachTransform(node.text("attachmentPoint").to_owned())
                }
                "AttachmentPlacer" => Operation::AttachPlace(
                    node.text("attachmentPointName").to_owned(),
                    boolean("sameRandomSeed", false),
                ),
                "ShapeConstant" if name == "pointLightLight" => Operation::Light(false),
                "ShapeConstant" if name == "pointLightSprite" => Operation::Light(true),
                "ShapeConstant" if name == "spotLightLight" => Operation::Spot,
                "ShapeConstant" => {
                    let mesh_names = node.strs("shapes");
                    let selected = mesh_names.iter().filter(|name| {
                        shapes.get(**name).is_some_and(|shape| {
                            let settings = shape.text("renderSettings");
                            !settings.is_empty() && settings != "rs__white"
                        })
                    });
                    let meshes = selected
                        .map(|name| {
                            let local = transforms
                                .get(shapes[*name].text("transform"))
                                .map_or(Mat4::IDENTITY, |node| transform(node));
                            Ok((add_part(name)?, local))
                        })
                        .collect::<Result<Vec<_>, Error>>()?;
                    let mut points = Vec::new();
                    if let Some(root) = transforms.get(node.text("attachmentRootTransform")) {
                        gather_points(root.nodes("children"), Mat4::IDENTITY, &mut points);
                    }
                    Operation::Shape { meshes, points }
                }
                "SoundConstant" => match name {
                    "sound0" => Operation::Sound(0),
                    "sound1" => Operation::Sound(1),
                    "sound2" => Operation::Sound(2),
                    _ => Operation::Skip,
                },
                other => return Err(format!("Unknown L-system operation {other}").into()),
            };
            rules.entry(name.to_owned()).or_insert(Rule {
                operation,
                words: words(node.text("definition")),
                count_as_level: boolean("countAsLevel", false),
            });
        }
        // The original compiles its token lists before selecting a random
        // alternative. Unknown names never consume slots in a random picker.
        let known: BTreeSet<_> = rules.keys().cloned().collect();
        for rule in rules.values_mut() {
            if matches!(rule.operation, Operation::Pick) {
                rule.words
                    .retain(|word| known.contains(word.trim_start_matches('!')));
            }
        }
        let car_name = shapes.iter().find(|(name, shape)| {
            name.starts_with("CarBaked:")
                && shape.text("renderSettings") == "rs_writeGbufferTexNormalTan"
        });
        let car = car_name
            .map(|(name, _)| add_part(name))
            .transpose()?
            .unwrap_or(usize::MAX);
        Ok(Self {
            parts: geometry_parts,
            map_names,
            car,
            rules,
            root: lsystem.text("startToken").to_owned(),
            levels: lsystem.num("evalLevels", 0) as u32,
        })
    }

    pub fn expand(&self, coord: IVec2) -> District {
        let mut district = District::default();
        let mut evaluator = Evaluator {
            city: self,
            out: &mut district,
            calls: 0,
            rng: Random(0),
            block_seed: block_seed(coord),
        };
        let mut state = State {
            base: Mat4::IDENTITY,
            transform: Mat4::IDENTITY,
            attachment: None,
            material: 1,
            depth: 0,
            limit: self.levels,
            limit_start: 0,
            parent_seed: None,
        };
        evaluator.apply(&self.root, &mut state, 0);
        district
    }
}

fn gather_points(nodes: &[Node], parent: Mat4, out: &mut Vec<Attachment>) {
    for node in nodes {
        let current = parent * transform(node);
        for tag in node.strs("tags") {
            if let Some(name) = tag.strip_prefix("attach:") {
                out.push(Attachment {
                    name: name.to_owned(),
                    transform: current,
                });
            }
        }
        gather_points(node.nodes("children"), current, out);
    }
}

struct Evaluator<'a, 'b> {
    city: &'a City,
    out: &'b mut District,
    calls: usize,
    rng: Random,
    block_seed: u32,
}

impl<'a> Evaluator<'a, '_> {
    fn sequence(&mut self, words: &[String], state: &mut State<'a>, nesting: u32) {
        let mut stack = Vec::new();
        for word in words {
            match word.as_str() {
                "[" => {
                    stack.push((*state, self.rng.0));
                    state.parent_seed = Some(self.rng.0);
                    // `[` copies the frame with an empty pending record.
                    state.base = state.transform;
                }
                "]" => {
                    if let Some((prior, seed)) = stack.pop() {
                        *state = prior;
                        self.rng.0 = seed;
                    }
                }
                token => self.apply(token, state, nesting),
            }
        }
        if let Some(&(prior, seed)) = stack.first() {
            *state = prior;
            self.rng.0 = seed;
        }
    }

    fn apply(&mut self, word: &str, state: &mut State<'a>, nesting: u32) {
        self.calls += 1;
        if nesting > 112 || self.calls > 1_500_000 || self.out.parts.len() >= INSTANCE_LIMIT {
            return;
        }
        let (token, inverse) = word.strip_prefix('!').map_or((word, false), |w| (w, true));
        let Some(rule) = self.city.rules.get(token) else {
            if !token.is_empty() {
                self.out.unresolved.insert(token.to_owned());
            }
            return;
        };
        let nesting = nesting + 1;
        let sequence = |this: &mut Self, state: &mut State<'a>| {
            this.sequence(&rule.words, state, nesting);
        };
        if rule.count_as_level && state.depth >= state.limit {
            return;
        }
        state.depth += u32::from(rule.count_as_level);
        match &rule.operation {
            Operation::Sequence => sequence(self, state),
            Operation::Pick => {
                if !rule.words.is_empty() {
                    let i = self.rng.index(rule.words.len() as u32) as usize;
                    self.apply(&rule.words[i], state, nesting);
                }
            }
            Operation::Seed(seed, relative) => {
                let seed = seed.wrapping_add(self.block_seed);
                self.rng.0 = if *relative {
                    state
                        .parent_seed
                        .map_or(seed, |parent| Random::nested_seed(parent, seed))
                } else {
                    seed
                };
            }
            Operation::Transform(t) => {
                state.transform = state.base * if inverse { t.inverse() } else { *t };
            }
            Operation::Reset(operation) => {
                if operation.starts_with("reset_") {
                    state.transform = state.base;
                }
                let m = &mut state.transform;
                match operation.as_str() {
                    "reset_translation" => m.w_axis = Vec3::ZERO.extend(1.0),
                    "reset_scale" => {
                        m.x_axis = m.x_axis.truncate().normalize_or_zero().extend(0.0);
                        m.y_axis = m.y_axis.truncate().normalize_or_zero().extend(0.0);
                        m.z_axis = m.z_axis.truncate().normalize_or_zero().extend(0.0);
                    }
                    "reset_rotation" => {
                        m.x_axis = glam::Vec4::X * m.x_axis.length();
                        m.y_axis = glam::Vec4::Y * m.y_axis.length();
                        m.z_axis = glam::Vec4::Z * m.z_axis.length();
                    }
                    "incr_mat_id" => state.material += 1,
                    "decr_mat_id" => state.material = (state.material - 1).max(0),
                    _ => {}
                }
            }
            Operation::Material(id, operation) => match operation.as_str() {
                "add" => state.material = (state.material + id).max(0),
                "nand" => state.material &= !id,
                _ => state.material = *id,
            },
            Operation::Limit(min, max) => {
                state.limit_start = state.depth;
                state.limit = state.depth + self.rng.between(*min, *max);
            }
            Operation::Level {
                threshold,
                reverse,
                less,
                greater,
            } => {
                let threshold = if *reverse {
                    i64::from(state.limit) - i64::from(*threshold)
                } else {
                    i64::from(state.limit_start) + i64::from(*threshold)
                };
                match i64::from(state.depth).cmp(&threshold) {
                    std::cmp::Ordering::Less => self.sequence(less, state, nesting),
                    std::cmp::Ordering::Equal => sequence(self, state),
                    std::cmp::Ordering::Greater => self.sequence(greater, state, nesting),
                }
            }
            Operation::Rotate {
                axis,
                start,
                stop,
                min,
                max,
                same_seed,
            } => {
                let count = self.rng.between(*min, *max);
                let seed = self.rng.0;
                for i in (0..count).rev() {
                    self.rng.0 = if *same_seed {
                        seed
                    } else {
                        Random::nested_seed(seed, i)
                    };
                    let mut nested = State {
                        parent_seed: Some(seed),
                        base: state.transform,
                        ..*state
                    };
                    let angle = start + (stop - start) * i as f32 / count as f32;
                    if *axis != Vec3::ZERO {
                        nested.transform *= Mat4::from_axis_angle(*axis, angle);
                    }
                    sequence(self, &mut nested);
                }
                self.rng.0 = seed;
            }
            Operation::Box {
                min,
                max,
                rot_min,
                rot_max,
                scale_min,
                scale_max,
                uniform_scale,
                count,
                max_count,
                random,
                max_random,
                edge,
                brick_x,
                brick_z,
                same_seed,
            } => {
                let dims = max_count.map_or(*count, |max_count| {
                    std::array::from_fn(|i| self.rng.between(count[i], max_count[i]))
                });
                let sample_scale = |rng: &mut Random| {
                    if *uniform_scale {
                        Vec3::splat(scale_min.x + (scale_max.x - scale_min.x) * rng.unit())
                    } else {
                        rng.vec_zyx(*scale_min, *scale_max)
                    }
                };
                let mut placements = Vec::new();
                let fraction = |coord: u32, count: u32, offset: f32| {
                    if count < 2 {
                        0.0
                    } else {
                        (coord as f32 + offset) / (count - 1) as f32
                    }
                };
                for z in 0..dims[2] {
                    for y in 0..dims[1] {
                        for x in 0..dims[0] {
                            if let Some(edge) = edge
                                && ![x, y, z]
                                    .into_iter()
                                    .enumerate()
                                    .any(|(i, p)| p < edge[i] || p + edge[i] >= dims[i])
                            {
                                continue;
                            }
                            let rotation = angles(self.rng.vec_zyx(*rot_min, *rot_max));
                            let scale = sample_scale(&mut self.rng);
                            let bx = if *brick_x && z % 2 == 1 { 0.5 } else { 0.0 };
                            let bz = if *brick_z && x % 2 == 1 { 0.5 } else { 0.0 };
                            let f = Vec3::new(
                                fraction(x, dims[0], bx),
                                fraction(y, dims[1], 0.0),
                                fraction(z, dims[2], bz),
                            );
                            let position = *min + (*max - *min) * f;
                            placements.push(Mat4::from_scale_rotation_translation(
                                scale, rotation, position,
                            ));
                        }
                    }
                }
                let random_count = self.rng.between(*random, *max_random);
                for _ in 0..random_count {
                    let rotation = angles(self.rng.vec_zyx(*rot_min, *rot_max));
                    let scale = sample_scale(&mut self.rng);
                    let position = self.rng.vec_zyx(*min, *max);
                    placements.push(Mat4::from_scale_rotation_translation(
                        scale, rotation, position,
                    ));
                }
                let seed = self.rng.0;
                for (i, transform) in placements.into_iter().enumerate().rev() {
                    self.rng.0 = if *same_seed {
                        seed
                    } else {
                        Random::nested_seed(seed, i as u32)
                    };
                    let mut nested = State {
                        parent_seed: Some(seed),
                        ..*state
                    };
                    nested.base = state.transform;
                    nested.transform *= transform;
                    sequence(self, &mut nested);
                }
                self.rng.0 = seed;
            }
            Operation::AttachTransform(name) => {
                if let Some(points) = state.attachment {
                    if let Some(point) = points.iter().find(|p| p.name == *name) {
                        state.transform = state.base;
                        state.transform *= if inverse {
                            point.transform.inverse()
                        } else {
                            point.transform
                        };
                    }
                }
            }
            Operation::AttachPlace(pattern, same_seed) => {
                if let Some(points) = state.attachment {
                    let seed = self.rng.0;
                    let matching: Vec<_> = points
                        .iter()
                        .filter(|point| {
                            pattern
                                .strip_suffix('*')
                                .map_or(point.name == *pattern, |p| point.name.starts_with(p))
                        })
                        .collect();
                    for (i, point) in matching.into_iter().enumerate().rev() {
                        self.rng.0 = if *same_seed {
                            seed
                        } else {
                            Random::nested_seed(seed, i as u32)
                        };
                        let mut nested = State {
                            base: state.transform,
                            transform: state.transform * point.transform,
                            parent_seed: Some(seed),
                            ..*state
                        };
                        sequence(self, &mut nested);
                    }
                    self.rng.0 = seed;
                }
            }
            Operation::Shape { meshes, points } => {
                state.attachment = Some(points);
                self.out
                    .parts
                    .extend(meshes.iter().map(|&(part, local)| Placed {
                        part,
                        transform: state.transform * local,
                        material: state.material,
                    }));
            }
            Operation::Light(sprite) => {
                self.out
                    .lights
                    .push((state.transform.w_axis.truncate(), state.material, *sprite))
            }
            Operation::Spot => self.out.spots.push((state.transform, state.material)),
            Operation::Sound(index) => self
                .out
                .sounds
                .push((state.transform.w_axis.truncate(), *index)),
            Operation::Skip => {}
        }
        state.depth -= u32::from(rule.count_as_level);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn seeded_picker_uses_the_recovered_generator() {
        let mut rng = Random(337);
        let picks = std::array::from_fn::<_, 8, _>(|_| rng.index(25));
        assert_eq!(picks, [12, 2, 1, 11, 15, 16, 10, 3]);
    }

    #[test]
    fn tile_seed_preserves_the_original_signed_grid_bits() {
        assert_eq!(block_seed(IVec2::ZERO), 0);
        assert_eq!(block_seed(IVec2::NEG_X), 0xffff);
        assert_eq!(block_seed(IVec2::ONE), 0x0123_0001);
        assert_eq!(block_seed(IVec2::NEG_ONE), 0xfedd_ffff);
    }

    #[test]
    #[ignore = "requires assets prepared from the original installer"]
    fn expands_the_shipped_city_repeatably() -> Result<(), Error> {
        let assets = Assets::from_dir(Path::new("data"))?;
        let city = City::read(&assets)?;
        assert_eq!(city.map_names.len(), 92);
        assert!((90..=115).contains(&city.parts.len()));
        let first = city.expand(IVec2::ZERO);
        let repeated = city.expand(IVec2::ZERO);
        assert_eq!(first.parts.len(), 5032);
        assert_eq!(city.expand(IVec2::Y).parts.len(), 5431);
        assert!(first.lights.len() > 1000);
        assert_eq!(first.lights, repeated.lights);
        assert!(!first.spots.is_empty());
        assert_eq!(first.spots, repeated.spots);
        assert_eq!(first.parts.len(), repeated.parts.len());
        for (a, b) in first.parts.iter().zip(repeated.parts.iter()) {
            assert_eq!(
                (a.part, a.transform, a.material),
                (b.part, b.transform, b.material)
            );
            assert!(a.transform.is_finite());
        }
        eprintln!(
            "{} part types, {} geometries and {} lights in district (0, 0), unresolved tokens {:?}",
            city.parts.len(),
            first.parts.len(),
            first.lights.len(),
            first.unresolved
        );
        Ok(())
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod dump {
    /// Writes block-local instance matrices for the 5x5 startup window to
    /// target/port-matrices.bin, for _rea/endless-city/compare-matrices.py.
    #[test]
    #[ignore]
    fn dump_matrices() {
        let assets = crate::assets::Assets::from_dir(std::path::Path::new("data")).unwrap();
        let city = super::City::read(&assets).unwrap();
        let mut out = Vec::new();
        for z in -2..=2_i32 {
            for x in -2..=2_i32 {
                let district = city.expand(glam::IVec2::new(x, z));
                out.extend(x.to_le_bytes());
                out.extend(z.to_le_bytes());
                out.extend((district.parts.len() as i32).to_le_bytes());
                for placed in &district.parts {
                    for v in placed.transform.to_cols_array() {
                        out.extend(v.to_le_bytes());
                    }
                    out.extend(placed.material.to_le_bytes());
                }
            }
        }
        std::fs::write("target/port-matrices.bin", out).unwrap();
    }
}
