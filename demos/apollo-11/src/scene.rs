//! The demo's world: `Lunar_final` and its always-loaded streaming levels
//! (`moon`, `egg`, `highlight_cameras`, `UILayout`), flattened into actors and
//! components with resolved properties and world transforms.
//!
//! Property resolution follows the engine: an instance only stores values that
//! differ from its archetype. A component's archetype is the same-named
//! subobject of its owner class's default object (`Default__X_C.Name` in the
//! Blueprint's package, then up the class chain); the native C++ defaults are
//! applied by the readers (see `defaults`).

use std::collections::HashMap;
use std::rc::Rc;

use glam::{Mat4, Quat, Vec3};

use crate::ue::{Assets, Package, Props, Result, Value};

/// UE rotator (pitch, yaw, roll in degrees) to quaternion, as
/// `FRotator::Quaternion` (UE is left-handed, Z up, X forward).
pub fn rotator_quat(r: [f32; 3]) -> Quat {
    let d = std::f32::consts::PI / 360.0;
    let (sp, cp) = (r[0] * d).sin_cos();
    let (sy, cy) = (r[1] * d).sin_cos();
    let (sr, cr) = (r[2] * d).sin_cos();
    Quat::from_xyzw(
        cr * sp * sy - sr * cp * cy,
        -cr * sp * cy - sr * cp * sy,
        cr * cp * sy - sr * sp * cy,
        cr * cp * cy + sr * sp * sy,
    )
}

/// `FRotationMatrix`: rows are the rotated X, Y, Z axes (row-vector
/// convention); returned as a column-vector glam matrix (columns = axes).
pub fn rotator_matrix(r: [f32; 3]) -> Mat4 {
    let k = std::f32::consts::PI / 180.0;
    let (sp, cp) = (r[0] * k).sin_cos();
    let (sy, cy) = (r[1] * k).sin_cos();
    let (sr, cr) = (r[2] * k).sin_cos();
    let x = Vec3::new(cp * cy, cp * sy, sp);
    let y = Vec3::new(sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp);
    let z = Vec3::new(-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp);
    Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), glam::Vec4::W)
}

#[derive(Clone, Copy, Debug)]
pub struct Transform {
    pub rotation: Quat,
    pub translation: Vec3,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Transform {
            rotation: Quat::IDENTITY,
            translation: Vec3::ZERO,
            scale: Vec3::ONE,
        }
    }
}

impl Transform {
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
    /// `FTransform::operator*(Child, Parent)`: child relative to parent.
    pub fn under(&self, parent: &Transform) -> Transform {
        Transform {
            rotation: parent.rotation * self.rotation,
            scale: parent.scale * self.scale,
            translation: parent.rotation * (parent.scale * self.translation) + parent.translation,
        }
    }
}

/// One object of a level (actor or component), its properties merged with its
/// archetype chain (instance first).
#[derive(Clone)]
pub struct Object {
    pub level: usize,
    pub index: i32,
    pub class: String,
    pub name: String,
    /// Full path inside the level package, e.g. `Lunar_final.PersistentLevel.Buzz`.
    pub path: String,
    /// Owning actor (for components), as an index into `World::objects`.
    pub owner: Option<usize>,
    /// Instance properties then archetypes' (first match wins in `get`).
    pub props: Vec<Rc<Props>>,
}

impl Object {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.props.iter().find_map(|p| p.get(name))
    }
    pub fn f32(&self, name: &str) -> Option<f32> {
        self.get(name).and_then(|v| v.as_f32())
    }
    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.get(name)? {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn vec3(&self, name: &str) -> Option<[f32; 3]> {
        match self.get(name)? {
            Value::Vec3(v) | Value::Rot(v) => Some(*v),
            _ => None,
        }
    }
    pub fn enm(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            Value::Enum(v) | Value::Name(v) => Some(v),
            _ => None,
        }
    }
}

pub struct Level {
    pub package: Rc<Package>,
    pub name: String,
}

