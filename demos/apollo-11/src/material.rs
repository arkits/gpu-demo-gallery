//! Material resolution: an instance chain (MaterialInstanceConstant /
//! dynamic instances) over a base UMaterial, the base material's referenced
//! texture list, and evaluation of the uniform expression set into the
//! `Material` uniform buffer.
//!
//! Texture list (`UMaterial::ExpressionTextureReferences`, transient, rebuilt
//! on load by 0xb7dc20): for each entry of `Expressions`, a material function
//! call contributes the textures of its function and every function it
//! depends on (post-order, 0xb8f1e0); any other expression contributes its
//! `Texture`; all through AddUnique (0x5a2d40). A TextureObject whose
//! `Texture` was never set keeps the class default (`DefaultTexture`), which
//! the cooked file omits.
//!
//! Buffer layout (`FUniformExpressionSet`): one float4 per vector expression,
//! then the scalar expressions packed four per float4.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ue::mat::{Expr, Material, ShaderMap};
use crate::ue::{self, Assets, Package, Result, Value, err};

pub const DEFAULT_TEXTURE: &str = "/Engine/EngineResources/DefaultTexture.DefaultTexture";

/// A base material with what every instance shares.
pub struct Base {
    pub path: String,
    pub material: Material,
    /// ExpressionTextureReferences (object paths).
    pub textures: Vec<String>,
    pub blend_mode: String,
    pub shading_model: String,
    pub two_sided: bool,
    /// the Normal input is connected (UMaterial::HasNormalConnected)
    pub has_normal: bool,
}

/// One drawable material: base + parameter overrides (leaf first).
#[derive(Clone)]
pub struct Instance {
    pub path: String,
    pub base: Rc<Base>,
    pub chain: Vec<Rc<Material>>,
    /// Shader map to use: an instance with static permutations has its own.
    pub shader_map_owner: Option<Rc<Material>>,
    /// Runtime overrides (MaterialInstanceDynamic).
    pub dyn_scalars: HashMap<String, f32>,
    pub dyn_vectors: HashMap<String, [f32; 4]>,
    pub dyn_textures: HashMap<String, String>,
}

impl Instance {
    pub fn shader_map(&self) -> &ShaderMap {
        if let Some(m) = &self.shader_map_owner {
            if let Some(s) = &m.shader_map {
                return s;
            }
        }
        self.base
            .material
            .shader_map
            .as_ref()
            .expect("base material has a shader map")
    }

    pub fn scalar(&self, name: &str, default: f32) -> f32 {
        if let Some(v) = self.dyn_scalars.get(name) {
            return *v;
        }
        self.chain
            .iter()
            .find_map(|m| m.scalars.get(name).copied())
            .unwrap_or(default)
    }

    pub fn vector(&self, name: &str, default: [f32; 4]) -> [f32; 4] {
        if let Some(v) = self.dyn_vectors.get(name) {
            return *v;
        }
        self.chain
            .iter()
            .find_map(|m| m.vectors.get(name).copied())
            .unwrap_or(default)
    }

    pub fn texture_param(&self, name: &str) -> Option<String> {
        if let Some(v) = self.dyn_textures.get(name) {
            return Some(v.clone());
        }
        self.chain
            .iter()
            .find_map(|m| m.textures.get(name).cloned())
    }

