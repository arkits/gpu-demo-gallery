//! Shader Model 4 token streams to WGSL.
//!
//! Every register is a `vec4<u32>` holding raw bits, as in D3D; each instruction
//! bitcasts its sources to the type it computes in and stores raw bits back. Varyings
//! are matched by semantic between the paired vertex and pixel shaders (`link`).

use super::dxbc::{self, Index, Instr, Operand, Prog, Shader, SigElem, ot};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum T {
    F,
    I,
    U,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interp {
    Perspective,
    Centroid,
    Linear,
    LinearCentroid,
    Flat,
    Sample,
}

#[derive(Clone, Debug)]
pub struct Varying {
    pub name: String,
    pub index: u32,
    pub location: u32,
    pub ncomp: u32,
    /// 1 uint, 2 sint, 3 float.
    pub ctype: u32,
    pub interp: Interp,
}

/// Inter-stage interface of one vertex/pixel pair.
#[derive(Clone, Debug, Default)]
pub struct Link {
    pub varyings: Vec<Varying>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexDim {
    Buffer,
    D1,
    D2,
    D2Array,
    D3,
    Cube,
    CubeArray,
    D2Ms,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleKind {
    Float,
    Sint,
    Uint,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ResKind {
    Cbuffer {
        size: u32,
    },
    Texture {
        dim: TexDim,
        depth: bool,
        kind: SampleKind,
    },
    /// `Buffer<T>` read with `ld`, bound as a read-only storage array of vec4.
    Buffer {
        kind: SampleKind,
    },
    Sampler {
        compare: bool,
    },
}

#[derive(Clone, Debug)]
pub struct Resource {
    pub group: u32,
    pub binding: u32,
    pub slot: u32,
    pub name: String,
    pub kind: ResKind,
}

#[derive(Clone, Debug)]
pub struct VertexInput {
    pub name: String,
    pub index: u32,
    pub location: u32,
    pub ncomp: u32,
    pub ctype: u32,
}

#[derive(Clone, Debug)]
pub struct Translated {
    pub wgsl: String,
    pub resources: Vec<Resource>,
    pub vertex_inputs: Vec<VertexInput>,
    /// Pixel shader: render target indices written.
    pub targets: Vec<(u32, u32, u32)>,
    pub writes_depth: bool,
    pub uses_discard: bool,
}

pub const TEX_BASE: u32 = 16;
pub const SAMPLER_BASE: u32 = 40;

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn bail<T>(s: impl Into<String>) -> Result<T, Error> {
    Err(Error(s.into()))
}

fn is_sv(e: &SigElem) -> bool {
    e.sv != 0 || e.name.eq_ignore_ascii_case("SV_Position")
}

fn ps_interp(ps: &Shader) -> BTreeMap<u32, Interp> {
    let mut m = BTreeMap::new();
    for i in &ps.ins {
        if matches!(
            i.name,
            "dcl_input_ps" | "dcl_input_ps_siv" | "dcl_input_ps_sgv"
        ) {
            let mode = match i.ctrl & 0xf {
                1 => Interp::Flat,
                3 => Interp::Centroid,
                4 => Interp::Linear,
                5 => Interp::LinearCentroid,
                6 | 7 => Interp::Sample,
                _ => Interp::Perspective,
            };
            m.insert(i.ops[0].reg(), mode);
        }
    }
    m
}

/// Locations for every non-system output of `vs`, with the pixel shader's interpolation.
pub fn link(vs: &Shader, ps: Option<&Shader>) -> Link {
    let interp = ps.map(ps_interp).unwrap_or_default();
    let mut out = Link::default();
    for e in vs.osgn.iter().filter(|e| !is_sv(e)) {
        let mut mode = Interp::Perspective;
        if let Some(ps) = ps {
            if let Some(p) = ps
                .isgn
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(&e.name) && p.index == e.index)
            {
                if let Some(m) = interp.get(&p.reg) {
                    mode = *m;
                }
            }
        }
        if e.ctype != 3 {
            mode = Interp::Flat;
        }
        out.varyings.push(Varying {
            name: e.name.clone(),
            index: e.index,
            location: out.varyings.len() as u32,
            ncomp: e.ncomp(),
            ctype: e.ctype,
            interp: mode,
        });
    }
    out
}

fn interp_attr(i: Interp) -> &'static str {
    match i {
        Interp::Perspective => "",
        Interp::Centroid => " @interpolate(perspective, centroid)",
        Interp::Linear => " @interpolate(linear)",
        Interp::LinearCentroid => " @interpolate(linear, centroid)",
        Interp::Flat => " @interpolate(flat)",
        Interp::Sample => " @interpolate(perspective, sample)",
    }
}

fn scalar(t: T) -> &'static str {
    match t {
        T::F => "f32",
        T::I => "i32",
        T::U => "u32",
    }
}

fn ty(t: T, n: usize) -> String {
    if n == 1 {
        scalar(t).to_string()
    } else {
        format!("vec{n}<{}>", scalar(t))
    }
}

fn ctype_t(c: u32) -> T {
    match c {
        1 => T::U,
        2 => T::I,
        _ => T::F,
    }
}

const XYZW: [char; 4] = ['x', 'y', 'z', 'w'];

fn sw(c: &[u8]) -> String {
    c.iter().map(|&i| XYZW[i as usize]).collect()
}

fn mask_comps(mask: u32) -> Vec<u8> {
    (0..4u8).filter(|i| mask & (1 << i) != 0).collect()
}

fn flit(bits: u32) -> String {
    let f = f32::from_bits(bits);
    if f.is_finite() {
        let s = format!("{f:?}");
        if s.contains('.') || s.contains('e') {
            format!("{s}f")
        } else {
            format!("{s}.0f")
        }
    } else {
        format!("bitcast<f32>({bits:#x}u)")
    }
}

fn ilit(bits: u32) -> String {
    let v = bits as i32;
    if v == i32::MIN {
        "i32(-2147483647i - 1i)".into()
    } else {
        format!("{v}i")
    }
}

fn lit(t: T, bits: u32) -> String {
    match t {
        T::F => flit(bits),
        T::I => ilit(bits),
        T::U => format!("{bits:#x}u"),
    }
}

#[derive(Clone, Copy, Debug)]
struct TexInfo {
    dim: TexDim,
    kind: SampleKind,
    depth: bool,
}

struct Ctx {
    out: String,
    depth: usize,
    tex: BTreeMap<u32, TexInfo>,
    tmp: usize,
}

impl Ctx {
    fn line(&mut self, s: &str) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn fresh(&mut self) -> String {
        self.tmp += 1;
        format!("_t{}", self.tmp)
    }

    fn index(&self, ix: &Index) -> Result<String, Error> {
        Ok(match ix {
            Index::Imm(v) => format!("{v}u"),
            Index::Rel(v, o) => {
                let e = self.src(o, T::U, &[0])?;
                if *v == 0 { e } else { format!("({e} + {v}u)") }
            }
        })
    }

    /// The operand as a raw `vec4<u32>` (or an indexed element of one).
    fn base(&self, o: &Operand) -> Result<String, Error> {
        Ok(match o.ty {
            ot::TEMP => format!("r{}", o.reg()),
            ot::INPUT => match &o.idx[..] {
                [Index::Imm(r)] => format!("v{r}"),
                _ => return bail("indexed input"),
            },
            ot::OUTPUT => format!("o{}", o.reg()),
            ot::INDEXABLE_TEMP => format!("x{}[{}]", o.reg(), self.index(&o.idx[1])?),
            ot::CONSTANT_BUFFER => format!("cb{}.v[{}]", o.reg(), self.index(&o.idx[1])?),
            ot::IMMEDIATE_CONSTANT_BUFFER => format!("icb[{}]", self.index(&o.idx[0])?),
            t => return bail(format!("source operand type {t}")),
        })
    }

    /// The source components `comps` (destination positions) typed as `t`.
    fn src(&self, o: &Operand, t: T, comps: &[u8]) -> Result<String, Error> {
        let n = comps.len();
        let sel: Vec<u8> = comps.iter().map(|&c| o.swz[c as usize]).collect();
        let mut e = if o.ty == ot::IMM32 {
            let parts: Vec<String> = sel.iter().map(|&c| lit(t, o.imm[c as usize])).collect();
            if n == 1 {
                parts[0].clone()
            } else {
                format!("{}({})", ty(t, n), parts.join(", "))
            }
        } else {
            let b = self.base(o)?;
            let raw = format!("{b}.{}", sw(&sel));
            match t {
                T::U => raw,
                _ => format!("bitcast<{}>({raw})", ty(t, n)),
            }
        };
        if o.abs {
            e = format!("abs({e})");
        }
        if o.neg {
            e = format!("-({e})");
        }
        Ok(e)
    }

    /// Store `val` (type `t`, one component per set bit of the mask, or one scalar
    /// broadcast) into the destination operand.
    fn store(&mut self, d: &Operand, t: T, val: String, n: usize, sat: bool) -> Result<(), Error> {
        if d.ty == ot::NULL {
            return Ok(());
        }
        let val = if sat && t == T::F {
            format!("saturate({val})")
        } else {
            val
        };
        let conv = |e: String| match t {
            T::U => e,
            _ => format!("bitcast<u32>({e})"),
        };
        if d.ty == ot::OUTPUT_DEPTH {
            let line = format!("odepth = {};", conv(val));
            self.line(&line);
            return Ok(());
        }
        let b = self.base(d)?;
        let comps = mask_comps(d.mask);
        if n == 1 {
            if comps.len() == 1 {
                let line = format!("{b}.{} = {};", XYZW[comps[0] as usize], conv(val));
                self.line(&line);
            } else {
                let tv = self.fresh();
                let line = format!("let {tv} = {};", conv(val));
                self.line(&line);
                for c in comps {
                    let line = format!("{b}.{} = {tv};", XYZW[c as usize]);
                    self.line(&line);
                }
            }
            return Ok(());
        }
        if n != comps.len() {
            return bail("component count mismatch");
        }
        let tv = self.fresh();
        let line = format!("let {tv} = {};", val);
        self.line(&line);
        for (i, c) in comps.iter().enumerate() {
            let e = conv(format!("{tv}.{}", XYZW[i]));
            let line = format!("{b}.{} = {e};", XYZW[*c as usize]);
            self.line(&line);
        }
        Ok(())
    }

    fn dcomps(d: &Operand) -> Vec<u8> {
        if d.ty == ot::NULL || d.ty == ot::OUTPUT_DEPTH {
            vec![0]
        } else {
            mask_comps(d.mask)
        }
    }

    fn cond(&self, o: &Operand, nz: bool) -> Result<String, Error> {
        let e = self.src(o, T::U, &[0])?;
        Ok(if nz {
            format!("({e} != 0u)")
        } else {
            format!("({e} == 0u)")
        })
    }

    fn coord_n(dim: TexDim) -> usize {
        match dim {
            TexDim::Buffer | TexDim::D1 => 1,
            TexDim::D2 | TexDim::D2Ms => 2,
            TexDim::D2Array | TexDim::D3 | TexDim::Cube => 3,
            TexDim::CubeArray => 4,
        }
    }

    fn tex_of(&self, o: &Operand) -> Result<TexInfo, Error> {
        self.tex
            .get(&o.reg())
            .copied()
            .ok_or_else(|| Error(format!("undeclared t{}", o.reg())))
    }

    /// The texture fetch expression for sample-family instructions (a vec4, or a scalar for compares).
    fn sample_expr(&mut self, i: &Instr) -> Result<(String, bool), Error> {
        let addr = &i.ops[1];
        let t = &i.ops[2];
        let info = self.tex_of(t)?;
        let tn = format!("tex{}", t.reg());
        let cn = Self::coord_n(info.dim);
        let all: Vec<u8> = (0..4).collect();
        let off = i.offsets.map(|o| match info.dim {
            TexDim::D2 | TexDim::D2Array => format!(", vec2<i32>({}, {})", o[0], o[1]),
            TexDim::D3 => format!(", vec3<i32>({}, {}, {})", o[0], o[1], o[2]),
            _ => String::new(),
        });
        let off = off
            .filter(|_| i.offsets != Some([0, 0, 0]))
            .unwrap_or_default();
        if i.name == "ld_ms" && info.dim != TexDim::D2Ms {
            let c = self.src(addr, T::I, &[0, 1])?;
            return Ok((format!("textureLoad({tn}, {c}, 0)"), info.depth));
        }
        if i.name == "ld_ms" {
            let c = self.src(addr, T::I, &[0, 1])?;
            let si = self.src(&i.ops[3], T::I, &[0])?;
            return Ok((format!("textureLoad({tn}, {c}, {si})"), info.depth));
        }
        if i.name == "ld" {
            let c = self.src(addr, T::I, &all)?;
            let cv = self.fresh();
            let line = format!("let {cv} = {c};");
            self.line(&line);
            let e = match info.dim {
                TexDim::Buffer => {
                    let fetch = format!("{tn}[u32({cv}.x)]");
                    return Ok((fetch, false));
                }
                TexDim::D1 => format!("textureLoad({tn}, {cv}.x, {cv}.y)"),
                TexDim::D2 => {
                    let p = if off.is_empty() {
                        format!("{cv}.xy")
                    } else {
                        let o = i.offsets.unwrap();
                        format!("({cv}.xy + vec2<i32>({}, {}))", o[0], o[1])
                    };
                    format!("textureLoad({tn}, {p}, {cv}.w)")
                }
                TexDim::D2Ms => format!("textureLoad({tn}, {cv}.xy, 0)"),
                TexDim::D2Array => format!("textureLoad({tn}, {cv}.xy, {cv}.z, {cv}.w)"),
                TexDim::D3 => format!("textureLoad({tn}, {cv}.xyz, {cv}.w)"),
                _ => return bail("ld from cube"),
            };
            return Ok((e, info.depth));
        }
        let s = &i.ops[3];
        let sn = format!("smp{}", s.reg());
        let ccomps: Vec<u8> = (0..cn as u8).collect();
        let (coord, layer) = match info.dim {
            TexDim::D2Array => (
                self.src(addr, T::F, &[0, 1])?,
                Some(format!("i32(round({}))", self.src(addr, T::F, &[2])?)),
            ),
            TexDim::CubeArray => (
                self.src(addr, T::F, &[0, 1, 2])?,
                Some(format!("i32(round({}))", self.src(addr, T::F, &[3])?)),
            ),
            _ => (self.src(addr, T::F, &ccomps)?, None),
        };
        let layer = layer.map(|l| format!(", {l}")).unwrap_or_default();
        let e = match i.name {
            "sample" => format!("textureSample({tn}, {sn}, {coord}{layer}{off})"),
            "sample_b" => {
                format!(
                    "textureSampleBias({tn}, {sn}, {coord}{layer}, {}{off})",
                    self.src(&i.ops[4], T::F, &[0])?
                )
            }
            "sample_l" => {
                let l = self.src(&i.ops[4], T::F, &[0])?;
                let l = if info.depth { format!("i32({l})") } else { l };
                format!("textureSampleLevel({tn}, {sn}, {coord}{layer}, {l}{off})")
            }
            "sample_d" => {
                let gn = match info.dim {
                    TexDim::D3 | TexDim::Cube | TexDim::CubeArray => vec![0, 1, 2],
                    _ => vec![0, 1],
                };
                format!(
                    "textureSampleGrad({tn}, {sn}, {coord}{layer}, {}, {}{off})",
                    self.src(&i.ops[4], T::F, &gn)?,
                    self.src(&i.ops[5], T::F, &gn)?
                )
            }
            "sample_c" => {
                format!(
                    "textureSampleCompare({tn}, {sn}, {coord}{layer}, {}{off})",
                    self.src(&i.ops[4], T::F, &[0])?
                )
            }
            "sample_c_lz" => format!(
                "textureSampleCompareLevel({tn}, {sn}, {coord}{layer}, {}{off})",
                self.src(&i.ops[4], T::F, &[0])?
            ),
            "gather4" => {
                let comp = s.swz[0];
                format!("textureGather({comp}, {tn}, {sn}, {coord}{layer}{off})")
            }
            "lod" => {
                let cv = self.fresh();
                let line = format!(
                    "let {cv} = {coord} * vec{cn}<f32>(textureDimensions({tn}).xy{});",
                    if cn == 3 { ", 1.0" } else { "" }
                );
                self.line(&line);
                let lv = self.fresh();
                let line = format!(
                    "let {lv} = 0.5 * log2(max(dot(dpdx({cv}), dpdx({cv})), dot(dpdy({cv}), dpdy({cv}))));"
                );
                self.line(&line);
                format!(
                    "vec4<f32>(clamp({lv}, 0.0, f32(textureNumLevels({tn})) - 1.0), {lv}, 0.0, 0.0)"
                )
            }
            n => return bail(format!("sample op {n}")),
        };
        let scalar = matches!(i.name, "sample_c" | "sample_c_lz")
            || (info.depth && i.name != "gather4" && i.name != "lod");
        Ok((e, scalar))
    }

    fn instr(&mut self, i: &Instr) -> Result<(), Error> {
        let o = &i.ops;
        match i.name {
            "dcl_temps" | "dcl_global_flags" | "dcl_constantbuffer" | "dcl_sampler"
            | "dcl_resource" | "dcl_input" | "dcl_input_sgv" | "dcl_input_siv" | "dcl_input_ps"
            | "dcl_input_ps_sgv" | "dcl_input_ps_siv" | "dcl_output" | "dcl_output_sgv"
            | "dcl_output_siv" | "dcl_indexable_temp" | "customdata" | "nop" => {}
            "mov" | "movc" => {
                let c = Self::dcomps(&o[0]);
                let float = i.sat || o.iter().skip(1).any(|x| x.neg || x.abs);
                let t = if float { T::F } else { T::U };
                let e = if i.name == "mov" {
                    self.src(&o[1], t, &c)?
                } else {
                    let n = c.len();
                    let cond = self.src(&o[1], T::U, &c)?;
                    let zero = if n == 1 {
                        "0u".to_string()
                    } else {
                        format!("vec{n}<u32>(0u)")
                    };
                    format!(
                        "select({}, {}, {cond} != {zero})",
                        self.src(&o[3], t, &c)?,
                        self.src(&o[2], t, &c)?
                    )
                };
                self.store(&o[0], t, e, c.len(), i.sat)?;
            }
            "add" | "mul" | "div" | "min" | "max" | "mad" => {
                let c = Self::dcomps(&o[0]);
                let a = self.src(&o[1], T::F, &c)?;
                let b = self.src(&o[2], T::F, &c)?;
                let e = match i.name {
                    "add" => format!("{a} + {b}"),
                    "mul" => format!("{a} * {b}"),
                    "div" => format!("{a} / {b}"),
                    "min" => format!("min({a}, {b})"),
                    "max" => format!("max({a}, {b})"),
                    _ => format!("{a} * {b} + {}", self.src(&o[3], T::F, &c)?),
                };
                self.store(&o[0], T::F, e, c.len(), i.sat)?;
            }
            "dp2" | "dp3" | "dp4" => {
                let k: &[u8] = match i.name {
                    "dp2" => &[0, 1],
                    "dp3" => &[0, 1, 2],
                    _ => &[0, 1, 2, 3],
                };
                let e = format!(
                    "dot({}, {})",
                    self.src(&o[1], T::F, k)?,
                    self.src(&o[2], T::F, k)?
                );
                self.store(&o[0], T::F, e, 1, i.sat)?;
            }
            "exp" | "log" | "rsq" | "sqrt" | "frc" | "round_ne" | "round_ni" | "round_pi"
            | "round_z" | "rcp" | "deriv_rtx" | "deriv_rty" | "deriv_rtx_coarse"
            | "deriv_rty_coarse" | "deriv_rtx_fine" | "deriv_rty_fine" => {
                let c = Self::dcomps(&o[0]);
                let a = self.src(&o[1], T::F, &c)?;
                let f = match i.name {
                    "exp" => "exp2",
                    "log" => "log2",
                    "rsq" => "inverseSqrt",
                    "sqrt" => "sqrt",
                    "frc" => "fract",
                    "round_ne" => "round",
                    "round_ni" => "floor",
                    "round_pi" => "ceil",
                    "round_z" => "trunc",
                    "deriv_rtx" => "dpdx",
                    "deriv_rty" => "dpdy",
                    "deriv_rtx_coarse" => "dpdxCoarse",
                    "deriv_rty_coarse" => "dpdyCoarse",
                    "deriv_rtx_fine" => "dpdxFine",
                    "deriv_rty_fine" => "dpdyFine",
                    _ => "",
                };
                let e = if i.name == "rcp" {
                    format!("1.0 / {a}")
                } else {
                    format!("{f}({a})")
                };
                self.store(&o[0], T::F, e, c.len(), i.sat)?;
            }
            "sincos" => {
                for (d, f) in [(&o[0], "sin"), (&o[1], "cos")] {
                    if d.ty == ot::NULL {
                        continue;
                    }
                    let c = Self::dcomps(d);
                    let e = format!("{f}({})", self.src(&o[2], T::F, &c)?);
                    self.store(d, T::F, e, c.len(), i.sat)?;
                }
            }
            "lt" | "ge" | "eq" | "ne" | "ilt" | "ige" | "ieq" | "ine" | "ult" | "uge" => {
                let c = Self::dcomps(&o[0]);
                let n = c.len();
                let t = match i.name.as_bytes()[0] {
                    b'i' => T::I,
                    b'u' => T::U,
                    _ => T::F,
                };
                let opn = match i.name.trim_start_matches(['i', 'u']) {
                    "lt" => "<",
                    "ge" => ">=",
                    "eq" => "==",
                    _ => "!=",
                };
                let a = self.src(&o[1], t, &c)?;
                let b = self.src(&o[2], t, &c)?;
                let (z, m) = if n == 1 {
                    ("0u".to_string(), "0xffffffffu".to_string())
                } else {
                    (
                        format!("vec{n}<u32>(0u)"),
                        format!("vec{n}<u32>(0xffffffffu)"),
                    )
                };
                self.store(
                    &o[0],
                    T::U,
                    format!("select({z}, {m}, {a} {opn} {b})"),
                    n,
                    false,
                )?;
            }
            "iadd" | "imax" | "imin" | "ishr" | "imad" | "imul" => {
                let (d, s0) = if i.name == "imul" {
                    (&o[1], 2)
                } else {
                    (&o[0], 1)
                };
                let c = Self::dcomps(d);
                let a = self.src(&o[s0], T::I, &c)?;
                let e = match i.name {
                    "iadd" => format!("{a} + {}", self.src(&o[2], T::I, &c)?),
                    "imax" => format!("max({a}, {})", self.src(&o[2], T::I, &c)?),
                    "imin" => format!("min({a}, {})", self.src(&o[2], T::I, &c)?),
                    "ishr" => format!(
                        "{a} >> ({} & {})",
                        self.src(&o[2], T::U, &c)?,
                        Self::uvec(c.len(), 31)
                    ),
                    "imad" => format!(
                        "{a} * {} + {}",
                        self.src(&o[2], T::I, &c)?,
                        self.src(&o[3], T::I, &c)?
                    ),
                    _ => format!("{a} * {}", self.src(&o[s0 + 1], T::I, &c)?),
                };
                if i.name == "imul" && o[0].ty != ot::NULL {
                    return bail("imul high half");
                }
                self.store(d, T::I, e, c.len(), false)?;
            }
            "ineg" => {
                let c = Self::dcomps(&o[0]);
                let e = format!("-({})", self.src(&o[1], T::I, &c)?);
                self.store(&o[0], T::I, e, c.len(), false)?;
            }
            "ishl" | "ushr" | "and" | "or" | "xor" | "umax" | "umin" | "udiv" | "not" => {
                let c = Self::dcomps(&o[0]);
                let n = c.len();
                let a = self.src(&o[1], T::U, &c)?;
                let e = match i.name {
                    "not" => format!("~({a})"),
                    "ishl" => format!(
                        "{a} << ({} & {})",
                        self.src(&o[2], T::U, &c)?,
                        Self::uvec(n, 31)
                    ),
                    "ushr" => format!(
                        "{a} >> ({} & {})",
                        self.src(&o[2], T::U, &c)?,
                        Self::uvec(n, 31)
                    ),
                    "and" => format!("{a} & {}", self.src(&o[2], T::U, &c)?),
                    "or" => format!("{a} | {}", self.src(&o[2], T::U, &c)?),
                    "xor" => format!("{a} ^ {}", self.src(&o[2], T::U, &c)?),
                    "umax" => format!("max({a}, {})", self.src(&o[2], T::U, &c)?),
                    "umin" => format!("min({a}, {})", self.src(&o[2], T::U, &c)?),
                    _ => return bail("udiv"),
                };
                self.store(&o[0], T::U, e, n, false)?;
            }
            "ftoi" | "ftou" | "itof" | "utof" => {
                let c = Self::dcomps(&o[0]);
                let n = c.len();
                let (st, dt) = match i.name {
                    "ftoi" => (T::F, T::I),
                    "ftou" => (T::F, T::U),
                    "itof" => (T::I, T::F),
                    _ => (T::U, T::F),
                };
                let e = format!("{}({})", ty(dt, n), self.src(&o[1], st, &c)?);
                self.store(&o[0], dt, e, n, i.sat)?;
            }
            "sample" | "sample_b" | "sample_l" | "sample_d" | "sample_c" | "sample_c_lz" | "ld"
            | "ld_ms" | "gather4" | "lod" => {
                let c = Self::dcomps(&o[0]);
                let (e, scalar) = self.sample_expr(i)?;
                let info = self.tex_of(&o[2])?;
                let rt = match info.kind {
                    SampleKind::Float => T::F,
                    SampleKind::Sint => T::I,
                    SampleKind::Uint => T::U,
                };
                if scalar {
                    self.store(&o[0], rt, e, 1, i.sat)?;
                } else {
                    let sv = self.fresh();
                    let line = format!("let {sv} = {e};");
                    self.line(&line);
                    let sel: Vec<u8> = c.iter().map(|&k| o[2].swz[k as usize]).collect();
                    let e = format!("{sv}.{}", sw(&sel));
                    self.store(&o[0], rt, e, c.len(), i.sat)?;
                }
            }
            "resinfo" => {
                let c = Self::dcomps(&o[0]);
                let info = self.tex_of(&o[2])?;
                let tn = format!("tex{}", o[2].reg());
                let mip = self.src(&o[1], T::U, &[0])?;
                let dims = match info.dim {
                    TexDim::D2Ms => format!("vec2<u32>(textureDimensions({tn})), 0u"),
                    TexDim::D2 | TexDim::Cube => {
                        format!("vec2<u32>(textureDimensions({tn}, {mip})), 0u")
                    }
                    TexDim::D2Array => {
                        format!("vec2<u32>(textureDimensions({tn}, {mip})), textureNumLayers({tn})")
                    }
                    TexDim::D3 => format!("vec3<u32>(textureDimensions({tn}, {mip}))"),
                    _ => return bail("resinfo dim"),
                };
                let rv = self.fresh();
                let levels = if info.dim == TexDim::D2Ms {
                    "1u".to_string()
                } else {
                    format!("textureNumLevels({tn})")
                };
                let line = format!("let {rv} = vec4<u32>({dims}, {levels});");
                self.line(&line);
                let sel: Vec<u8> = c.iter().map(|&k| o[2].swz[k as usize]).collect();
                let e = format!("{rv}.{}", sw(&sel));
                match i.ctrl & 3 {
                    2 => self.store(&o[0], T::U, e, c.len(), false)?,
                    1 => {
                        // rcpFloat: reciprocal of the sizes, mip count stays as float.
                        let n = c.len();
                        let ev = format!(
                            "vec4<f32>(1.0 / vec3<f32>({rv}.xyz), f32({rv}.w)).{}",
                            sw(&sel)
                        );
                        self.store(&o[0], T::F, ev, n, i.sat)?
                    }
                    _ => self.store(
                        &o[0],
                        T::F,
                        format!("{}({e})", ty(T::F, c.len())),
                        c.len(),
                        i.sat,
                    )?,
                }
            }
            "sample_info" => {
                let c = Self::dcomps(&o[0]);
                let ms = self
                    .tex
                    .get(&o[1].reg())
                    .map(|t| t.dim == TexDim::D2Ms)
                    .unwrap_or(false);
                let e = if ms {
                    format!("textureNumSamples(tex{})", o[1].reg())
                } else {
                    "1u".to_string()
                };
                if i.ctrl & 1 != 0 {
                    self.store(&o[0], T::U, e, 1, false)?;
                } else {
                    self.store(&o[0], T::F, format!("f32({e})"), 1, false)?;
                }
                let _ = c;
            }
            "if" => {
                let c = self.cond(&o[0], i.nz)?;
                self.line(&format!("if {c} {{"));
                self.depth += 1;
            }
            "else" => {
                self.depth -= 1;
                self.line("} else {");
                self.depth += 1;
            }
            "endif" | "endloop" => {
                self.depth -= 1;
                self.line("}");
            }
            "loop" => {
                self.line("loop {");
                self.depth += 1;
            }
            "break" => self.line("break;"),
            "continue" => self.line("continue;"),
            "breakc" | "continuec" | "retc" | "discard" => {
                let c = self.cond(&o[0], i.nz)?;
                let what = match i.name {
                    "breakc" => "break",
                    "continuec" => "continue",
                    "retc" => "return",
                    _ => "discard",
                };
                self.line(&format!("if {c} {{ {what}; }}"));
            }
            "ret" => self.line("return;"),
            n => return bail(format!("unsupported instruction {n}")),
        }
        Ok(())
    }

    fn uvec(n: usize, v: u32) -> String {
        if n == 1 {
            format!("{v}u")
        } else {
            format!("vec{n}<u32>({v}u)")
        }
    }
}

fn res_dim(d: u32) -> Result<TexDim, Error> {
    Ok(match d {
        1 => TexDim::Buffer,
        2 => TexDim::D1,
        3 => TexDim::D2,
        4 => TexDim::D2Ms,
        5 => TexDim::D3,
        6 => TexDim::Cube,
        8 => TexDim::D2Array,
        10 => TexDim::CubeArray,
        x => return bail(format!("resource dimension {x}")),
    })
}

fn tex_type(info: &TexInfo) -> String {
    let k = match info.kind {
        SampleKind::Float => "f32",
        SampleKind::Sint => "i32",
        SampleKind::Uint => "u32",
    };
    if info.depth {
        return match info.dim {
            TexDim::D2 => "texture_depth_2d".into(),
            TexDim::D2Ms => "texture_depth_multisampled_2d".into(),
            TexDim::D2Array => "texture_depth_2d_array".into(),
            TexDim::Cube => "texture_depth_cube".into(),
            _ => "texture_depth_2d".into(),
        };
    }
    match info.dim {
        TexDim::D1 => format!("texture_1d<{k}>"),
        TexDim::D2 => format!("texture_2d<{k}>"),
        TexDim::D2Ms => format!("texture_multisampled_2d<{k}>"),
        TexDim::D2Array => format!("texture_2d_array<{k}>"),
        TexDim::D3 => format!("texture_3d<{k}>"),
        TexDim::Cube => format!("texture_cube<{k}>"),
        TexDim::CubeArray => format!("texture_cube_array<{k}>"),
        TexDim::Buffer => unreachable!(),
    }
}

/// Translate one vertex or pixel shader. `group` is the bind group its resources use.
pub fn translate(sh: &Shader, link: &Link, group: u32) -> Result<Translated, Error> {
    translate_opts(sh, link, group, &Default::default())
}

/// As `translate`, with the texture slots bound to depth-format textures.
pub fn translate_opts(
    sh: &Shader,
    link: &Link,
    group: u32,
    depth_slots: &std::collections::HashSet<u32>,
) -> Result<Translated, Error> {
    translate_full(sh, link, group, depth_slots, false)
}

/// `single_sample`: multisampled resources are bound as ordinary textures (sample 0).
pub fn translate_full(
    sh: &Shader,
    link: &Link,
    group: u32,
    depth_slots: &std::collections::HashSet<u32>,
    single_sample: bool,
) -> Result<Translated, Error> {
    if !matches!(sh.prog, Prog::Vs | Prog::Ps) {
        return bail(format!("{:?} shaders are translated by hand", sh.prog));
    }
    let mut temps = 0;
    let mut itemps = Vec::new();
    let mut icb: Vec<u32> = Vec::new();
    let mut cbs: BTreeMap<u32, u32> = BTreeMap::new();
    let mut samplers: BTreeMap<u32, bool> = BTreeMap::new();
    let mut tex: BTreeMap<u32, TexInfo> = BTreeMap::new();
    for i in &sh.ins {
        match i.name {
            "dcl_temps" => temps = i.extra[0],
            "dcl_indexable_temp" => itemps.push((i.extra[0], i.extra[1])),
            "customdata" => icb = i.extra.clone(),
            "dcl_constantbuffer" => {
                let o = &i.ops[0];
                let n = match o.idx.get(1) {
                    Some(Index::Imm(n)) => *n,
                    _ => 4096,
                };
                cbs.insert(o.reg(), n);
            }
            "dcl_sampler" => {
                samplers.insert(i.ops[0].reg(), i.ctrl & 0xf == 1);
            }
            "dcl_resource" => {
                let ret = i.extra.first().copied().unwrap_or(0x5555) & 0xf;
                let kind = match ret {
                    3 => SampleKind::Sint,
                    4 => SampleKind::Uint,
                    _ => SampleKind::Float,
                };
                let mut dim = res_dim(i.ctrl & 0x1f)?;
                if dim == TexDim::D2Ms && single_sample {
                    dim = TexDim::D2;
                }
                tex.insert(
                    i.ops[0].reg(),
                    TexInfo {
                        dim,
                        kind,
                        depth: false,
                    },
                );
            }
            _ => {}
        }
    }
    for s in depth_slots {
        if let Some(t) = tex.get_mut(s) {
            t.depth = true;
        }
    }
    // Textures read with a comparison become depth textures.
    for i in &sh.ins {
        if matches!(i.name, "sample_c" | "sample_c_lz") {
            if let Some(t) = tex.get_mut(&i.ops[2].reg()) {
                t.depth = true;
            }
        }
    }
    let mut cx = Ctx {
        out: String::new(),
        depth: 1,
        tex: tex.clone(),
        tmp: 0,
    };
    let mut resources = Vec::new();
    let name_of = |ty: u32, slot: u32| -> String {
        sh.binds
            .iter()
            .find(|b| b.bind == slot && (b.ty == ty || (ty == 2 && b.ty == 1)))
            .map(|b| b.name.clone())
            .unwrap_or_else(|| format!("slot{slot}"))
    };
    let mut head = String::new();
    head.push_str("diagnostic(off, derivative_uniformity);\n\n");
    for (&slot, &n) in &cbs {
        let name = name_of(0, slot);
        let size = sh
            .cbs
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.size)
            .unwrap_or(n * 16)
            .max(n * 16);
        let len = size.div_ceil(16);
        writeln!(head, "struct Cb{slot} {{ v: array<vec4<u32>, {len}> }}").unwrap();
        writeln!(
            head,
            "@group({group}) @binding({slot}) var<uniform> cb{slot}: Cb{slot}; // {name}"
        )
        .unwrap();
        resources.push(Resource {
            group,
            binding: slot,
            slot,
            name,
            kind: ResKind::Cbuffer { size: len * 16 },
        });
    }
    for (&slot, info) in &tex {
        let name = name_of(2, slot);
        let b = TEX_BASE + slot;
        if info.dim == TexDim::Buffer {
            let k = match info.kind {
                SampleKind::Float => "f32",
                SampleKind::Sint => "i32",
                SampleKind::Uint => "u32",
            };
            writeln!(head, "@group({group}) @binding({b}) var<storage, read> tex{slot}: array<vec4<{k}>>; // {name}")
                .unwrap();
            resources.push(Resource {
                group,
                binding: b,
                slot,
                name,
                kind: ResKind::Buffer { kind: info.kind },
            });
        } else {
            writeln!(
                head,
                "@group({group}) @binding({b}) var tex{slot}: {}; // {name}",
                tex_type(info)
            )
            .unwrap();
            resources.push(Resource {
                group,
                binding: b,
                slot,
                name,
                kind: ResKind::Texture {
                    dim: info.dim,
                    depth: info.depth,
                    kind: info.kind,
                },
            });
        }
    }
    for (&slot, &cmp) in &samplers {
        let name = name_of(3, slot);
        let b = SAMPLER_BASE + slot;
        let t = if cmp { "sampler_comparison" } else { "sampler" };
        writeln!(
            head,
            "@group({group}) @binding({b}) var smp{slot}: {t}; // {name}"
        )
        .unwrap();
        resources.push(Resource {
            group,
            binding: b,
            slot,
            name,
            kind: ResKind::Sampler { compare: cmp },
        });
    }
    if !icb.is_empty() {
        let n = icb.len() / 4;
        let vals: Vec<String> = icb
            .chunks(4)
            .map(|c| {
                format!(
                    "vec4<u32>({:#x}u, {:#x}u, {:#x}u, {:#x}u)",
                    c[0], c[1], c[2], c[3]
                )
            })
            .collect();
        writeln!(
            head,
            "const icb = array<vec4<u32>, {n}>({});",
            vals.join(", ")
        )
        .unwrap();
    }
    for r in 0..temps {
        writeln!(head, "var<private> r{r}: vec4<u32>;").unwrap();
    }
    for (r, n) in &itemps {
        writeln!(head, "var<private> x{r}: array<vec4<u32>, {n}>;").unwrap();
    }
    let in_regs: BTreeSet<u32> = sh.isgn.iter().map(|e| e.reg).collect();
    for r in &in_regs {
        writeln!(head, "var<private> v{r}: vec4<u32>;").unwrap();
    }
    let out_regs: BTreeSet<u32> = sh
        .osgn
        .iter()
        .filter(|e| e.name != "SV_Depth")
        .map(|e| e.reg)
        .collect();
    for r in &out_regs {
        writeln!(head, "var<private> o{r}: vec4<u32>;").unwrap();
    }
    let writes_depth = sh
        .osgn
        .iter()
        .any(|e| e.name.eq_ignore_ascii_case("SV_Depth"));
    if writes_depth {
        head.push_str("var<private> odepth: u32;\n");
    }
    // Body.
    cx.line("");
    cx.out.clear();
    for i in &sh.ins {
        cx.instr(i)
            .map_err(|e| Error(format!("{}: {}", i.name, e.0)))?;
    }
    let body = std::mem::take(&mut cx.out);
    let uses_discard = sh.ins.iter().any(|i| i.name == "discard");

    let mut ep = String::new();
    let mut vertex_inputs = Vec::new();
    let mut targets = Vec::new();
    let copy_in = |e: &SigElem, src: &str, ep: &mut String| {
        let n = e.ncomp() as usize;
        let f = e.first() as u8;
        let comps: Vec<u8> = (f..f + n as u8).collect();
        let conv = |x: String| {
            if ctype_t(e.ctype) == T::U {
                x
            } else {
                format!("bitcast<{}>({x})", ty(T::U, 1))
            }
        };
        if n == 1 {
            writeln!(
                ep,
                "  v{}.{} = {};",
                e.reg,
                XYZW[f as usize],
                conv(src.to_string())
            )
            .unwrap();
        } else {
            for (k, c) in comps.iter().enumerate() {
                writeln!(
                    ep,
                    "  v{}.{} = {};",
                    e.reg,
                    XYZW[*c as usize],
                    conv(format!("{src}.{}", XYZW[k]))
                )
                .unwrap();
            }
        }
    };
    match sh.prog {
        Prog::Vs => {
            let mut ins = String::new();
            let mut loc = 0;
            let mut args = Vec::new();
            for e in &sh.isgn {
                match e.sv {
                    6 => args.push(format!("@builtin(vertex_index) vid{}: u32", e.reg)),
                    8 => args.push(format!("@builtin(instance_index) iid{}: u32", e.reg)),
                    0 => {
                        let n = e.ncomp() as usize;
                        writeln!(
                            ins,
                            "  @location({loc}) a{}: {},",
                            loc,
                            ty(ctype_t(e.ctype), n)
                        )
                        .unwrap();
                        vertex_inputs.push(VertexInput {
                            name: e.name.clone(),
                            index: e.index,
                            location: loc,
                            ncomp: n as u32,
                            ctype: e.ctype,
                        });
                        loc += 1;
                    }
                    x => return bail(format!("vertex input system value {x}")),
                }
            }
            let mut outs = String::from("  @builtin(position) pos: vec4<f32>,\n");
            for v in &link.varyings {
                let t = ty(ctype_t(v.ctype), v.ncomp as usize);
                writeln!(
                    outs,
                    "  @location({}){} l{}: {t},",
                    v.location,
                    interp_attr(v.interp),
                    v.location
                )
                .unwrap();
            }
            if !ins.is_empty() {
                writeln!(ep, "struct VsIn {{\n{ins}}}").unwrap();
                args.insert(0, "inp: VsIn".into());
            }
            writeln!(ep, "struct VsOut {{\n{outs}}}").unwrap();
            writeln!(ep, "@vertex\nfn main({}) -> VsOut {{", args.join(", ")).unwrap();
            let mut l = 0;
            for e in &sh.isgn {
                match e.sv {
                    6 => writeln!(ep, "  v{}.x = vid{};", e.reg, e.reg).unwrap(),
                    8 => writeln!(ep, "  v{}.x = iid{};", e.reg, e.reg).unwrap(),
                    _ => {
                        copy_in(e, &format!("inp.a{l}"), &mut ep);
                        l += 1;
                    }
                }
            }
            ep.push_str("  shader_main();\n  var out: VsOut;\n");
            for e in &sh.osgn {
                let f = e.first() as u8;
                let n = e.ncomp() as u8;
                let comps: Vec<u8> = (f..f + n).collect();
                let raw = format!("o{}.{}", e.reg, sw(&comps));
                if is_sv(e) {
                    if e.sv == 1 || e.name.eq_ignore_ascii_case("SV_Position") {
                        writeln!(ep, "  out.pos = bitcast<vec4<f32>>({raw});").unwrap();
                    }
                    continue;
                }
                let v = link
                    .varyings
                    .iter()
                    .find(|v| v.name.eq_ignore_ascii_case(&e.name) && v.index == e.index)
                    .ok_or_else(|| Error(format!("no varying for {}{}", e.name, e.index)))?;
                let t = ctype_t(v.ctype);
                let val = if t == T::U {
                    raw
                } else {
                    format!("bitcast<{}>({raw})", ty(t, n as usize))
                };
                writeln!(ep, "  out.l{} = {val};", v.location).unwrap();
            }
            ep.push_str("  return out;\n}\n");
        }
        Prog::Ps => {
            let mut ins = String::new();
            let mut assigns = String::new();
            for e in &sh.isgn {
                if e.sv == 1 || e.name.eq_ignore_ascii_case("SV_Position") {
                    writeln!(ins, "  @builtin(position) pos: vec4<f32>,").unwrap();
                    // D3D's SV_Position.w in a pixel shader is clip w; WGSL's is 1 / w.
                    copy_in(e, "vec4<f32>(inp.pos.xyz, 1.0 / inp.pos.w)", &mut assigns);
                    continue;
                }
                if e.sv == 9 {
                    writeln!(ins, "  @builtin(front_facing) ff: bool,").unwrap();
                    writeln!(
                        assigns,
                        "  v{}.{} = select(0u, 0xffffffffu, inp.ff);",
                        e.reg,
                        XYZW[e.first() as usize]
                    )
                    .unwrap();
                    continue;
                }
                if e.sv == 10 {
                    writeln!(ins, "  @builtin(sample_index) si: u32,").unwrap();
                    writeln!(
                        assigns,
                        "  v{}.{} = inp.si;",
                        e.reg,
                        XYZW[e.first() as usize]
                    )
                    .unwrap();
                    continue;
                }
                if e.sv != 0 {
                    return bail(format!("pixel input system value {}", e.sv));
                }
                let Some(v) = link
                    .varyings
                    .iter()
                    .find(|v| v.name.eq_ignore_ascii_case(&e.name) && v.index == e.index)
                else {
                    continue; // not written by the vertex shader: reads as zero
                };
                let t = ty(ctype_t(v.ctype), v.ncomp as usize);
                if !ins.contains(&format!("l{}:", v.location)) {
                    writeln!(
                        ins,
                        "  @location({}){} l{}: {t},",
                        v.location,
                        interp_attr(v.interp),
                        v.location
                    )
                    .unwrap();
                }
                let n = e.ncomp().min(v.ncomp) as usize;
                let f = e.first() as usize;
                for k in 0..n {
                    let s = if v.ncomp == 1 {
                        format!("inp.l{}", v.location)
                    } else {
                        format!("inp.l{}.{}", v.location, XYZW[k])
                    };
                    let s = if ctype_t(v.ctype) == T::U {
                        s
                    } else {
                        format!("bitcast<u32>({s})")
                    };
                    writeln!(assigns, "  v{}.{} = {s};", e.reg, XYZW[f + k]).unwrap();
                }
            }
            let mut outs = String::new();
            let mut packs = String::new();
            for e in &sh.osgn {
                if e.name.eq_ignore_ascii_case("SV_Depth") {
                    outs.push_str("  @builtin(frag_depth) depth: f32,\n");
                    packs.push_str("  out.depth = bitcast<f32>(odepth);\n");
                    continue;
                }
                if !e.name.eq_ignore_ascii_case("SV_Target") {
                    return bail(format!("pixel output {}", e.name));
                }
                let n = e.ncomp() as usize;
                let f = e.first() as u8;
                let comps: Vec<u8> = (f..f + n as u8).collect();
                let t = ctype_t(e.ctype);
                // Targets always carry four components so any render target format fits.
                let raw = format!("o{}.{}", e.reg, sw(&comps));
                let val = if t == T::U {
                    raw
                } else {
                    format!("bitcast<{}>({raw})", ty(t, n))
                };
                let full = match n {
                    4 => val,
                    1 => format!("{}({val}, 0{}, 0{}, 1{})", ty(t, 4), sfx(t), sfx(t), sfx(t)),
                    2 => format!("{}({val}, 0{}, 1{})", ty(t, 4), sfx(t), sfx(t)),
                    _ => format!("{}({val}, 1{})", ty(t, 4), sfx(t)),
                };
                writeln!(outs, "  @location({}) c{}: {},", e.index, e.index, ty(t, 4)).unwrap();
                writeln!(packs, "  out.c{} = {full};", e.index).unwrap();
                targets.push((e.index, n as u32, e.ctype));
            }
            if !ins.is_empty() {
                writeln!(ep, "struct PsIn {{\n{ins}}}").unwrap();
            }
            if outs.is_empty() {
                writeln!(
                    ep,
                    "@fragment\nfn main({}) {{",
                    if ins.is_empty() { "" } else { "inp: PsIn" }
                )
                .unwrap();
                ep.push_str(&assigns);
                ep.push_str("  shader_main();\n}\n");
            } else {
                writeln!(ep, "struct PsOut {{\n{outs}}}").unwrap();
                writeln!(
                    ep,
                    "@fragment\nfn main({}) -> PsOut {{",
                    if ins.is_empty() { "" } else { "inp: PsIn" }
                )
                .unwrap();
                ep.push_str(&assigns);
                ep.push_str("  shader_main();\n  var out: PsOut;\n");
                ep.push_str(&packs);
                ep.push_str("  return out;\n}\n");
            }
        }
        _ => unreachable!(),
    }
    let wgsl = format!("{head}\nfn shader_main() {{\n{body}}}\n\n{ep}");
    Ok(Translated {
        wgsl,
        resources,
        vertex_inputs,
        targets,
        writes_depth,
        uses_discard,
    })
}

fn sfx(t: T) -> &'static str {
    match t {
        T::F => ".0",
        T::I => "i",
        T::U => "u",
    }
}

/// Parse a shipped `.bin` (or bare DXBC).
pub fn load(bin: &[u8]) -> Result<Shader, Error> {
    let blob = dxbc::blob_from_bin(bin).map_err(|e| Error(e.0))?;
    dxbc::parse(blob).map_err(|e| Error(e.0))
}