pub struct World {
    pub levels: Vec<Level>,
    pub objects: Vec<Object>,
    /// (level, export index) -> object
    pub by_index: HashMap<(usize, i32), usize>,
    pub by_path: HashMap<String, usize>,
    /// reference skeletons of skeletal mesh components, for bone attachments
    pub skeletons: HashMap<usize, Vec<crate::ue::skel::Bone>>,
}

const SKIP: &[&str] = &[
    "BodySetup",
    "Polys",
    "Model",
    "NavCollision",
    "Function",
    "BoolProperty",
    "ObjectProperty",
    "FloatProperty",
    "IntProperty",
    "StructProperty",
    "ArrayProperty",
    "StrProperty",
    "InterfaceProperty",
    "NameProperty",
    "TextProperty",
    "DelegateProperty",
    "ByteProperty",
    "Level",
    "World",
    "BlueprintGeneratedClass",
    "LevelScriptBlueprint",
    "Blueprint",
];

impl World {
    pub fn load(assets: &Assets) -> Result<World> {
        let main = assets.package("/Game/Lunar_final")?;
        let mut names = vec!["/Game/Lunar_final".to_string()];
        for e in &main.exports {
            if main.class_name(e) == "LevelStreamingAlwaysLoaded" {
                let i = main
                    .exports
                    .iter()
                    .position(|x| std::ptr::eq(x, e))
                    .unwrap() as i32
                    + 1;
                let (p, _) = main.read_props(i)?;
                if let Some(Value::Name(n)) = p.get("PackageName") {
                    names.push(n.clone());
                }
            }
        }
        let mut w = World {
            levels: Vec::new(),
            objects: Vec::new(),
            by_index: HashMap::new(),
            by_path: HashMap::new(),
            skeletons: HashMap::new(),
        };
        let mut arch = Archetypes::default();
        for n in &names {
            let package = assets.package(n)?;
            let li = w.levels.len();
            w.levels.push(Level {
                package: package.clone(),
                name: n.clone(),
            });
            let p = &*package;
            for (k, e) in p.exports.iter().enumerate() {
                let i = k as i32 + 1;
                let class = p.class_name(e).to_string();
                if SKIP.contains(&class.as_str()) || e.name.starts_with("Default__") {
                    continue;
                }
                let path = p.obj_path(i);
                if !path.contains(".PersistentLevel.") {
                    continue;
                }
                let (props, _) = p.read_props(i)?;
                w.by_index.insert((li, i), w.objects.len());
                w.by_path.insert(path.clone(), w.objects.len());
                w.objects.push(Object {
                    level: li,
                    index: i,
                    class,
                    name: e.name.clone(),
                    path,
                    owner: None,
                    props: vec![Rc::new(props)],
                });
            }
            // owners and archetypes
            for oi in 0..w.objects.len() {
                if w.objects[oi].level != li {
                    continue;
                }
                let i = w.objects[oi].index;
                let outer = p.export(i).outer;
                if let Some(&o) = w.by_index.get(&(li, outer)) {
                    w.objects[oi].owner = Some(o);
                    // archetype: Default__<owner class>.<name>
                    let owner_class = p.export(w.objects[o].index).class;
                    let name = w.objects[oi].name.clone();
                    let extra = arch.component(assets, p, owner_class, &name);
                    w.objects[oi].props.extend(extra);
                } else {
                    let class = p.export(i).class;
                    let extra = arch.actor(assets, p, class);
                    w.objects[oi].props.extend(extra);
                }
            }
        }
        for i in 0..w.objects.len() {
            if w.objects[i].class != "SkeletalMeshComponent" {
                continue;
            }
            let Some(path) = w.objects[i].get("SkeletalMesh").and_then(|v| w.ref_path(i, v)) else { continue };
            if let Ok(bones) = assets.object(&path).and_then(|(p, e)| crate::ue::skel::load(&p, e)) {
                w.skeletons.insert(i, bones);
            }
        }
        Ok(w)
    }