    /// Texture of a uniform texture expression (object path).
    pub fn texture(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Texture(i) => self.base.textures.get(*i as usize).cloned(),
            Expr::TextureParam(n, i) => self
                .texture_param(n)
                .or_else(|| self.base.textures.get(*i as usize).cloned()),
            _ => None,
        }
    }

    pub fn eval(&self, e: &Expr, t: &Times) -> [f32; 4] {
        match e {
            Expr::VectorParam(n, d) => self.vector(n, *d),
            // FMaterialUniformExpressionScalarParameter::GetNumberValue
            // replicates the value into all four channels (G = B = A = R), so a
            // folded Constant3Vector * ScalarParameter stays a colour.
            Expr::ScalarParam(n, d) => [self.scalar(n, *d); 4],
            Expr::Constant(v, _) => *v,
            Expr::Time => [t.game, 0.0, 0.0, 0.0],
            Expr::RealTime => [t.real, 0.0, 0.0, 0.0],
            Expr::FoldedMath(a, b, op) => {
                let (a, b) = (self.eval(a, t), self.eval(b, t));
                match op {
                    0 => std::array::from_fn(|i| a[i] + b[i]),
                    1 => std::array::from_fn(|i| a[i] - b[i]),
                    2 => std::array::from_fn(|i| a[i] * b[i]),
                    3 => std::array::from_fn(|i| a[i] / b[i]),
                    _ => {
                        let d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
                        [d; 4]
                    }
                }
            }
            Expr::Sine(x, cos) => {
                let v = self.eval(x, t)[0];
                [if *cos { v.cos() } else { v.sin() }, 0.0, 0.0, 0.0]
            }
            Expr::Clamp(x, lo, hi) => {
                let (x, lo, hi) = (self.eval(x, t), self.eval(lo, t), self.eval(hi, t));
                std::array::from_fn(|i| x[i].max(lo[i]).min(hi[i]))
            }
            Expr::AppendVector(a, b, n) => {
                let (a, b) = (self.eval(a, t), self.eval(b, t));
                let n = *n as usize;
                std::array::from_fn(|i| if i < n { a[i] } else { b[i - n] })
            }
            Expr::Unary(f, x) => {
                let x = self.eval(x, t);
                std::array::from_fn(|i| match f.as_str() {
                    "Floor" => x[i].floor(),
                    "Ceil" => x[i].ceil(),
                    "Frac" => x[i] - x[i].floor(),
                    "Periodic" => x[i] % 1.0,
                    "SquareRoot" => x[i].sqrt(),
                    "Abs" => x[i].abs(),
                    "Logarithm2" => x[i].log2(),
                    "Length" => (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt(),
                    _ => x[i],
                })
            }
            Expr::Binary(f, a, b) => {
                let (a, b) = (self.eval(a, t), self.eval(b, t));
                std::array::from_fn(|i| match f.as_str() {
                    "Max" => a[i].max(b[i]),
                    "Min" => a[i].min(b[i]),
                    _ => a[i] % b[i],
                })
            }
            Expr::Texture(_) | Expr::TextureParam(..) => [0.0; 4],
        }
    }

    /// Contents of the Material uniform buffer.
    pub fn uniform_data(&self, t: &Times) -> Vec<u8> {
        let sm = self.shader_map();
        let mut v: Vec<f32> = Vec::new();
        for e in &sm.vectors {
            v.extend(self.eval(e, t));
        }
        let mut s: Vec<f32> = sm.scalars.iter().map(|e| self.eval(e, t)[0]).collect();
        s.resize(s.len().div_ceil(4) * 4, 0.0);
        v.extend(s);
        if v.is_empty() {
            v.resize(4, 0.0);
        }
        bytemuck::cast_slice(&v).to_vec()
    }
}

#[derive(Clone, Copy, Default)]
pub struct Times {
    pub game: f32,
    pub real: f32,
}

pub struct Materials {
    bases: HashMap<String, Rc<Base>>,
    raw: HashMap<String, Rc<Material>>,
    instances: HashMap<String, Instance>,
}

fn props_of(p: &Package, i: i32) -> Option<ue::Props> {
    p.read_props(i).ok().map(|x| x.0)
}

#[allow(dead_code)]
fn export_named(p: &Package, name: &str) -> Option<i32> {
    p.exports
        .iter()
        .position(|e| e.name == name && e.outer == 0)
        .map(|i| i as i32 + 1)
}

/// Texture an expression references (`GetReferencedTexture`).
fn expr_texture(p: &Package, i: i32) -> Option<String> {
    let class = p.class_name(p.export(i));
    let props = props_of(p, i)?;
    match props.get("Texture") {
        Some(Value::Obj(o)) if *o != 0 => Some(p.obj_path(*o)),
        Some(_) => None,
        None if class == "MaterialExpressionTextureObject" => Some(DEFAULT_TEXTURE.into()),
        None => None,
    }
}

fn function_expressions(a: &Assets, path: &str) -> Result<(Rc<Package>, Vec<i32>)> {
    let (p, i) = a.object(path)?;
    let props = props_of(&p, i).unwrap_or_default();
    let ex = props
        .array("FunctionExpressions")
        .unwrap_or(&[])
        .iter()
        .filter_map(|v| v.as_obj())
        .collect();
    Ok((p, ex))
}

