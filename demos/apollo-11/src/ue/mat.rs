//! UMaterial / UMaterialInstanceConstant: properties, the cooked inline shader
//! map (FMaterialShaderMap) and its uniform expression set.
//!
//! Inline shader map layout (one resource per material, SM5):
//!   i32 NumResources; per resource: u32 bCooked, u32 bValid, then
//!   FMaterialShaderMapId: usage, base material guid, quality, feature level,
//!     static switches (name, value, override, guid), component masks,
//!     terrain weights, referenced function guids, referenced parameter
//!     collection guids, shader type dependencies (FName + SHA-1), vertex
//!     factory dependencies (FName + SHA-1), two SHA-1 hashes;
//!   platform, friendly name;
//!   FUniformExpressionSet: vector, scalar, 2D texture and cube texture
//!     expression arrays, parameter collection guids, three per-frame arrays,
//!     one u32;
//!   debug description string;
//!   material shaders (count; FName type, absolute skip offset, data);
//!   mesh shader maps (count; FName vertex factory, then shaders as above).
//! Each shader record contains its DXBC (found inside the record).

use std::collections::HashMap;

use super::pkg::{Package, Props, Reader, Result, Value, err};

#[derive(Clone, Debug)]
pub enum Expr {
    VectorParam(String, [f32; 4]),
    ScalarParam(String, f32),
    /// a, b, op (0 add, 1 sub, 2 mul, 3 div, 4 dot)
    FoldedMath(Box<Expr>, Box<Expr>, u8),
    Constant([f32; 4], u8),
    Texture(i32),
    TextureParam(String, i32),
    Time,
    RealTime,
    Sine(Box<Expr>, bool),
    Clamp(Box<Expr>, Box<Expr>, Box<Expr>),
    AppendVector(Box<Expr>, Box<Expr>, u32),
    Unary(String, Box<Expr>),
    Binary(String, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct Shader {
    /// None for material shaders, else the vertex factory type name
    pub vertex_factory: Option<String>,
    pub ty: String,
    pub dxbc: Vec<u8>,
    /// The whole FShader record (bindings are decoded by `shrec`).
    pub record: Vec<u8>,
    /// Where the shader type's own parameters start in `record` (after the
    /// vertex factory block: FName, u8 frequency, 20-byte hash, i32 absolute
    /// skip offset).
    pub params_start: Option<usize>,
    /// where the vertex factory's own parameters start in `record` (they end
    /// at `params_start`)
    pub vf_params_start: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct ShaderMap {
    pub friendly: String,
    pub description: String,
    pub vectors: Vec<Expr>,
    pub scalars: Vec<Expr>,
    pub textures2d: Vec<Expr>,
    pub cubes: Vec<Expr>,
    pub shaders: Vec<Shader>,
}

impl ShaderMap {
    pub fn find(&self, vf: Option<&str>, ty: &str) -> Option<&Shader> {
        self.shaders
            .iter()
            .find(|s| s.vertex_factory.as_deref() == vf && s.ty == ty)
    }
}

fn expr(p: &Package, r: &mut Reader) -> Result<Expr> {
    let t = p.fname(r)?;
    let name = t.strip_prefix("FMaterialUniformExpression").unwrap_or(&t);
    let bx = |r: &mut Reader| -> Result<Box<Expr>> { Ok(Box::new(expr(p, r)?)) };
    Ok(match name {
        "VectorParameter" => Expr::VectorParam(p.fname(r)?, r.fs()?),
        "ScalarParameter" => Expr::ScalarParam(p.fname(r)?, r.f32()?),
        "FoldedMath" => {
            let a = bx(r)?;
            let b = bx(r)?;
            Expr::FoldedMath(a, b, r.u8()?)
        }
        "Constant" => {
            let v = r.fs()?;
            Expr::Constant(v, r.u8()?)
        }
        "Texture" => Expr::Texture(r.i32()?),
        "TextureParameter" => {
            let n = p.fname(r)?;
            Expr::TextureParam(n, r.i32()?)
        }
        "Time" => Expr::Time,
        "RealTime" => Expr::RealTime,
        "Sine" => {
            let x = bx(r)?;
            Expr::Sine(x, r.u32()? != 0)
        }
        "Clamp" => Expr::Clamp(bx(r)?, bx(r)?, bx(r)?),
        "AppendVector" => {
            let a = bx(r)?;
            let b = bx(r)?;
            Expr::AppendVector(a, b, r.u32()?)
        }
        "Floor" | "Ceil" | "Frac" | "Periodic" | "SquareRoot" | "Length" | "Abs" | "Logarithm2" => {
            Expr::Unary(name.to_string(), bx(r)?)
        }
        "Max" | "Min" | "Fmod" => Expr::Binary(name.to_string(), bx(r)?, bx(r)?),
        _ => return err(format!("{}: uniform expression {t} at {:#x}", p.path, r.o)),
    })
}

fn exprs(p: &Package, r: &mut Reader) -> Result<Vec<Expr>> {
    let n = r.count()?;
    (0..n).map(|_| expr(p, r)).collect()
}

fn shader_records(
    p: &Package,
    r: &mut Reader,
    vf: Option<&str>,
    out: &mut Vec<Shader>,
) -> Result<()> {
    let n = r.count()?;
    for _ in 0..n {
        let ty = p.fname(r)?;
        let skip = r.count()?;
        let rec = &p.data[r.o..skip];
        let Some(at) = rec.windows(4).position(|w| w == b"DXBC") else {
            return err(format!("{}: shader {ty} has no DXBC", p.path));
        };
        let len = u32::from_le_bytes(rec[at + 24..at + 28].try_into().unwrap()) as usize;
        let vf_at = vf.and_then(|vf| {
            let ni = p.names.iter().position(|n| n == vf)? as u32;
            let mut pat = ni.to_le_bytes().to_vec();
            pat.extend(0u32.to_le_bytes());
            rec.windows(8).position(|w| w == pat.as_slice()).map(|a| a + 33)
        });
        let params_start = vf.and_then(|vf| {
            let ni = p.names.iter().position(|n| n == vf)? as u32;
            let mut pat = ni.to_le_bytes().to_vec();
            pat.extend(0u32.to_le_bytes());
            let at = rec.windows(8).position(|w| w == pat.as_slice())?;
            let skip = u32::from_le_bytes(rec.get(at + 29..at + 33)?.try_into().ok()?) as usize;
            skip.checked_sub(r.o)
        });
        // Without a vertex factory (deferred decals), the type's own parameters
        // follow FMaterialShader's: its material arrays, then a fixed 492 bytes
        // (deferred scene textures, light attenuation, fog, eye adaptation...).
        let params_start = params_start.or_else(|| {
            if vf.is_some() {
                return None;
            }
            let u32_at = |o: usize| rec.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
            let mut o = 6;
            o += 4 + u32_at(o)? * 6;
            for _ in 0..4 {
                let n = u32_at(o)?;
                if n > 64 {
                    return None;
                }
                o += 4 + n * 8;
            }
            let start = o + 492;
            (start < at).then_some(start)
        });
        out.push(Shader {
            vertex_factory: vf.map(|s| s.to_string()),
            ty,
            dxbc: rec[at..at + len].to_vec(),
            record: rec.to_vec(),
            params_start,
            vf_params_start: vf_at,
        });
        r.o = skip;
    }
    Ok(())
}

fn shader_map(p: &Package, r: &mut Reader) -> Result<ShaderMap> {
    r.i32()?; // usage
    r.skip(16)?; // base material id
    r.i32()?; // quality level
    r.i32()?; // feature level
    let sw = r.count()?;
    for _ in 0..sw {
        p.fname(r)?;
        r.u32()?;
        r.u32()?;
        r.skip(16)?;
    }
    let cm = r.count()?;
    if cm != 0 {
        return err(format!("{}: static component masks", p.path));
    }
    let tl = r.count()?;
    if tl != 0 {
        return err(format!("{}: terrain layer weights", p.path));
    }
    let nf = r.count()?;
    r.skip(16 * nf)?;
    let nc = r.count()?;
    r.skip(16 * nc)?;
    for _ in 0..2 {
        let n = r.count()?;
        for _ in 0..n {
            p.fname(r)?;
            r.skip(20)?;
        }
    }
    r.skip(40)?;
    let _platform = r.i32()?;
    let friendly = r.fstr()?;
    let vectors = exprs(p, r)?;
    let scalars = exprs(p, r)?;
    let textures2d = exprs(p, r)?;
    let cubes = exprs(p, r)?;
    let n = r.count()?;
    r.skip(16 * n)?;
    for _ in 0..3 {
        if !exprs(p, r)?.is_empty() {
            return err(format!("{}: per-frame uniform expressions", p.path));
        }
    }
    r.u32()?;
    let description = r.fstr()?;
    let mut shaders = Vec::new();
    shader_records(p, r, None, &mut shaders)?;
    let nm = r.count()?;
    for _ in 0..nm {
        let vf = p.fname(r)?;
        shader_records(p, r, Some(&vf), &mut shaders)?;
    }
    Ok(ShaderMap {
        friendly,
        description,
        vectors,
        scalars,
        textures2d,
        cubes,
        shaders,
    })
}

fn inline_maps(p: &Package, r: &mut Reader) -> Result<Option<ShaderMap>> {
    let n = r.count()?;
    let mut out = None;
    for _ in 0..n {
        r.u32()?;
        if r.u32()? != 0 {
            let m = shader_map(p, r)?;
            if out.is_none() {
                out = Some(m);
            }
        }
    }
    Ok(out)
}

/// One material or material instance, with the package object index of its
/// parent (for instances) and the parameter overrides it sets.
#[derive(Clone)]
pub struct Material {
    pub path: String,
    pub is_instance: bool,
    pub props: Props,
    pub parent: Option<String>,
    pub scalars: HashMap<String, f32>,
    pub vectors: HashMap<String, [f32; 4]>,
    pub textures: HashMap<String, String>,
    pub static_switches: Vec<(String, bool)>,
    pub shader_map: Option<ShaderMap>,
}

pub fn load(p: &Package, exp: i32, path: &str) -> Result<Material> {
    let class = p.class_name(p.export(exp)).to_string();
    let (props, mut r) = p.read_props(exp)?;
    let is_instance = class == "MaterialInstanceConstant";
    if !is_instance && class != "Material" {
        return err(format!("{path}: {class} is not a material"));
    }
    let mut m = Material {
        path: path.to_string(),
        is_instance,
        parent: props.obj("Parent").map(|i| p.obj_path(i)),
        scalars: HashMap::new(),
        vectors: HashMap::new(),
        textures: HashMap::new(),
        static_switches: Vec::new(),
        shader_map: None,
        props: Props::default(),
    };
    let pname = |v: &Props| {
        v.get("ParameterName").and_then(|n| {
            if let Value::Name(s) = n {
                Some(s.clone())
            } else {
                None
            }
        })
    };
    for v in props.array("ScalarParameterValues").unwrap_or(&[]) {
        if let (Some(p), Some(n)) = (v.as_props(), v.as_props().and_then(pname)) {
            m.scalars.insert(n, p.f32("ParameterValue").unwrap_or(0.0));
        }
    }
    for v in props.array("VectorParameterValues").unwrap_or(&[]) {
        if let (Some(pp), Some(n)) = (v.as_props(), v.as_props().and_then(pname)) {
            m.vectors
                .insert(n, pp.vec4("ParameterValue").unwrap_or([0.0; 4]));
        }
    }
    for v in props.array("TextureParameterValues").unwrap_or(&[]) {
        if let (Some(pp), Some(n)) = (v.as_props(), v.as_props().and_then(pname)) {
            if let Some(o) = pp.obj("ParameterValue") {
                m.textures.insert(n, p.obj_path(o));
            }
        }
    }
    if is_instance {
        if props.bool("bHasStaticPermutationResource") == Some(true) {
            // FStaticParameterSet: switches (name, value, override, guid),
            // component masks, terrain layer weights.
            let n = r.count()?;
            for _ in 0..n {
                let name = p.fname(&mut r)?;
                let v = r.u32()? != 0;
                r.u32()?;
                r.skip(16)?;
                m.static_switches.push((name, v));
            }
            if r.count()? != 0 || r.count()? != 0 {
                return err(format!("{path}: static masks"));
            }
            m.shader_map = inline_maps(p, &mut r)?;
        }
    } else {
        m.shader_map = inline_maps(p, &mut r)?;
    }
    m.props = props;
    Ok(m)
}