    pub fn find(&self, path_suffix: &str) -> Option<usize> {
        self.objects
            .iter()
            .position(|o| o.path.ends_with(path_suffix))
    }

    pub fn obj_ref(&self, from: usize, v: &Value) -> Option<usize> {
        let i = v.as_obj()?;
        if i <= 0 {
            return None;
        }
        self.by_index.get(&(self.objects[from].level, i)).copied()
    }

    /// Package path of an import/export referenced by an object's property.
    pub fn ref_path(&self, from: usize, v: &Value) -> Option<String> {
        let i = v.as_obj()?;
        if i == 0 {
            return None;
        }
        let p = &self.levels[self.objects[from].level].package;
        Some(if i < 0 {
            p.obj_path(i)
        } else {
            format!(
                "{}.{}",
                self.levels[self.objects[from].level].name,
                p.obj_path(i)
            )
        })
    }

    pub fn relative(&self, o: usize) -> Transform {
        let ob = &self.objects[o];
        Transform {
            translation: Vec3::from(ob.vec3("RelativeLocation").unwrap_or([0.0; 3])),
            rotation: rotator_quat(ob.vec3("RelativeRotation").unwrap_or([0.0; 3])),
            scale: Vec3::from(ob.vec3("RelativeScale3D").unwrap_or([1.0; 3])),
        }
    }

    /// World transform of a scene component (attachment chain; sockets are
    /// resolved by the caller through `socket`).
    pub fn component_world(
        &self,
        o: usize,
        socket: &dyn Fn(usize, &str) -> Option<Transform>,
    ) -> Transform {
        let rel = self.relative(o);
        let ob = &self.objects[o];
        let parent = ob.get("AttachParent").and_then(|v| self.obj_ref(o, v));
        let Some(parent) = parent else { return rel };
        let mut pw = self.component_world(parent, socket);
        if let Some(s) = ob.enm("AttachSocketName") {
            let bone = || self.skeletons.get(&parent).and_then(|b| crate::ue::skel::bone_component(b, s));
            if let Some(st) = socket(parent, s).or_else(bone) {
                pw = st.under(&pw);
            }
        }
        let abs_loc = ob.bool("bAbsoluteLocation").unwrap_or(false);
        let abs_rot = ob.bool("bAbsoluteRotation").unwrap_or(false);
        let abs_scale = ob.bool("bAbsoluteScale").unwrap_or(false);
        let mut t = rel.under(&pw);
        if abs_loc {
            t.translation = rel.translation;
        }
        if abs_rot {
            t.rotation = rel.rotation;
        }
        if abs_scale {
            t.scale = rel.scale;
        }
        t
    }