fn dependent_functions(a: &Assets, path: &str, out: &mut Vec<String>) -> Result<()> {
    let (p, ex) = function_expressions(a, path)?;
    for i in ex {
        if p.class_name(p.export(i)) == "MaterialExpressionMaterialFunctionCall" {
            if let Some(f) = props_of(&p, i).and_then(|pr| pr.obj("MaterialFunction")) {
                if f != 0 {
                    let c = p.obj_path(f);
                    dependent_functions(a, &c, out)?;
                    if !out.contains(&c) {
                        out.push(c);
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn texture_references(a: &Assets, p: &Package, mat: i32) -> Result<Vec<String>> {
    let props = props_of(p, mat).unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    let add = |t: Option<String>, out: &mut Vec<String>| {
        if let Some(t) = t {
            if !out.contains(&t) {
                out.push(t);
            }
        }
    };
    for v in props.array("Expressions").unwrap_or(&[]) {
        let Some(i) = v.as_obj() else { continue };
        if i <= 0 {
            continue;
        }
        if p.class_name(p.export(i)) == "MaterialExpressionMaterialFunctionCall" {
            if let Some(f) = props_of(p, i).and_then(|pr| pr.obj("MaterialFunction")) {
                if f != 0 {
                    let mut fs = vec![p.obj_path(f)];
                    let first = fs[0].clone();
                    dependent_functions(a, &first, &mut fs)?;
                    for fpath in fs {
                        let (fp, ex) = function_expressions(a, &fpath)?;
                        for j in ex {
                            add(expr_texture(&fp, j), &mut out);
                        }
                    }
                }
            }
            continue;
        }
        add(expr_texture(p, i), &mut out);
    }
    Ok(out)
}

impl Materials {
    pub fn new() -> Self {
        Materials {
            bases: HashMap::new(),
            raw: HashMap::new(),
            instances: HashMap::new(),
        }
    }

    fn raw(&mut self, a: &Assets, path: &str) -> Result<(Rc<Material>, Rc<Package>, i32)> {
        let (p, i) = a.object(path)?;
        if let Some(m) = self.raw.get(path) {
            return Ok((m.clone(), p, i));
        }
        let m = Rc::new(ue::mat::load(&p, i, path)?);
        self.raw.insert(path.to_string(), m.clone());
        Ok((m, p, i))
    }

    /// Resolve a material interface (`/Game/x/Y.Y`) to a drawable instance.
    pub fn instance(&mut self, a: &Assets, path: &str) -> Result<Instance> {
        if let Some(i) = self.instances.get(path) {
            return Ok(i.clone());
        }
        let mut chain = Vec::new();
        let mut cur = path.to_string();
        let mut own_map = None;
        let (base_m, bp, bi) = loop {
            let (m, p, i) = self.raw(a, &cur)?;
            if !m.is_instance {
                break (m, p, i);
            }
            if own_map.is_none() && m.shader_map.is_some() {
                own_map = Some(m.clone());
            }
            chain.push(m.clone());
            let Some(parent) = m.parent.clone() else {
                return err(format!("{cur}: instance without parent"));
            };
            cur = parent;
            if chain.len() > 16 {
                return err(format!("{path}: instance chain too long"));
            }
        };
        chain.push(base_m.clone());
        let base = if let Some(b) = self.bases.get(&cur) {
            b.clone()
        } else {
            let textures = texture_references(a, &bp, bi)?;
            let b = Rc::new(Base {
                path: cur.clone(),
                blend_mode: base_m
                    .props
                    .enm("BlendMode")
                    .unwrap_or("BLEND_Opaque")
                    .to_string(),
                shading_model: base_m
                    .props
                    .enm("ShadingModel")
                    .unwrap_or("MSM_DefaultLit")
                    .to_string(),
                two_sided: base_m.props.bool("TwoSided").unwrap_or(false),
                has_normal: base_m
                    .props
                    .get("Normal")
                    .and_then(|v| v.as_props())
                    .and_then(|p| p.get("Expression"))
                    .is_some_and(|e| e.as_obj().is_some_and(|o| o != 0)),
                material: Material {
                    path: base_m.path.clone(),
                    is_instance: false,
                    props: base_m.props.clone(),
                    parent: None,
                    scalars: base_m.scalars.clone(),
                    vectors: base_m.vectors.clone(),
                    textures: base_m.textures.clone(),
                    static_switches: Vec::new(),
                    shader_map: base_m.shader_map.clone(),
                },
                textures,
            });
            self.bases.insert(cur.clone(), b.clone());
            b
        };
        let inst = Instance {
            path: path.to_string(),
            base,
            chain,
            shader_map_owner: own_map,
            dyn_scalars: HashMap::new(),
            dyn_vectors: HashMap::new(),
            dyn_textures: HashMap::new(),
        };
        self.instances.insert(path.to_string(), inst.clone());
        Ok(inst)
    }
}

impl Default for Materials {
    fn default() -> Self {
        Self::new()
    }
}
