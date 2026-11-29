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
        count: [u32; 3],
        random: u32,
        edge: Option<[u32; 3]>,
        brick_x: bool,
        brick_z: bool,
        same_seed: bool,
    },
    AttachTransform(String),
    AttachPlace(String),
    Shape {
        meshes: Vec<usize>,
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
    transform: Mat4,
    attachment: Option<(Mat4, &'a [Attachment])>,
    material: i32,
    depth: u32,
    limit: u32,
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

struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(0x41c64e6d).wrapping_add(0x3039);
        self.0
    }

    fn between(&mut self, min: u32, max: u32) -> u32 {
        if max <= min {
            min
        } else {
            let count = 1 + max - min;
            min + self.index(count)
        }
    }

    fn index(&mut self, count: u32) -> u32 {
        let shift = 30u32.saturating_sub(count.ilog2());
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

    fn vec(&mut self, min: Vec3, max: Vec3) -> Vec3 {
        min + (max - min) * Vec3::new(self.unit(), self.unit(), self.unit())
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
            geometry_parts.push(Part {
                mesh,
                map,
                color,
                smoke: shape.text("renderSettings") == "rs_smoke",
                center: vector(shape, "sphereCenter"),
                radius: (shape.num("sphereRadius", 0) as f32).max(0.5),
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
                    threshold: if number("reverseEvalLevelCount") > 0 {
                        number("reverseEvalLevelCount")
                    } else {
                        number("evalLevel")
                    },
                    reverse: number("reverseEvalLevelCount") > 0,
                    less: words(node.text("definitionLess")),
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
                    count: n3("regularCount"),
                    random: number("randomCount"),
                    edge: node.get("edgeWidth").map(|_| n3("edgeWidth")),
                    brick_x: boolean("brickX", false),
                    brick_z: boolean("brickZ", false),
                    same_seed: boolean("sameRandomSeed", false),
                },
                "AttachmentTransformConstant" => {
                    Operation::AttachTransform(node.text("attachmentPoint").to_owned())
                }
                "AttachmentPlacer" => {
                    Operation::AttachPlace(node.text("attachmentPointName").to_owned())
                }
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
                        .map(|n| add_part(n))
                        .collect::<Result<Vec<_>, _>>()?;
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
            rules.insert(
                name.to_owned(),
                Rule {
                    operation,
                    words: words(node.text("definition")),
                    count_as_level: boolean(
                        "countAsLevel",
                        matches!(
                            node.kind.as_str(),
                            "Production"
                                | "LevelAwareProduction"
                                | "RandomPicker"
                                | "AttachmentPlacer"
                                | "BoxPlacer"
                                | "RotationPlacer"
                        ),
                    ),
                },
            );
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
            block_seed: (coord.x as u32).wrapping_mul(73856093)
                ^ (coord.y as u32).wrapping_mul(19349663),
        };
        let mut state = State {
            transform: Mat4::IDENTITY,
            attachment: None,
            material: 0,
            depth: 0,
            limit: self.levels,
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
                "[" => stack.push(*state),
                "]" => {
                    if let Some(prior) = stack.pop() {
                        *state = prior;
                    }
                }
                token => self.apply(token, state, nesting),
            }
        }
        if let Some(prior) = stack.first() {
            *state = *prior;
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
                self.rng.0 = if *relative {
                    Random::nested_seed(self.rng.0, *seed)
                } else {
                    seed.wrapping_add(self.block_seed)
                };
            }
            Operation::Transform(t) => state.transform *= if inverse { t.inverse() } else { *t },
            Operation::Reset(operation) => {
                let (scale, rotation, translation) =
                    state.transform.to_scale_rotation_translation();
                match operation.as_str() {
                    "reset_translation" => state.transform.w_axis = Vec3::ZERO.extend(1.0),
                    "reset_scale" => {
                        state.transform =
                            Mat4::from_rotation_translation(rotation.normalize(), translation)
                    }
                    "reset_rotation" => {
                        state.transform = Mat4::from_scale_rotation_translation(
                            scale,
                            Quat::IDENTITY,
                            translation,
                        )
                    }
                    "incr_mat_id" => state.material += 1,
                    "decr_mat_id" => state.material -= 1,
                    _ => {}
                }
            }
            Operation::Material(id, operation) => match operation.as_str() {
                "add" => state.material += id,
                "nand" => state.material &= !id,
                _ => state.material = *id,
            },
            Operation::Limit(min, max) => state.limit = state.depth + self.rng.between(*min, *max),
            Operation::Level {
                threshold,
                reverse,
                less,
            } => {
                let level = if *reverse {
                    state.limit.saturating_sub(state.depth)
                } else {
                    state.depth
                };
                if (*reverse && level > *threshold) || (!*reverse && level < *threshold) {
                    self.sequence(less, state, nesting);
                } else {
                    sequence(self, state);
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
                    let mut nested = *state;
                    let angle = start + (stop - start) * i as f32 / count as f32;
                    if *axis != Vec3::ZERO {
                        nested.transform *= Mat4::from_axis_angle(*axis, angle);
                    }
                    sequence(self, &mut nested);
                }
            }
            Operation::Box {
                min,
                max,
                rot_min,
                rot_max,
                count,
                random,
                edge,
                brick_x,
                brick_z,
                same_seed,
            } => {
                let seed = self.rng.0;
                let dims = *count;
                let mut placements = Vec::new();
                let mut add = |position, rotation| placements.push((position, rotation));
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
                            // The original draws scale samples even when the scale is fixed.
                            self.rng.vec(Vec3::ONE, Vec3::ONE);
                            let rotation = angles(self.rng.vec(*rot_min, *rot_max));
                            let bx = if *brick_x && z % 2 == 1 { 0.5 } else { 0.0 };
                            let bz = if *brick_z && x % 2 == 1 { 0.5 } else { 0.0 };
                            let f = Vec3::new(
                                fraction(x, dims[0], bx),
                                fraction(y, dims[1], 0.0),
                                fraction(z, dims[2], bz),
                            );
                            add(*min + (*max - *min) * f, rotation);
                        }
                    }
                }
                for _ in 0..*random {
                    self.rng.vec(Vec3::ONE, Vec3::ONE);
                    let rotation = angles(self.rng.vec(*rot_min, *rot_max));
                    add(self.rng.vec(*min, *max), rotation);
                }
                for (i, (position, rotation)) in placements.into_iter().enumerate().rev() {
                    self.rng.0 = if *same_seed {
                        seed
                    } else {
                        Random::nested_seed(seed, i as u32)
                    };
                    let mut nested = *state;
                    nested.transform *= Mat4::from_rotation_translation(rotation, position);
                    sequence(self, &mut nested);
                }
            }
            Operation::AttachTransform(name) => {
                if let Some((origin, points)) = state.attachment {
                    if let Some(point) = points.iter().find(|p| p.name == *name) {
                        state.transform = origin
                            * if inverse {
                                point.transform.inverse()
                            } else {
                                point.transform
                            };
                    }
                }
            }
            Operation::AttachPlace(pattern) => {
                if let Some((origin, points)) = state.attachment {
                    for point in points.iter().filter(|point| {
                        pattern
                            .strip_suffix('*')
                            .map_or(point.name == *pattern, |p| point.name.starts_with(p))
                    }) {
                        let mut nested = *state;
                        nested.transform = origin * point.transform;
                        sequence(self, &mut nested);
                    }
                }
            }
            Operation::Shape { meshes, points } => {
                state.attachment = Some((state.transform, points));
                self.out.parts.extend(meshes.iter().map(|&part| Placed {
                    part,
                    transform: state.transform,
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
    #[ignore = "requires assets prepared from the original installer"]
    fn expands_the_shipped_city_repeatably() -> Result<(), Error> {
        let assets = Assets::from_dir(Path::new("data"))?;
        let city = City::read(&assets)?;
        assert_eq!(city.map_names.len(), 92);
        assert!((90..=115).contains(&city.parts.len()));
        let first = city.expand(IVec2::ZERO);
        let repeated = city.expand(IVec2::ZERO);
        let adjacent = city.expand(IVec2::X);
        assert!(first.parts.len() > 1000);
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
        assert_ne!(first.lights, adjacent.lights);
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