    /// An InstancedStaticMeshComponent's instances (native data after the
    /// properties: LODData count, then PerInstanceSMData bulk-serialized as
    /// element size 80 and count: FMatrix, lightmap and shadowmap UV bias),
    /// as FInstanceStream records (7 float4 each, FInstanceStream::SetInstance):
    /// shadowmap UV bias, the transform's columns (translation in .w), the
    /// inverse transform's columns with PerInstanceRandom (FRandomStream from
    /// InstancingRandomSeed) in the last .w.
    pub fn instances(&self, o: usize) -> Option<Vec<[f32; 28]>> {
        let ob = &self.objects[o];
        let pkg = &self.levels[ob.level].package;
        let (_, mut r) = pkg.read_props(ob.index).ok()?;
        let lods = r.count().ok()?;
        if lods != 0 {
            return None;
        }
        if r.u32().ok()? != 80 {
            return None;
        }
        let n = r.count().ok()?;
        let mut seed = match ob.get("InstancingRandomSeed") {
            Some(crate::ue::Value::Int(v)) => *v as u32,
            _ => 0,
        };
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let mut m = glam::Mat4::from_cols_array(&r.fs::<16>().ok()?);
            if let Some(k) = std::env::var("APOLLO_ROCK_SCALE").ok().and_then(|v| v.parse::<f32>().ok()) {
                m = m * glam::Mat4::from_scale(glam::Vec3::splat(k));
            }
            let _lightmap = r.fs::<2>().ok()?;
            let shadow = r.fs::<2>().ok()?;
            // FRandomStream::GetFraction
            seed = seed.wrapping_mul(196314165).wrapping_add(907633515);
            let random = f32::from_bits(0x3F80_0000 | (seed >> 9)) - 1.0;
            let inv = m.inverse();
            // UE M[r][c] is glam column r, row c: the transform's column c is
            // (m.x_axis[c], m.y_axis[c], m.z_axis[c], m.w_axis[c])
            let col = |a: glam::Mat4, c: usize| [a.x_axis[c], a.y_axis[c], a.z_axis[c], a.w_axis[c]];
            let mut rec = [0.0f32; 28];
            rec[0..4].copy_from_slice(&[shadow[0], shadow[1], 0.0, 0.0]);
            for c in 0..3 {
                rec[4 + c * 4..8 + c * 4].copy_from_slice(&col(m, c));
                let ic = col(inv, c);
                rec[16 + c * 4..20 + c * 4].copy_from_slice(&[ic[0], ic[1], ic[2], 0.0]);
            }
            rec[27] = random;
            out.push(rec);
        }
        Some(out)
    }

    /// Root component of an actor.
    pub fn root(&self, actor: usize) -> Option<usize> {
        self.objects[actor]
            .get("RootComponent")
            .and_then(|v| self.obj_ref(actor, v))
    }

    pub fn components(&self, actor: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.objects.len()).filter(move |&i| self.objects[i].owner == Some(actor))
    }
}

/// Cache of class default objects and their subobjects.
#[derive(Default)]
struct Archetypes {
    cache: HashMap<(String, String), Vec<Rc<Props>>>,
}

impl Archetypes {
    /// The class (import) of a level object as (package, class name).
    fn class_of(p: &Package, class: i32) -> Option<(String, String)> {
        if class >= 0 {
            return None;
        }
        let name = p.obj_name(class).to_string();
        let pkg = p.import_package(class);
        Some((pkg, name))
    }

    fn defaults(
        &mut self,
        assets: &Assets,
        pkg: &str,
        class: &str,
        sub: Option<&str>,
    ) -> Vec<Rc<Props>> {
        let key = (format!("{pkg}.{class}"), sub.unwrap_or("").to_string());
        if let Some(v) = self.cache.get(&key) {
            return v.clone();
        }
        let mut out = Vec::new();
        if pkg.starts_with("/Game/") {
            if let Ok(p) = assets.package(pkg) {
                let cdo = format!("Default__{class}");
                if let Some(ci) = p.find_export_named(&cdo) {
                    let target = match sub {
                        None => Some(ci),
                        Some(s) => p.children(ci).find(|&k| p.export(k).name == s),
                    };
                    if let Some(t) = target {
                        if let Ok((pr, _)) = p.read_props(t) {
                            out.push(Rc::new(pr));
                        }
                    }
                    // parent class (BlueprintGeneratedClass SuperStruct)
                    if let Some(gi) = p.find_export_named(class) {
                        let sup = p.export(gi).sup;
                        if sup < 0 {
                            let spkg = p.import_package(sup);
                            let sname = p.obj_name(sup).to_string();
                            out.extend(self.defaults(assets, &spkg, &sname, sub));
                        }
                    }
                }
            }
        }
        self.cache.insert(key, out.clone());
        out
    }

    fn actor(&mut self, assets: &Assets, p: &Package, class: i32) -> Vec<Rc<Props>> {
        match Self::class_of(p, class) {
            Some((pkg, name)) => self.defaults(assets, &pkg, &name, None),
            None => Vec::new(),
        }
    }

    fn component(
        &mut self,
        assets: &Assets,
        p: &Package,
        owner_class: i32,
        name: &str,
    ) -> Vec<Rc<Props>> {
        match Self::class_of(p, owner_class) {
            Some((pkg, cls)) => self.defaults(assets, &pkg, &cls, Some(name)),
            None => Vec::new(),
        }
    }
}
