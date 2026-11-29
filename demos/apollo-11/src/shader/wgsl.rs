//! Shader Model 4/5 → WGSL.
//!
//! Registers stay untyped: every temp, input and output is a `vec4<f32>` holding
//! the bit pattern D3D would hold, and each instruction bitcasts to the type it
//! works in (float, int or uint), so integer and float code behave as on D3D.
//!
//! Stages map as follows:
//! - VS → `@vertex` with real vertex attributes, or `@compute` writing its output
//!   registers to a storage buffer (control points for tessellation), fetching
//!   the vertex with a per-mesh layout table.
//! - HS → `@compute`, one invocation per patch: the control-point phase once per
//!   output control point (written to a buffer for the DS), then the fork phases
//!   per instance and join phases, writing the patch constants.
//! - DS → `@vertex` over the tessellator's domain points.
//! - PS → `@fragment`; CS → `@compute`.
//!
//! Values passed between stages are linked by semantic: each (name, index) gets
//! its own location, carried compacted (its first component in `.x`).

use std::collections::BTreeMap;
use std::fmt::Write;

use super::dxbc::{Instr, Operand, Prog, Shader, SigElem, op, ot};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Vertex,
    /// VS as compute: writes `vsout` for tessellation.
    VertexToBuffer,
    Fragment,
    Hull,
    Domain,
    Compute,
}

/// One value passed from the rasterized stage to the fragment stage.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Varying {
    pub name: String,
    pub index: u32,
    /// WGSL interpolation attribute (from the fragment shader's declaration).
    pub interp: &'static str,
}

/// Layout of a control-point record: the producing VS's output registers.
#[derive(Clone, Debug, Default)]
pub struct CpLayout {
    /// (semantic, index, vs register, first component)
    pub elems: Vec<(String, u32, u32, u32)>,
    /// vec4 slots per vertex.
    pub regs: u32,
}

/// Patch constants as the HS writes them: (semantic, index, hs register, first comp).
#[derive(Clone, Debug, Default)]
pub struct PcLayout {
    pub elems: Vec<(String, u32, u32, u32)>,
    pub regs: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Link {
    pub varyings: Vec<Varying>,
    pub cp: CpLayout,
    pub pc: PcLayout,
    /// The HS's output control points (its output signature), for the DS.
    pub hcp: CpLayout,
    /// storage formats of typed UAVs (slot, WGSL format); rgba16float otherwise
    pub uav_formats: Vec<(u32, &'static str)>,
    /// HS input and output control points per patch.
    pub in_cps: u32,
    pub out_cps: u32,
}

/// What the generated module binds, for building bind groups.
#[derive(Clone, Debug, Default)]
pub struct Reflect {
    /// (slot, size in vec4s)
    pub cbuffers: Vec<(u32, u32)>,
    /// (slot, wgsl texture type, comparison)
    pub textures: Vec<(u32, &'static str)>,
    /// (slot, comparison)
    pub samplers: Vec<(u32, bool)>,
    /// (slot, stride) structured resources (read-only storage)
    pub buffers: Vec<(u32, u32)>,
    /// (slot, stride) structured UAVs
    pub uavs: Vec<(u32, u32)>,
    /// typed UAVs: (slot, WGSL storage format, resource dimension)
    pub storage_textures: Vec<(u32, &'static str, u32)>,
    /// vertex inputs: (register, semantic, index, ctype, mask)
    pub inputs: Vec<(u32, String, u32, u32, u8)>,
    /// fragment outputs: render target indices
    pub targets: Vec<u32>,
    pub writes_depth: bool,
    pub workgroup: [u32; 3],
    /// PS reads SV_RenderTargetArrayIndex: supplied as a uniform u32 at
    /// `RT_INDEX_BINDING` (the draw targets one slice at a time).
    pub rt_index: bool,
}

pub const RT_INDEX_BINDING: u32 = 126;

pub struct Output {
    pub wgsl: String,
    pub reflect: Reflect,
}

/// Bind group of each stage's resources.
pub fn group(mode: Mode) -> u32 {
    match mode {
        Mode::Fragment => 1,
        _ => 0,
    }
}
pub const CB_BASE: u32 = 0;
pub const TEX_BASE: u32 = 16;
pub const SAMP_BASE: u32 = 48;
pub const BUF_BASE: u32 = 64;
pub const UAV_BASE: u32 = 80;
/// Group 2 holds tessellation buffers.
pub const TESS_GROUP: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ty {
    F,
    I,
    U,
}

impl Ty {}

const C: [char; 4] = ['x', 'y', 'z', 'w'];

fn interp_of(mode: u32) -> &'static str {
    // D3D10_SB_INTERPOLATION_MODE
    match mode {
        1 => "@interpolate(flat)",
        2 => "@interpolate(perspective, center)",
        3 => "@interpolate(perspective, centroid)",
        4 => "@interpolate(linear, center)",
        5 => "@interpolate(linear, centroid)",
        6 => "@interpolate(perspective, sample)",
        7 => "@interpolate(linear, sample)",
        _ => "@interpolate(perspective, center)",
    }
}

fn mask_comps(m: u8) -> Vec<usize> {
    (0..4).filter(|i| m >> i & 1 != 0).collect()
}

fn lit_f(bits: u32) -> String {
    let f = f32::from_bits(bits);
    if f.is_finite()
        && (f == f.trunc() && f.abs() < 16_777_216.0)
        && !(f == 0.0 && f.is_sign_negative())
    {
        format!("{f:.1}")
    } else if !f.is_finite() {
        // Tint rejects a constant NaN or infinity: go through a function.
        format!("nf({bits:#x}u)")
    } else {
        format!("bitcast<f32>({bits:#x}u)")
    }
}

struct Ctx<'a> {
    sh: &'a Shader,
    mode: Mode,
    link: &'a Link,
    out: String,
    depth: usize,
    textures: BTreeMap<u32, (&'static str, u32)>,
    comparison_samplers: Vec<u32>,
    structured: BTreeMap<u32, u32>,
    uav_stride: BTreeMap<u32, u32>,
    /// typed UAVs: slot -> resource dimension
    uav_typed: BTreeMap<u32, u32>,
    tgsm: BTreeMap<u32, (u32, u32)>,
    indexable: BTreeMap<u32, u32>,
    icb: Vec<u32>,
    temps: u32,
    inputs: BTreeMap<u32, u8>,
    outputs: BTreeMap<u32, u8>,
    sv_inputs: BTreeMap<u32, u32>,
    ps_interp: BTreeMap<u32, u32>,
    err: Option<String>,
    switch_open: Vec<bool>,
}

impl<'a> Ctx<'a> {
    fn line(&mut self, s: &str) {
        for _ in 0..self.depth + 1 {
            self.out.push_str("  ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn fail(&mut self, s: String) {
        if self.err.is_none() {
            self.err = Some(s);
        }
    }

    /// Index expression (i32) of an operand index.
    fn index(&mut self, o: &Operand, i: usize) -> String {
        let ix = &o.idx[i];
        match &ix.rel {
            None => format!("{}", ix.imm),
            Some(r) => {
                let e = self.src(r, Ty::I);
                if ix.imm == 0 {
                    format!("({e}).x")
                } else {
                    format!("(({e}).x + {})", ix.imm as i32)
                }
            }
        }
    }

    /// Raw vec4<f32> of a register operand before swizzle.
    fn base(&mut self, o: &Operand) -> String {
        match o.ty {
            ot::TEMP => format!("r{}", o.reg()),
            ot::INPUT => {
                if o.idx.len() == 2 {
                    // vertex input of a GS-like array; HS/DS use INPUT_CONTROL_POINT
                    let a = self.index(o, 0);
                    let b = self.index(o, 1);
                    format!("cp(u32({a}), {b}u)")
                } else if o.idx[0].rel.is_some() {
                    let i = self.index(o, 0);
                    format!("vin[{i}]")
                } else {
                    format!("v{}", o.reg())
                }
            }
            ot::OUTPUT => format!("o{}", o.reg()),
            ot::INDEXABLE_TEMP => {
                let i = self.index(o, 1);
                format!("x{}[{i}]", o.reg())
            }
            ot::CONSTANT_BUFFER => {
                let i = self.index(o, 1);
                format!("cb{}.v[{i}]", o.reg())
            }
            ot::IMMEDIATE_CONSTANT_BUFFER => {
                let i = self.index(o, 0);
                format!("bitcast<vec4<f32>>(icb[{i}])")
            }
            ot::INPUT_CONTROL_POINT => {
                let a = self.index(o, 0);
                let b = self.index(o, 1);
                format!("cp(u32({a}), {b}u)")
            }
            ot::OUTPUT_CONTROL_POINT => {
                // the HS's own output control points, read by its fork phases
                let a = self.index(o, 0);
                let b = self.index(o, 1);
                format!("ocpv[u32({a}) * HCP + u32({b})]")
            }
            ot::INPUT_PATCH_CONSTANT => {
                let i = self.index(o, 0);
                format!("pc(u32({i}))")
            }
            ot::INPUT_DOMAIN_POINT => "vDomain".into(),
            ot::INPUT_PRIMITIVEID => "bitcast<vec4<f32>>(vec4<u32>(vPrim))".into(),
            ot::INPUT_FORK_INSTANCE_ID => "bitcast<vec4<f32>>(vec4<u32>(vFork))".into(),
            ot::OUTPUT_CONTROL_POINT_ID => "bitcast<vec4<f32>>(vec4<u32>(vOcp))".into(),
            ot::INPUT_THREAD_ID => "bitcast<vec4<f32>>(vec4<u32>(vThreadID, 0u))".into(),
            ot::INPUT_THREAD_GROUP_ID => "bitcast<vec4<f32>>(vec4<u32>(vGroupID, 0u))".into(),
            ot::INPUT_THREAD_ID_IN_GROUP => "bitcast<vec4<f32>>(vec4<u32>(vLocalID, 0u))".into(),
            ot::INPUT_THREAD_ID_IN_GROUP_FLATTENED => {
                "bitcast<vec4<f32>>(vec4<u32>(vLocalIndex))".into()
            }
            t => {
                self.fail(format!("source operand type {t}"));
                "vec4<f32>(0.0)".into()
            }
        }
    }

    fn swz(o: &Operand) -> String {
        if o.ncomp == 1 {
            return ".xxxx".into();
        }
        let s: String = o.swz.iter().map(|&c| C[c as usize]).collect();
        if s == "xyzw" {
            String::new()
        } else {
            format!(".{s}")
        }
    }

    /// Source operand as a vec4 of the given type, with modifiers.
    fn src(&mut self, o: &Operand, ty: Ty) -> String {
        if o.ty == ot::IMM32 {
            let v: Vec<u32> = (0..4)
                .map(|i| o.imm[if o.ncomp == 1 { 0 } else { o.swz[i] as usize }])
                .collect();
            let e = match ty {
                Ty::F => format!(
                    "vec4<f32>({})",
                    v.iter().map(|&b| lit_f(b)).collect::<Vec<_>>().join(", ")
                ),
                Ty::I => format!(
                    "vec4<i32>({})",
                    v.iter()
                        .map(|&b| format!("{}", b as i32))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Ty::U => format!(
                    "vec4<u32>({})",
                    v.iter()
                        .map(|&b| format!("{b:#x}u"))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            };
            return self.modify(e, o, ty);
        }
        let b = self.base(o);
        let e = format!("{b}{}", Self::swz(o));
        let e = match ty {
            Ty::F => e,
            Ty::I => format!("bitcast<vec4<i32>>({e})"),
            Ty::U => format!("bitcast<vec4<u32>>({e})"),
        };
        self.modify(e, o, ty)
    }

    fn modify(&mut self, mut e: String, o: &Operand, ty: Ty) -> String {
        if o.abs {
            e = format!("abs({e})");
        }
        if o.neg {
            e = match ty {
                Ty::U => format!("(vec4<u32>(0u) - {e})"),
                _ => format!("(-{e})"),
            };
        }
        e
    }

    /// Writes a typed vec4 expression to a destination operand under its mask.
    fn store(&mut self, d: &Operand, e: String, ty: Ty, sat: bool) {
        if d.ty == ot::NULL {
            return;
        }
        let mut v = match ty {
            Ty::F => e,
            _ => format!("bitcast<vec4<f32>>({e})"),
        };
        if sat {
            v = format!("clamp({v}, vec4<f32>(0.0), vec4<f32>(1.0))");
        }
        let target = match d.ty {
            ot::TEMP => format!("r{}", d.reg()),
            ot::OUTPUT => {
                if d.idx.first().is_some_and(|i| i.rel.is_some()) {
                    // indexed output (dcl_index_range): a switch over the registers
                    let i = self.index(d, 0);
                    let m = if d.ncomp == 1 { 1 } else { d.mask };
                    self.line(&format!("{{ let t = {v}; switch {i} {{ /*orel*/"));
                    for r in 0..32 {
                        let comps: Vec<String> = mask_comps(m).into_iter().map(|c| format!("o{r}.{} = t.{};", C[c], C[c])).collect();
                        self.line(&format!("  case {r}: {{ {} }}", comps.join(" ")));
                    }
                    self.line("  default: {} } }");
                    return;
                } else {
                    format!("o{}", d.reg())
                }
            }
            ot::INDEXABLE_TEMP => {
                let i = self.index(d, 1);
                format!("x{}[{i}]", d.reg())
            }
            ot::OUTPUT_DEPTH => {
                self.line(&format!("oDepth = ({v}).x;"));
                return;
            }
            t => {
                self.fail(format!("destination type {t}"));
                return;
            }
        };
        let m = if d.ncomp == 1 { 1 } else { d.mask };
        if m == 0xf {
            self.line(&format!("{target} = {v};"));
        } else {
            self.line(&format!("{{ let t = {v};"));
            for c in mask_comps(m) {
                self.line(&format!("  {target}.{} = t.{};", C[c], C[c]));
            }
            self.line("}");
        }
    }

    fn cond(&mut self, o: &Operand, nz: bool) -> String {
        let e = self.src(o, Ty::U);
        format!("(({e}).x {} 0u)", if nz { "!=" } else { "==" })
    }

    fn tex_coord(&self, slot: u32) -> (&'static str, &'static str) {
        // (wgsl type, coordinate swizzle)
        match self.textures.get(&slot).map(|t| t.1) {
            Some(5) => ("texture_3d<f32>", "xyz"),
            Some(6) => ("texture_cube<f32>", "xyz"),
            Some(8) => ("texture_2d_array<f32>", "xy"),
            _ => ("texture_2d<f32>", "xy"),
        }
    }

    fn offset_arg(&self, ins: &Instr, n: usize) -> String {
        if ins.offs == [0; 3] {
            String::new()
        } else if n == 2 {
            format!(", vec2<i32>({}, {})", ins.offs[0], ins.offs[1])
        } else {
            format!(
                ", vec3<i32>({}, {}, {})",
                ins.offs[0], ins.offs[1], ins.offs[2]
            )
        }
    }

    fn resource_swizzle(o: &Operand) -> String {
        Self::swz(o)
    }

    fn instr(&mut self, ins: &Instr) {
        let o = &ins.ops;
        let f2 = |s: &mut Self, f: &dyn Fn(String, String) -> String| {
            let a = s.src(&o[1], Ty::F);
            let b = s.src(&o[2], Ty::F);
            s.store(&o[0], f(a, b), Ty::F, ins.sat);
        };
        let f1 = |s: &mut Self, f: &dyn Fn(String) -> String| {
            let a = s.src(&o[1], Ty::F);
            s.store(&o[0], f(a), Ty::F, ins.sat);
        };
        let t2 = |s: &mut Self, ty: Ty, f: &dyn Fn(String, String) -> String| {
            let a = s.src(&o[1], ty);
            let b = s.src(&o[2], ty);
            s.store(&o[0], f(a, b), ty, false);
        };
        let cmp = |s: &mut Self, ty: Ty, opr: &str| {
            let a = s.src(&o[1], ty);
            let b = s.src(&o[2], ty);
            s.store(
                &o[0],
                format!("select(vec4<u32>(0u), vec4<u32>(0xffffffffu), {a} {opr} {b})"),
                Ty::U,
                false,
            );
        };
        match ins.op {
            op::ADD => f2(self, &|a, b| format!("({a} + {b})")),
            op::MUL => f2(self, &|a, b| format!("({a} * {b})")),
            op::DIV => f2(self, &|a, b| format!("({a} / {b})")),
            op::MIN => f2(self, &|a, b| format!("min({a}, {b})")),
            op::MAX => f2(self, &|a, b| format!("max({a}, {b})")),
            op::MAD => {
                let a = self.src(&o[1], Ty::F);
                let b = self.src(&o[2], Ty::F);
                let c = self.src(&o[3], Ty::F);
                self.store(&o[0], format!("({a} * {b} + {c})"), Ty::F, ins.sat);
            }
            op::DP2 | op::DP3 | op::DP4 => {
                let n = (ins.op - op::DP2 + 2) as usize;
                let sw = &"xyzw"[..n];
                let a = self.src(&o[1], Ty::F);
                let b = self.src(&o[2], Ty::F);
                self.store(
                    &o[0],
                    format!("vec4<f32>(dot(({a}).{sw}, ({b}).{sw}))"),
                    Ty::F,
                    ins.sat,
                );
            }
            op::MOV => f1(self, &|a| a),
            op::FRC => f1(self, &|a| format!("fract({a})")),
            op::ROUND_NE => f1(self, &|a| format!("round({a})")),
            op::ROUND_NI => f1(self, &|a| format!("floor({a})")),
            op::ROUND_PI => f1(self, &|a| format!("ceil({a})")),
            op::ROUND_Z => f1(self, &|a| format!("trunc({a})")),
            op::EXP => f1(self, &|a| format!("exp2({a})")),
            op::LOG => f1(self, &|a| format!("log2({a})")),
            op::SQRT => f1(self, &|a| format!("sqrt({a})")),
            op::RSQ => f1(self, &|a| format!("inverseSqrt({a})")),
            op::RCP => f1(self, &|a| format!("(vec4<f32>(1.0) / {a})")),
            op::DERIV_RTX | op::DERIV_RTX_COARSE => f1(self, &|a| format!("dpdxCoarse({a})")),
            op::DERIV_RTY | op::DERIV_RTY_COARSE => f1(self, &|a| format!("dpdyCoarse({a})")),
            op::DERIV_RTX_FINE => f1(self, &|a| format!("dpdxFine({a})")),
            op::DERIV_RTY_FINE => f1(self, &|a| format!("dpdyFine({a})")),
            op::SINCOS => {
                let a = self.src(&o[2], Ty::F);
                self.line(&format!("{{ let sc = {a};"));
                self.depth += 1;
                self.store(&o[0], "sin(sc)".into(), Ty::F, ins.sat);
                self.store(&o[1], "cos(sc)".into(), Ty::F, ins.sat);
                self.depth -= 1;
                self.line("}");
            }
            op::EQ => cmp(self, Ty::F, "=="),
            op::NE => cmp(self, Ty::F, "!="),
            op::LT => cmp(self, Ty::F, "<"),
            op::GE => cmp(self, Ty::F, ">="),
            op::IEQ => cmp(self, Ty::I, "=="),
            op::INE => cmp(self, Ty::I, "!="),
            op::ILT => cmp(self, Ty::I, "<"),
            op::IGE => cmp(self, Ty::I, ">="),
            op::ULT => cmp(self, Ty::U, "<"),
            op::UGE => cmp(self, Ty::U, ">="),
            op::AND => t2(self, Ty::U, &|a, b| format!("({a} & {b})")),
            op::OR => t2(self, Ty::U, &|a, b| format!("({a} | {b})")),
            op::XOR => t2(self, Ty::U, &|a, b| format!("({a} ^ {b})")),
            op::NOT => {
                let a = self.src(&o[1], Ty::U);
                self.store(&o[0], format!("(~{a})"), Ty::U, false);
            }
            op::IADD => t2(self, Ty::I, &|a, b| format!("({a} + {b})")),
            op::IMUL => {
                // imul dst_hi, dst_lo, a, b: only the low half is used here.
                let a = self.src(&o[2], Ty::I);
                let b = self.src(&o[3], Ty::I);
                if o[0].ty != ot::NULL {
                    self.fail("imul high half".into());
                }
                self.store(&o[1], format!("({a} * {b})"), Ty::I, false);
            }
            op::UMUL => {
                let a = self.src(&o[2], Ty::U);
                let b = self.src(&o[3], Ty::U);
                if o[0].ty != ot::NULL {
                    self.fail("umul high half".into());
                }
                self.store(&o[1], format!("({a} * {b})"), Ty::U, false);
            }
            op::IMAD => {
                let a = self.src(&o[1], Ty::I);
                let b = self.src(&o[2], Ty::I);
                let c = self.src(&o[3], Ty::I);
                self.store(&o[0], format!("({a} * {b} + {c})"), Ty::I, false);
            }
            op::UMAD => {
                let a = self.src(&o[1], Ty::U);
                let b = self.src(&o[2], Ty::U);
                let c = self.src(&o[3], Ty::U);
                self.store(&o[0], format!("({a} * {b} + {c})"), Ty::U, false);
            }
            op::IMAX => t2(self, Ty::I, &|a, b| format!("max({a}, {b})")),
            op::IMIN => t2(self, Ty::I, &|a, b| format!("min({a}, {b})")),
            op::UMAX => t2(self, Ty::U, &|a, b| format!("max({a}, {b})")),
            op::UMIN => t2(self, Ty::U, &|a, b| format!("min({a}, {b})")),
            op::INEG => {
                let a = self.src(&o[1], Ty::I);
                self.store(&o[0], format!("(vec4<i32>(0) - {a})"), Ty::I, false);
            }
            op::ISHL => {
                let a = self.src(&o[1], Ty::I);
                let b = self.src(&o[2], Ty::U);
                self.store(
                    &o[0],
                    format!("({a} << ({b} & vec4<u32>(31u)))"),
                    Ty::I,
                    false,
                );
            }
            op::ISHR => {
                let a = self.src(&o[1], Ty::I);
                let b = self.src(&o[2], Ty::U);
                self.store(
                    &o[0],
                    format!("({a} >> ({b} & vec4<u32>(31u)))"),
                    Ty::I,
                    false,
                );
            }
            op::USHR => {
                let a = self.src(&o[1], Ty::U);
                let b = self.src(&o[2], Ty::U);
                self.store(
                    &o[0],
                    format!("({a} >> ({b} & vec4<u32>(31u)))"),
                    Ty::U,
                    false,
                );
            }
            op::ITOF => {
                let a = self.src(&o[1], Ty::I);
                self.store(&o[0], format!("vec4<f32>({a})"), Ty::F, false);
            }
            op::UTOF => {
                let a = self.src(&o[1], Ty::U);
                self.store(&o[0], format!("vec4<f32>({a})"), Ty::F, false);
            }
            op::FTOI => {
                let a = self.src(&o[1], Ty::F);
                self.store(&o[0], format!("vec4<i32>({a})"), Ty::I, false);
            }
            op::FTOU => {
                let a = self.src(&o[1], Ty::F);
                self.store(&o[0], format!("vec4<u32>({a})"), Ty::U, false);
            }
            op::MOVC => {
                let c = self.src(&o[1], Ty::U);
                let a = self.src(&o[2], Ty::F);
                let b = self.src(&o[3], Ty::F);
                self.store(
                    &o[0],
                    format!("select({b}, {a}, {c} != vec4<u32>(0u))"),
                    Ty::F,
                    ins.sat,
                );
            }
            op::IF => {
                let c = self.cond(&o[0], ins.nz);
                self.line(&format!("if {c} {{"));
                self.depth += 1;
            }
            op::ELSE => {
                self.depth -= 1;
                self.line("} else {");
                self.depth += 1;
            }
            op::ENDIF | op::ENDLOOP => {
                self.depth = self.depth.saturating_sub(1);
                self.line("}");
            }
            op::LOOP => {
                self.line("loop {");
                self.depth += 1;
            }
            op::BREAK => self.line("break;"),
            op::CONTINUE => self.line("continue;"),
            op::BREAKC => {
                let c = self.cond(&o[0], ins.nz);
                self.line(&format!("if {c} {{ break; }}"));
            }
            op::CONTINUEC => {
                let c = self.cond(&o[0], ins.nz);
                self.line(&format!("if {c} {{ continue; }}"));
            }
            op::RET => self.line("return;"),
            op::RETC => {
                let c = self.cond(&o[0], ins.nz);
                self.line(&format!("if {c} {{ return; }}"));
            }
            op::DISCARD => {
                let c = self.cond(&o[0], ins.nz);
                self.line(&format!("if {c} {{ discard; }}"));
            }
            op::NOP | op::CUSTOMDATA => {}
            op::SAMPLE
            | op::SAMPLE_L
            | op::SAMPLE_B
            | op::SAMPLE_D
            | op::SAMPLE_C
            | op::SAMPLE_C_LZ => {
                let slot = o[2].reg();
                let samp = o[3].reg();
                let (_, sw) = self.tex_coord(slot);
                let n = sw.len();
                let coord = self.src(&o[1], Ty::F);
                let off = self.offset_arg(ins, n);
                let is_array = self.textures.get(&slot).map(|t| t.1) == Some(8);
                let cexpr = if is_array {
                    format!("({coord}).xy, i32(round(({coord}).z))")
                } else {
                    format!("({coord}).{sw}")
                };
                let e = match ins.op {
                    op::SAMPLE => format!("textureSample(t{slot}, s{samp}, {cexpr}{off})"),
                    op::SAMPLE_L => {
                        let l = self.src(&o[4], Ty::F);
                        format!("textureSampleLevel(t{slot}, s{samp}, {cexpr}, ({l}).x{off})")
                    }
                    op::SAMPLE_B => {
                        let l = self.src(&o[4], Ty::F);
                        format!("textureSampleBias(t{slot}, s{samp}, {cexpr}, ({l}).x{off})")
                    }
                    op::SAMPLE_D => {
                        let dx = self.src(&o[4], Ty::F);
                        let dy = self.src(&o[5], Ty::F);
                        format!(
                            "textureSampleGrad(t{slot}, s{samp}, {cexpr}, ({dx}).{sw}, ({dy}).{sw}{off})"
                        )
                    }
                    _ => {
                        let r = self.src(&o[4], Ty::F);
                        if !self.comparison_samplers.contains(&samp) {
                            self.comparison_samplers.push(samp);
                        }
                        if let Some(t) = self.textures.get_mut(&slot) {
                            t.0 = if t.1 == 6 {
                                "texture_depth_cube"
                            } else {
                                "texture_depth_2d"
                            };
                        }
                        let f = if ins.op == op::SAMPLE_C {
                            "textureSampleCompare"
                        } else {
                            "textureSampleCompareLevel"
                        };
                        format!("vec4<f32>({f}(t{slot}, s{samp}, {cexpr}, ({r}).x{off}))")
                    }
                };
                let rs = Self::resource_swizzle(&o[2]);
                self.store(&o[0], format!("({e}){rs}"), Ty::F, ins.sat);
            }
            op::LD => {
                let slot = o[2].reg();
                let (_, sw) = self.tex_coord(slot);
                let c = self.src(&o[1], Ty::I);
                let rs = Self::resource_swizzle(&o[2]);
                let off = if ins.offs == [0; 3] {
                    String::new()
                } else {
                    format!(
                        " + vec4<i32>({}, {}, {}, 0)",
                        ins.offs[0], ins.offs[1], ins.offs[2]
                    )
                };
                let e = format!("textureLoad(t{slot}, (({c}){off}).{sw}, ({c}).w)");
                self.store(&o[0], format!("({e}){rs}"), Ty::F, false);
            }
            op::RESINFO => {
                let slot = o[2].reg();
                let lod = self.src(&o[1], Ty::U);
                let (ty, _) = self.tex_coord(slot);
                let dims = match ty {
                    "texture_3d<f32>" => {
                        format!("vec3<u32>(textureDimensions(t{slot}, ({lod}).x))")
                    }
                    "texture_2d_array<f32>" => {
                        format!(
                            "vec3<u32>(textureDimensions(t{slot}, ({lod}).x), textureNumLayers(t{slot}))"
                        )
                    }
                    _ => format!("vec3<u32>(textureDimensions(t{slot}, ({lod}).x), 0u)"),
                };
                let u = format!("vec4<u32>({dims}, textureNumLevels(t{slot}))");
                let rs = Self::resource_swizzle(&o[2]);
                match ins.ctrl & 3 {
                    2 => self.store(&o[0], format!("({u}){rs}"), Ty::U, false),
                    1 => {
                        let f = format!("vec4<f32>({u})");
                        self.store(
                            &o[0],
                            format!("vec4<f32>(vec3<f32>(1.0) / ({f}).xyz, ({f}).w){rs}"),
                            Ty::F,
                            false,
                        )
                    }
                    _ => self.store(&o[0], format!("vec4<f32>({u}){rs}"), Ty::F, false),
                }
            }
            op::STORE_UAV_TYPED => {
                let slot = o[0].reg();
                let addr = self.src(&o[1], Ty::U);
                let v = self.src(&o[2], Ty::F);
                let c = match self.uav_typed.get(&slot).copied().unwrap_or(3) {
                    2 => format!("({addr}).x"),
                    4 | 5 => format!("vec3<i32>(({addr}).xyz)"),
                    _ => format!("vec2<i32>(({addr}).xy)"),
                };
                self.line(&format!("textureStore(u{slot}, {c}, {v});"));
            }
            op::LD_STRUCTURED => {
                let idx = self.src(&o[1], Ty::U);
                let off = self.src(&o[2], Ty::U);
                let r = &o[3];
                let (name, stride) = match r.ty {
                    ot::UAV => (
                        format!("u{}", r.reg()),
                        self.uav_stride.get(&r.reg()).copied().unwrap_or(4),
                    ),
                    ot::TGSM => (
                        format!("g{}", r.reg()),
                        self.tgsm.get(&r.reg()).map_or(4, |t| t.0),
                    ),
                    _ => (
                        format!("t{}", r.reg()),
                        self.structured.get(&r.reg()).copied().unwrap_or(4),
                    ),
                };
                let field = if r.ty == ot::TGSM { "" } else { ".d" };
                self.line(&format!(
                    "{{ let a = (({idx}).x * {stride}u + ({off}).x) / 4u; let w = vec4<u32>({name}{field}[a], {name}{field}[a + 1u], {name}{field}[a + 2u], {name}{field}[a + 3u]);"
                ));
                self.depth += 1;
                let rs = Self::swz(r);
                self.store(&o[0], format!("w{rs}"), Ty::U, false);
                self.depth -= 1;
                self.line("}");
            }
            op::STORE_STRUCTURED => {
                let d = &o[0];
                let idx = self.src(&o[1], Ty::U);
                let off = self.src(&o[2], Ty::U);
                let v = self.src(&o[3], Ty::U);
                let (name, stride, field) = match d.ty {
                    ot::TGSM => (
                        format!("g{}", d.reg()),
                        self.tgsm.get(&d.reg()).map_or(4, |t| t.0),
                        "",
                    ),
                    _ => (
                        format!("u{}", d.reg()),
                        self.uav_stride.get(&d.reg()).copied().unwrap_or(4),
                        ".d",
                    ),
                };
                self.line(&format!(
                    "{{ let a = (({idx}).x * {stride}u + ({off}).x) / 4u; let w = {v};"
                ));
                for (k, c) in mask_comps(d.mask).into_iter().enumerate() {
                    self.line(&format!("  {name}{field}[a + {k}u] = w.{};", C[c]));
                }
                self.line("}");
            }
            op::SYNC => {
                let f = ins.ctrl;
                if f & 2 != 0 {
                    self.line("workgroupBarrier();");
                }
                if f & 0xc != 0 {
                    self.line("storageBarrier();");
                }
            }
            op::UDIV => {
                // udiv quot, rem, a, b
                // both results from the original sources (a destination may alias one)
                let a = self.src(&o[2], Ty::U);
                let b = self.src(&o[3], Ty::U);
                self.line(&format!("{{ let ua = {a}; let ub = {b};"));
                self.depth += 1;
                if o[0].ty != ot::NULL {
                    self.store(&o[0], "select(ua / max(ub, vec4<u32>(1u)), vec4<u32>(0xffffffffu), ub == vec4<u32>(0u))".into(), Ty::U, false);
                }
                if o[1].ty != ot::NULL {
                    self.store(&o[1], "select(ua % max(ub, vec4<u32>(1u)), vec4<u32>(0xffffffffu), ub == vec4<u32>(0u))".into(), Ty::U, false);
                }
                self.depth -= 1;
                self.line("}");
            }
            op::UBFE | op::IBFE => {
                // D3D: width = src0 & 31, offset = src1 & 31; width 0 -> 0;
                // width + offset >= 32 -> plain shift.
                let w = self.src(&o[1], Ty::U);
                let off = self.src(&o[2], Ty::U);
                let ty = if ins.op == op::UBFE { Ty::U } else { Ty::I };
                let v = self.src(&o[3], ty);
                let f = if ins.op == op::UBFE { "u32" } else { "i32" };
                self.line(&format!("{{ let bw = {w} & vec4<u32>(31u); let bo = {off} & vec4<u32>(31u); let bv = {v};"));
                self.depth += 1;
                // WGSL clamps offset/count like D3D's ubfe/ibfe rules.
                let e = format!(
                    "vec4<{f}>(extractBits(bv.x, bo.x, bw.x), extractBits(bv.y, bo.y, bw.y), extractBits(bv.z, bo.z, bw.z), extractBits(bv.w, bo.w, bw.w))"
                );
                self.store(&o[0], e, ty, false);
                self.depth -= 1;
                self.line("}");
            }
            op::BFI => {
                let w = self.src(&o[1], Ty::U);
                let off = self.src(&o[2], Ty::U);
                let ins_ = self.src(&o[3], Ty::U);
                let base = self.src(&o[4], Ty::U);
                self.line(&format!("{{ let fw = {w} & vec4<u32>(31u); let fo = {off} & vec4<u32>(31u); let fi = {ins_}; let fb = {base};"));
                self.depth += 1;
                self.store(&o[0], "vec4<u32>(insertBits(fb.x, fi.x, fo.x, fw.x), insertBits(fb.y, fi.y, fo.y, fw.y), insertBits(fb.z, fi.z, fo.z, fw.z), insertBits(fb.w, fi.w, fo.w, fw.w))".into(), Ty::U, false);
                self.depth -= 1;
                self.line("}");
            }
            op::BFREV => {
                let a = self.src(&o[1], Ty::U);
                self.store(&o[0], format!("reverseBits({a})"), Ty::U, false);
            }
            op::COUNTBITS => {
                let a = self.src(&o[1], Ty::U);
                self.store(&o[0], format!("countOneBits({a})"), Ty::U, false);
            }
            op::FIRSTBIT_LO => {
                let a = self.src(&o[1], Ty::U);
                self.store(&o[0], format!("firstTrailingBit({a})"), Ty::U, false);
            }
            op::FIRSTBIT_HI => {
                // D3D counts from the MSB: 31 - firstLeadingBit, ~0 if none.
                let a = self.src(&o[1], Ty::U);
                self.store(&o[0], format!("select(vec4<u32>(31u) - firstLeadingBit({a}), vec4<u32>(0xffffffffu), {a} == vec4<u32>(0u))"), Ty::U, false);
            }
            op::FIRSTBIT_SHI => {
                let a = self.src(&o[1], Ty::I);
                self.store(&o[0], format!("select(vec4<u32>(31u) - firstLeadingBit({a}), vec4<u32>(0xffffffffu), ({a} == vec4<i32>(0)) | ({a} == vec4<i32>(-1)))"), Ty::U, false);
            }
            op::F32TOF16 => {
                let a = self.src(&o[1], Ty::F);
                self.store(&o[0], format!("vec4<u32>(pack2x16float(vec2<f32>(({a}).x, 0.0)), pack2x16float(vec2<f32>(({a}).y, 0.0)), pack2x16float(vec2<f32>(({a}).z, 0.0)), pack2x16float(vec2<f32>(({a}).w, 0.0)))"), Ty::U, false);
            }
            op::F16TOF32 => {
                let a = self.src(&o[1], Ty::U);
                self.store(&o[0], format!("vec4<f32>(unpack2x16float(({a}).x & 0xffffu).x, unpack2x16float(({a}).y & 0xffffu).x, unpack2x16float(({a}).z & 0xffffu).x, unpack2x16float(({a}).w & 0xffffu).x)"), Ty::F, false);
            }
            op::SWITCH => {
                let a = self.src(&o[0], Ty::I);
                self.line(&format!("switch ({a}).x {{"));
                self.depth += 1;
                self.switch_open.push(false);
            }
            op::CASE_ | op::DEFAULT => {
                let label = if ins.op == op::DEFAULT {
                    "default".to_string()
                } else {
                    format!("{}i", o[0].imm[0] as i32)
                };
                // Consecutive labels with no statements between them share a body.
                if self.switch_open.last().copied() == Some(true) {
                    let trimmed = self.out.trim_end_matches('\n');
                    let last_start = trimmed.rfind('\n').map_or(0, |i| i + 1);
                    let last = trimmed[last_start..].trim().to_string();
                    if last.starts_with("case ") && last.ends_with(": {") {
                        let head = last.trim_end_matches(": {").to_string();
                        self.out.truncate(last_start);
                        self.depth -= 1;
                        self.line(&format!("{head}, {label}: {{"));
                        self.depth += 1;
                        return;
                    }
                    self.depth -= 1;
                    self.line("}");
                }
                let label = if ins.op == op::DEFAULT {
                    label
                } else {
                    format!("case {label}")
                };
                let label = if label == "default" {
                    "case default".to_string()
                } else {
                    label
                };
                self.line(&format!("{label}: {{"));
                self.depth += 1;
                if let Some(l) = self.switch_open.last_mut() {
                    *l = true;
                }
            }
            op::ENDSWITCH_ => {
                if let Some(open) = self.switch_open.pop() {
                    if open {
                        self.depth -= 1;
                        self.line("}");
                    }
                }
                self.depth = self.depth.saturating_sub(1);
                self.line("}");
            }
            op::GATHER4 | op::GATHER4_C => {
                let slot = o[2].reg();
                let samp = o[3].reg();
                let (_, sw) = self.tex_coord(slot);
                let coord = self.src(&o[1], Ty::F);
                let off = self.offset_arg(ins, sw.len());
                let comp = Self::resource_swizzle(&o[3]);
                let ch = match comp.chars().nth(1) {
                    Some('y') => 1,
                    Some('z') => 2,
                    Some('w') => 3,
                    _ => 0,
                };
                let e = if ins.op == op::GATHER4 {
                    let depth = self
                        .textures
                        .get(&slot)
                        .is_some_and(|t| t.0.starts_with("texture_depth"));
                    if depth {
                        format!("textureGather(t{slot}, s{samp}, ({coord}).{sw}{off})")
                    } else {
                        format!("textureGather({ch}, t{slot}, s{samp}, ({coord}).{sw}{off})")
                    }
                } else {
                    let r = self.src(&o[4], Ty::F);
                    if !self.comparison_samplers.contains(&samp) {
                        self.comparison_samplers.push(samp);
                    }
                    if let Some(t) = self.textures.get_mut(&slot) {
                        t.0 = "texture_depth_2d";
                    }
                    format!("textureGatherCompare(t{slot}, s{samp}, ({coord}).{sw}, ({r}).x{off})")
                };
                let rs = Self::resource_swizzle(&o[2]);
                self.store(&o[0], format!("({e}){rs}"), Ty::F, false);
            }
            x => self.fail(format!("opcode {x}")),
        }
    }
}

fn sig_find(sig: &[SigElem], reg: u32, comp: usize) -> Option<&SigElem> {
    sig.iter().find(|e| e.reg == reg && e.mask >> comp & 1 != 0)
}

/// System-value names → (D3D_NAME) for signatures.
fn is_position(e: &SigElem) -> bool {
    e.sv == 1 || e.name.eq_ignore_ascii_case("SV_Position")
}

/// Semantic key used for linking.
fn key(e: &SigElem) -> (String, u32) {
    (e.name.to_ascii_uppercase(), e.index)
}

/// Varyings a fragment shader reads (non-system values), with interpolation.
pub fn fragment_varyings(ps: &Shader) -> Vec<Varying> {
    let mut interp = BTreeMap::new();
    for i in &ps.ins {
        if i.op == op::DCL_INPUT_PS {
            interp.insert(i.ops[0].reg(), i.ctrl & 0xf);
        }
    }
    let mut v: Vec<Varying> = ps
        .isgn
        .iter()
        .filter(|e| e.sv == 0)
        .filter(|e| interp.contains_key(&e.reg))
        .map(|e| Varying {
            name: e.name.to_ascii_uppercase(),
            index: e.index,
            interp: interp_of(interp[&e.reg]),
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// The control-point layout produced by a VS (its output registers).
pub fn cp_layout(vs: &Shader) -> CpLayout {
    let regs = vs.osgn.iter().map(|e| e.reg + 1).max().unwrap_or(0);
    let elems = vs
        .osgn
        .iter()
        .map(|e| {
            (
                e.name.to_ascii_uppercase(),
                e.index,
                e.reg,
                e.mask.trailing_zeros(),
            )
        })
        .collect();
    CpLayout { elems, regs }
}

/// Input and output control points per patch a HS declares.
pub fn hs_counts(hs: &Shader) -> (u32, u32) {
    let get = |opc| hs.ins.iter().find(|i| i.op == opc).map_or(3, |i| i.ctrl & 0x3f);
    (get(op::DCL_INPUT_CONTROL_POINT_COUNT), get(op::DCL_OUTPUT_CONTROL_POINT_COUNT))
}

pub fn pc_layout(hs: &Shader) -> PcLayout {
    let regs = hs.pcsg.iter().map(|e| e.reg + 1).max().unwrap_or(0);
    let elems = hs
        .pcsg
        .iter()
        .map(|e| {
            (
                e.name.to_ascii_uppercase(),
                e.index,
                e.reg,
                e.mask.trailing_zeros(),
            )
        })
        .collect();
    PcLayout { elems, regs }
}

/// WGSL texture type for a resource dimension (D3D10_SB_RESOURCE_DIMENSION).
fn tex_type(dim: u32) -> &'static str {
    match dim {
        5 => "texture_3d<f32>",
        6 => "texture_cube<f32>",
        8 => "texture_2d_array<f32>",
        _ => "texture_2d<f32>",
    }
}

pub fn translate(sh: &Shader, mode: Mode, link: &Link) -> Result<Output, String> {
    let mut cx = Ctx {
        sh,
        mode,
        link,
        out: String::new(),
        depth: 0,
        textures: BTreeMap::new(),
        comparison_samplers: Vec::new(),
        structured: BTreeMap::new(),
        uav_stride: BTreeMap::new(),
        uav_typed: BTreeMap::new(),
        tgsm: BTreeMap::new(),
        indexable: BTreeMap::new(),
        icb: Vec::new(),
        temps: 0,
        inputs: BTreeMap::new(),
        outputs: BTreeMap::new(),
        sv_inputs: BTreeMap::new(),
        ps_interp: BTreeMap::new(),
        err: None,
        switch_open: Vec::new(),
    };
    let mut rf = Reflect::default();
    let mut cbs = BTreeMap::new();
    let mut samplers = Vec::new();
    // Hull shader phases: (kind 0 control point / 1 fork / 2 join, instances, body).
    let mut phases: Vec<(u32, u32, Vec<Instr>)> = Vec::new();
    let mut body = Vec::new();
    for ins in &sh.ins {
        match ins.op {
            op::DCL_TEMPS => {
                cx.temps = cx.temps.max(ins.extra.first().copied().unwrap_or(0))
            }
            op::DCL_INDEXABLE_TEMP => {
                if let [r, n, _] = ins.extra[..] {
                    cx.indexable.insert(r, n);
                }
            }
            op::DCL_CONSTANT_BUFFER => {
                let o = &ins.ops[0];
                cbs.insert(o.reg(), o.idx.get(1).map_or(1, |i| i.imm));
            }
            op::DCL_SAMPLER => samplers.push(ins.ops[0].reg()),
            op::DCL_RESOURCE => {
                cx.textures.insert(
                    ins.ops[0].reg(),
                    (tex_type(ins.ctrl & 0x1f), ins.ctrl & 0x1f),
                );
            }
            op::DCL_RESOURCE_STRUCTURED => {
                cx.structured
                    .insert(ins.ops[0].reg(), ins.extra.first().copied().unwrap_or(4));
            }
            op::DCL_UAV_STRUCTURED => {
                cx.uav_stride
                    .insert(ins.ops[0].reg(), ins.extra.first().copied().unwrap_or(4));
            }
            op::DCL_UAV_TYPED => {
                cx.uav_typed.insert(ins.ops[0].reg(), ins.ctrl & 0x1f);
            }
            op::DCL_TGSM_STRUCTURED => {
                cx.tgsm
                    .insert(ins.ops[0].reg(), (ins.extra[0], ins.extra[1]));
            }
            op::DCL_THREAD_GROUP => rf.workgroup = [ins.extra[0], ins.extra[1], ins.extra[2]],
            op::DCL_INPUT
            | op::DCL_INPUT_PS
            | op::DCL_INPUT_SGV
            | op::DCL_INPUT_SIV
            | op::DCL_INPUT_PS_SGV
            | op::DCL_INPUT_PS_SIV => {
                let o = &ins.ops[0];
                if o.ty == ot::INPUT && o.idx.len() == 1 {
                    *cx.inputs.entry(o.reg()).or_insert(0) |= o.mask;
                    if matches!(
                        ins.op,
                        op::DCL_INPUT_SGV
                            | op::DCL_INPUT_SIV
                            | op::DCL_INPUT_PS_SGV
                            | op::DCL_INPUT_PS_SIV
                    ) {
                        cx.sv_inputs
                            .insert(o.reg(), ins.extra.first().copied().unwrap_or(0));
                    }
                    if matches!(
                        ins.op,
                        op::DCL_INPUT_PS | op::DCL_INPUT_PS_SIV | op::DCL_INPUT_PS_SGV
                    ) {
                        cx.ps_interp.insert(o.reg(), ins.ctrl & 0xf);
                    }
                }
            }
            op::DCL_OUTPUT | op::DCL_OUTPUT_SGV | op::DCL_OUTPUT_SIV => {
                let o = &ins.ops[0];
                if o.ty == ot::OUTPUT {
                    *cx.outputs.entry(o.reg()).or_insert(0) |= o.mask;
                } else if o.ty == ot::OUTPUT_DEPTH {
                    rf.writes_depth = true;
                }
            }
            op::HS_CONTROL_POINT_PHASE | op::HS_FORK_PHASE | op::HS_JOIN_PHASE => {
                if let Some(ph) = phases.last_mut() {
                    ph.2 = std::mem::take(&mut body);
                }
                let kind = match ins.op {
                    op::HS_CONTROL_POINT_PHASE => 0,
                    op::HS_FORK_PHASE => 1,
                    _ => 2,
                };
                phases.push((kind, 1, Vec::new()));
            }
            op::DCL_HS_FORK_PHASE_INSTANCE_COUNT | op::DCL_HS_JOIN_PHASE_INSTANCE_COUNT => {
                if let Some(ph) = phases.last_mut() {
                    ph.1 = ins.extra.first().copied().unwrap_or(1);
                }
            }
            op::CUSTOMDATA if !ins.icb.is_empty() => cx.icb = ins.icb.clone(),
            o if o < op::DCL_RESOURCE
                || (o > op::DCL_GLOBAL_FLAGS
                    && !(op::HS_DECLS..=op::HS_JOIN_PHASE).contains(&o)
                    && !(op::DCL_INPUT_CONTROL_POINT_COUNT..=op::DCL_RESOURCE_STRUCTURED)
                        .contains(&o)
                    && !(143..=146).contains(&o)) =>
            {
                body.push(ins.clone())
            }
            _ => {}
        }
    }
    if let Some(ph) = phases.last_mut() {
        ph.2 = std::mem::take(&mut body);
    }
    if sh.prog == Prog::Hs && !phases.iter().any(|p| p.0 == 1) {
        return Err("hull shader without fork phase".into());
    }

    // Body (or one function per hull shader phase).
    let mut phase_code = Vec::new();
    for ph in &phases {
        for ins in &ph.2 {
            cx.instr(ins);
        }
        phase_code.push(std::mem::take(&mut cx.out));
    }
    for ins in &body {
        cx.instr(ins);
    }
    if let Some(e) = cx.err.take() {
        return Err(e);
    }
    let mut code = std::mem::take(&mut cx.out);
    if let (Ok(filter), Ok(expr)) = (
        std::env::var("STONE_GIANT_PSTEST"),
        std::env::var("STONE_GIANT_PSEXPR"),
    ) && mode == Mode::Fragment
        && sh.rdef.cbs.iter().any(|c| c.name == filter)
    {
        code = code.replace("return;", &format!("o0 = {expr}; return;"));
    }

    let g = group(mode);
    let mut w = String::new();
    w.push_str("diagnostic(off, derivative_uniformity);\n\n");
    for (&slot, &size) in &cbs {
        let n = size.max(1);
        writeln!(w, "struct Cb{slot} {{ v: array<vec4<f32>, {n}> }}").unwrap();
        writeln!(
            w,
            "@group({g}) @binding({}) var<uniform> cb{slot}: Cb{slot};",
            CB_BASE + slot
        )
        .unwrap();
        rf.cbuffers.push((slot, n));
    }
    for (&slot, &(ty, _)) in &cx.textures {
        writeln!(
            w,
            "@group({g}) @binding({}) var t{slot}: {ty};",
            TEX_BASE + slot
        )
        .unwrap();
        rf.textures.push((slot, ty));
    }
    for &s in &samplers {
        let cmp = cx.comparison_samplers.contains(&s);
        let ty = if cmp { "sampler_comparison" } else { "sampler" };
        writeln!(w, "@group({g}) @binding({}) var s{s}: {ty};", SAMP_BASE + s).unwrap();
        rf.samplers.push((s, cmp));
    }
    for (&slot, &stride) in &cx.structured {
        writeln!(w, "struct Buf{slot} {{ d: array<u32> }}").unwrap();
        writeln!(
            w,
            "@group({g}) @binding({}) var<storage, read> t{slot}: Buf{slot};",
            BUF_BASE + slot
        )
        .unwrap();
        rf.buffers.push((slot, stride));
    }
    for (&slot, &stride) in &cx.uav_stride {
        writeln!(w, "struct Uav{slot} {{ d: array<u32> }}").unwrap();
        writeln!(
            w,
            "@group({g}) @binding({}) var<storage, read_write> u{slot}: Uav{slot};",
            UAV_BASE + slot
        )
        .unwrap();
        rf.uavs.push((slot, stride));
    }
    for (&slot, &dim) in &cx.uav_typed {
        let fmt = link.uav_formats.iter().find(|f| f.0 == slot).map_or("rgba16float", |f| f.1);
        let ty = match dim {
            2 => "texture_storage_1d",
            4 => "texture_storage_2d_array",
            5 => "texture_storage_3d",
            _ => "texture_storage_2d",
        };
        writeln!(w, "@group({g}) @binding({}) var u{slot}: {ty}<{fmt}, write>;", UAV_BASE + slot).unwrap();
        rf.storage_textures.push((slot, fmt, dim));
    }
    for (&slot, &(stride, count)) in &cx.tgsm {
        writeln!(
            w,
            "var<workgroup> g{slot}: array<u32, {}>;",
            (stride * count / 4).max(1)
        )
        .unwrap();
    }
    if !cx.icb.is_empty() {
        let n = cx.icb.len() / 4;
        let vals: Vec<String> = cx
            .icb
            .chunks(4)
            .map(|c| {
                format!(
                    "vec4<u32>({:#x}u, {:#x}u, {:#x}u, {:#x}u)",
                    c[0], c[1], c[2], c[3]
                )
            })
            .collect();
        writeln!(w, "const icb = array<vec4<u32>, {n}>({});", vals.join(", ")).unwrap();
    }
    let max_in = cx.inputs.keys().max().map_or(0, |m| m + 1);
    let rel_out = code.contains("/*orel*/") || phase_code.iter().any(|c| c.contains("/*orel*/"));
    let max_out = cx.outputs.keys().max().map_or(0, |m| m + 1).max(if rel_out { 32 } else { 0 }).max(
        sh.osgn
            .iter()
            .filter(|e| !e.name.eq_ignore_ascii_case("SV_DEPTH"))
            .map(|e| e.reg + 1)
            .max()
            .unwrap_or(0),
    );
    for r in 0..max_in {
        writeln!(w, "var<private> v{r}: vec4<f32>;").unwrap();
    }
    for r in 0..max_out {
        writeln!(w, "var<private> o{r}: vec4<f32>;").unwrap();
    }
    if rf.writes_depth {
        w.push_str("var<private> oDepth: f32;\n");
    }
    w.push_str("var<private> vDomain: vec4<f32>;\nvar<private> vPrim: u32;\n");
    w.push_str("fn nf(b: u32) -> f32 { return bitcast<f32>(b); }\n");
    w.push_str("var<private> vThreadID: vec3<u32>;\nvar<private> vGroupID: vec3<u32>;\nvar<private> vLocalID: vec3<u32>;\nvar<private> vLocalIndex: u32;\n");
    if body.iter().any(|i| {
        i.ops
            .iter()
            .any(|o| o.ty == ot::INPUT && o.idx.first().is_some_and(|x| x.rel.is_some()))
    }) {
        return Err("relative input indexing".into());
    }

    // Tessellation plumbing.
    let tg = TESS_GROUP;
    match mode {
        Mode::Hull | Mode::Domain => {
            let cp = &link.cp;
            let stride = cp.regs.max(1);
            w.push_str("struct Words { d: array<u32> }\nstruct Vec4s { d: array<vec4<f32>> }\n");
            writeln!(
                w,
                "@group({tg}) @binding(0) var<storage, read> vsout: Vec4s;"
            )
            .unwrap();
            writeln!(
                w,
                "@group({tg}) @binding(1) var<storage, read> patch_index: Words;"
            )
            .unwrap();
            w.push_str("var<private> patch_id: u32;\nvar<private> patch_base: u32;\n");
            let hcp = link.hcp.regs.max(1);
            let out_cps = link.out_cps.max(1);
            // HS output control points: written by the HS, read by the DS.
            let hs_cp = link.hcp.regs > 0;
            if hs_cp {
                let acc = if mode == Mode::Hull { "read_write" } else { "read" };
                writeln!(w, "@group({tg}) @binding(4) var<storage, {acc}> hs_cp: Vec4s;").unwrap();
                writeln!(w, "const HCP: u32 = {hcp}u;\nconst OUT_CPS: u32 = {out_cps}u;").unwrap();
            }
            if mode == Mode::Hull {
                writeln!(w, "var<private> vFork: u32;\nvar<private> vOcp: u32;\nvar<private> ocpv: array<vec4<f32>, {}>;", out_cps * hcp).unwrap();
            }
            // cp(i, reg): this stage's input control-point register: for the HS
            // the VS outputs, for the DS the HS's output control points.
            let from_hs = mode == Mode::Domain && hs_cp;
            if from_hs {
                w.push_str("fn cp(i: u32, reg: u32) -> vec4<f32> {\n  let base = (pc_local * OUT_CPS + i) * HCP;\n  var r = vec4<f32>(0.0);\n");
            } else {
                let rebase = if mode == Mode::Hull { " - hs.vfirst" } else { "" };
                writeln!(w, "fn cp(i: u32, reg: u32) -> vec4<f32> {{\n  let vtx = patch_index.d[patch_base + i]{rebase};\n  var r = vec4<f32>(0.0);").unwrap();
            }
            let src_layout = if from_hs { &link.hcp } else { cp };
            let sig = &sh.isgn;
            let mut regs: BTreeMap<u32, Vec<(usize, u32, u32)>> = BTreeMap::new();
            for e in sig {
                let k = key(e);
                if let Some(src) = src_layout.elems.iter().find(|s| s.0 == k.0 && s.1 == k.1) {
                    for (n, c) in mask_comps(e.mask).into_iter().enumerate() {
                        regs.entry(e.reg)
                            .or_default()
                            .push((c, src.2, src.3 + n as u32));
                    }
                }
            }
            w.push_str("  switch reg {\n");
            for (reg, comps) in &regs {
                write!(w, "    case {reg}u: {{").unwrap();
                for (c, sreg, sc) in comps {
                    if from_hs {
                        write!(w, " r.{} = hs_cp.d[base + {sreg}u].{};", C[*c], C[*sc as usize]).unwrap();
                    } else {
                        write!(
                            w,
                            " r.{} = vsout.d[vtx * {stride}u + {sreg}u].{};",
                            C[*c], C[*sc as usize]
                        )
                        .unwrap();
                    }
                }
                w.push_str(" }\n");
            }
            w.push_str("    default: {}\n  }\n  return r;\n}\n");
            if mode == Mode::Hull {
                let pcs = link.pc.regs.max(1);
                writeln!(
                    w,
                    "@group({tg}) @binding(2) var<storage, read_write> patch_out: Vec4s;"
                )
                .unwrap();
                writeln!(
                    w,
                    "struct HsParams {{ patches: u32, first: u32, vfirst: u32, pad1: u32 }}"
                )
                .unwrap();
                writeln!(w, "@group({tg}) @binding(3) var<uniform> hs: HsParams;").unwrap();
                writeln!(w, "const PC_REGS: u32 = {pcs}u;").unwrap();
            } else {
                let pcs = link.pc.regs.max(1);
                writeln!(
                    w,
                    "@group({tg}) @binding(2) var<storage, read> patch_in: Vec4s;"
                )
                .unwrap();
                writeln!(w, "struct Domain {{ pid: u32, u: f32, v: f32, pad: u32 }}").unwrap();
                writeln!(w, "struct Domains {{ d: array<Domain> }}").unwrap();
                writeln!(
                    w,
                    "@group({tg}) @binding(3) var<storage, read> domain: Domains;"
                )
                .unwrap();
                writeln!(w, "const PC_REGS: u32 = {pcs}u;").unwrap();
                // pc(reg): this DS's patch-constant register, from the HS outputs.
                w.push_str("var<private> pc_local: u32;\nfn pc(reg: u32) -> vec4<f32> {\n  var r = vec4<f32>(0.0);\n  switch reg {\n");
                let mut regs: BTreeMap<u32, Vec<(usize, u32, u32)>> = BTreeMap::new();
                for e in &sh.pcsg {
                    let k = key(e);
                    if let Some(src) = link.pc.elems.iter().find(|s| s.0 == k.0 && s.1 == k.1) {
                        for (n, c) in mask_comps(e.mask).into_iter().enumerate() {
                            regs.entry(e.reg)
                                .or_default()
                                .push((c, src.2, src.3 + n as u32));
                        }
                    }
                }
                for (reg, comps) in &regs {
                    write!(w, "    case {reg}u: {{").unwrap();
                    for (c, sreg, sc) in comps {
                        write!(
                            w,
                            " r.{} = patch_in.d[pc_local * PC_REGS + {sreg}u].{};",
                            C[*c], C[*sc as usize]
                        )
                        .unwrap();
                    }
                    w.push_str(" }\n");
                }
                w.push_str("    default: {}\n  }\n  return r;\n}\n");
            }
        }
        Mode::VertexToBuffer => {
            w.push_str("struct Words { d: array<u32> }\nstruct Vec4s { d: array<vec4<f32>> }\n");
            writeln!(
                w,
                "@group({tg}) @binding(0) var<storage, read_write> vsout: Vec4s;"
            )
            .unwrap();
            writeln!(
                w,
                "@group({tg}) @binding(1) var<storage, read> vertices: Words;"
            )
            .unwrap();
            // Fetch table: per input register (byte offset, format, present, pad).
            writeln!(w, "struct Fetch {{ stride: u32, count: u32, out_regs: u32, pad: u32, regs: array<vec4<u32>, 16> }}").unwrap();
            writeln!(w, "@group({tg}) @binding(2) var<uniform> fetch: Fetch;").unwrap();
            w.push_str(FETCH_FN);
        }
        _ => {}
    }

    // Body function(s).
    let mut fns = vec![("body".to_string(), code)];
    if !phase_code.is_empty() {
        fns = phase_code.into_iter().enumerate().map(|(k, c)| (format!("phase{k}"), c)).collect();
    }
    for (name, code) in &fns {
        writeln!(w, "\nfn {name}() {{").unwrap();
        for r in 0..cx.temps {
            writeln!(w, "  var r{r}: vec4<f32>;").unwrap();
        }
        for (r, n) in &cx.indexable {
            writeln!(w, "  var x{r}: array<vec4<f32>, {n}>;").unwrap();
        }
        w.push_str(code);
        w.push_str("}\n");
    }
    w.push('\n');

    // Entry point.
    match mode {
        Mode::Vertex | Mode::Domain => {
            let outs = &sh.osgn;
            w.push_str("struct VOut {\n");
            let mut has_pos = false;
            for e in outs {
                if is_position(e) {
                    if !has_pos {
                        w.push_str("  @builtin(position) pos: vec4<f32>,\n");
                    }
                    has_pos = true;
                }
            }
            for (l, v) in link.varyings.iter().enumerate() {
                writeln!(w, "  @location({l}) {} l{l}: vec4<f32>,", v.interp).unwrap();
            }
            if !has_pos {
                w.push_str("  @builtin(position) pos: vec4<f32>,\n");
            }
            w.push_str("}\n");
            if mode == Mode::Vertex {
                w.push_str("struct VIn {\n");
                for (&reg, &mask) in &cx.inputs {
                    if cx.sv_inputs.contains_key(&reg) {
                        continue;
                    }
                    let e = sig_find(&sh.isgn, reg, mask.trailing_zeros() as usize);
                    let ct = e.map_or(3, |e| e.ctype);
                    let ty = match ct {
                        1 => "vec4<u32>",
                        2 => "vec4<i32>",
                        _ => "vec4<f32>",
                    };
                    writeln!(w, "  @location({reg}) a{reg}: {ty},").unwrap();
                    if let Some(e) = e {
                        rf.inputs
                            .push((reg, e.name.to_ascii_uppercase(), e.index, ct, mask));
                    }
                }
                w.push_str(
                    "  @builtin(vertex_index) vid: u32,\n  @builtin(instance_index) iid: u32,\n}\n",
                );
                w.push_str("@vertex\nfn main(i: VIn) -> VOut {\n");
                for &reg in cx.inputs.keys() {
                    if let Some(&sv) = cx.sv_inputs.get(&reg) {
                        let v = if sv == 6 { "i.vid" } else { "i.iid" };
                        writeln!(w, "  v{reg} = bitcast<vec4<f32>>(vec4<u32>({v}));").unwrap();
                    } else {
                        let e = sig_find(&sh.isgn, reg, 0).map_or(3, |e| e.ctype);
                        if e == 3 {
                            writeln!(w, "  v{reg} = i.a{reg};").unwrap();
                        } else {
                            writeln!(w, "  v{reg} = bitcast<vec4<f32>>(i.a{reg});").unwrap();
                        }
                    }
                }
            } else {
                w.push_str("@vertex\nfn main(@builtin(vertex_index) vid: u32) -> VOut {\n");
                w.push_str("  let dp = domain.d[vid];\n  patch_id = dp.pid;\n  pc_local = dp.pad;\n  patch_base = dp.pid * 3u;\n");
                w.push_str("  vDomain = vec4<f32>(dp.u, dp.v, 1.0 - dp.u - dp.v, 0.0);\n  vPrim = dp.pid;\n");
            }
            w.push_str("  body();\n  var out: VOut;\n");
            let mut wrote_pos = false;
            for e in outs {
                if is_position(e) && !wrote_pos {
                    writeln!(w, "  out.pos = o{};", e.reg).unwrap();
                    wrote_pos = true;
                }
            }
            for (l, v) in link.varyings.iter().enumerate() {
                if let Some(e) = outs
                    .iter()
                    .find(|e| e.sv == 0 && key(e) == (v.name.clone(), v.index))
                {
                    let comps = mask_comps(e.mask);
                    let mut parts: Vec<String> = comps
                        .iter()
                        .map(|&c| format!("o{}.{}", e.reg, C[c]))
                        .collect();
                    while parts.len() < 4 {
                        parts.push("0.0".into());
                    }
                    writeln!(w, "  out.l{l} = vec4<f32>({});", parts.join(", ")).unwrap();
                } else {
                    writeln!(w, "  out.l{l} = vec4<f32>(0.0);").unwrap();
                }
            }
            w.push_str("  return out;\n}\n");
        }
        Mode::VertexToBuffer => {
            let stride = link.cp.regs.max(1);
            w.push_str("@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) gid: vec3<u32>) {\n");
            // the vertices a section's patches read: fetch.pad is the first
            w.push_str("  if gid.x >= fetch.count { return; }\n  let vtx = gid.x + fetch.pad;\n");
            for &reg in cx.inputs.keys() {
                if let Some(&sv) = cx.sv_inputs.get(&reg) {
                    let v = if sv == 6 { "vtx" } else { "0u" };
                    writeln!(w, "  v{reg} = bitcast<vec4<f32>>(vec4<u32>({v}));").unwrap();
                } else {
                    writeln!(w, "  v{reg} = fetch_attr(vtx, {reg}u);").unwrap();
                    if let Some(e) = sig_find(&sh.isgn, reg, 0) {
                        rf.inputs.push((
                            reg,
                            e.name.to_ascii_uppercase(),
                            e.index,
                            e.ctype,
                            cx.inputs[&reg],
                        ));
                    }
                }
            }
            w.push_str("  body();\n");
            for r in 0..max_out {
                writeln!(w, "  vsout.d[gid.x * {stride}u + {r}u] = o{r};").unwrap();
            }
            w.push_str("}\n");
        }
        Mode::Hull => {
            w.push_str("@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) gid: vec3<u32>) {\n");
            let in_cps = link.in_cps.max(1);
            writeln!(w, "  if gid.x >= hs.patches {{ return; }}\n  patch_id = hs.first + gid.x;\n  patch_base = patch_id * {in_cps}u;\n  vPrim = patch_id;").unwrap();
            let zero = |w: &mut String| {
                for r in 0..max_out {
                    writeln!(w, "  o{r} = vec4<f32>(0.0);").unwrap();
                }
            };
            let hcp = link.hcp.regs;
            for (k, ph) in phases.iter().enumerate() {
                match ph.0 {
                    0 => {
                        writeln!(w, "  for (var j = 0u; j < OUT_CPS; j++) {{\n    vOcp = j;").unwrap();
                        zero(&mut w);
                        writeln!(w, "    phase{k}();").unwrap();
                        for r in 0..hcp.min(max_out) {
                            writeln!(w, "    ocpv[j * HCP + {r}u] = o{r};\n    hs_cp.d[(gid.x * OUT_CPS + j) * HCP + {r}u] = o{r};").unwrap();
                        }
                        w.push_str("  }\n");
                        zero(&mut w);
                    }
                    _ => {
                        writeln!(w, "  for (var f = 0u; f < {}u; f++) {{ vFork = f; phase{k}(); }}", ph.1.max(1)).unwrap();
                    }
                }
            }
            for r in 0..link.pc.regs {
                if r < max_out {
                    writeln!(w, "  patch_out.d[gid.x * PC_REGS + {r}u] = o{r};").unwrap();
                }
            }
            w.push_str("}\n");
        }
        Mode::Fragment => {
            w.push_str("struct FIn {\n");
            let mut pos_reg = None;
            let mut face_reg = None;
            let mut rt_reg = None;
            for &reg in cx.inputs.keys() {
                if let Some(&sv) = cx.sv_inputs.get(&reg) {
                    match sv {
                        1 => pos_reg = Some(reg),
                        9 => face_reg = Some(reg),
                        4 => rt_reg = Some(reg),
                        x => return Err(format!("fragment system value {x}")),
                    }
                }
            }
            // Always declared: the input struct must not be empty.
            let _ = pos_reg;
            w.push_str("  @builtin(position) pos: vec4<f32>,\n");
            if face_reg.is_some() {
                w.push_str("  @builtin(front_facing) face: bool,\n");
            }
            for (l, v) in link.varyings.iter().enumerate() {
                writeln!(w, "  @location({l}) {} l{l}: vec4<f32>,", v.interp).unwrap();
            }
            w.push_str("}\nstruct FOut {\n");
            for e in &sh.osgn {
                if e.name.eq_ignore_ascii_case("SV_Target") {
                    writeln!(w, "  @location({}) t{}: vec4<f32>,", e.index, e.index).unwrap();
                    rf.targets.push(e.index);
                }
            }
            if rf.writes_depth {
                w.push_str("  @builtin(frag_depth) depth: f32,\n");
            }
            if rf.targets.is_empty() && !rf.writes_depth {
                w.push_str("  @location(0) t0: vec4<f32>,\n");
            }
            if rt_reg.is_some() {
                rf.rt_index = true;
                writeln!(
                    w,
                    "}}\n@group(1) @binding({RT_INDEX_BINDING}) var<uniform> rt_index: vec4<u32>;"
                )
                .unwrap();
                w.push_str("@fragment\nfn main(i: FIn) -> FOut {\n");
            } else {
                w.push_str("}\n@fragment\nfn main(i: FIn) -> FOut {\n");
            }
            if let Some(r) = rt_reg {
                writeln!(w, "  v{r} = bitcast<vec4<f32>>(vec4<u32>(rt_index.x));").unwrap();
            }
            if let Some(r) = pos_reg {
                // D3D's SV_Position.w in the pixel shader is the clip w; WGSL gives 1/w.
                writeln!(w, "  v{r} = vec4<f32>(i.pos.xyz, 1.0 / i.pos.w);").unwrap();
            }
            if let Some(r) = face_reg {
                writeln!(
                    w,
                    "  v{r} = bitcast<vec4<f32>>(vec4<u32>(select(0u, 0xffffffffu, i.face)));"
                )
                .unwrap();
            }
            for (l, v) in link.varyings.iter().enumerate() {
                for e in sh
                    .isgn
                    .iter()
                    .filter(|e| e.sv == 0 && key(e) == (v.name.clone(), v.index))
                {
                    for (n, c) in mask_comps(e.mask).into_iter().enumerate() {
                        if cx.inputs.contains_key(&e.reg) {
                            writeln!(w, "  v{}.{} = i.l{l}.{};", e.reg, C[c], C[n]).unwrap();
                        }
                    }
                }
            }
            w.push_str("  body();\n  var out: FOut;\n");

            for e in &sh.osgn {
                if e.name.eq_ignore_ascii_case("SV_Target") {
                    writeln!(w, "  out.t{} = o{};", e.index, e.reg).unwrap();
                }
            }
            if rf.writes_depth {
                w.push_str("  out.depth = oDepth;\n");
            }
            if rf.targets.is_empty() && !rf.writes_depth {
                w.push_str("  out.t0 = vec4<f32>(0.0);\n");
            }
            w.push_str("  return out;\n}\n");
        }
        Mode::Compute => {
            let [x, y, z] = rf.workgroup;
            writeln!(
                w,
                "@compute @workgroup_size({}, {}, {})",
                x.max(1),
                y.max(1),
                z.max(1)
            )
            .unwrap();
            w.push_str("fn main(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(local_invocation_index) lix: u32) {\n");
            w.push_str("  vThreadID = gid;\n  vGroupID = wid;\n  vLocalID = lid;\n  vLocalIndex = lix;\n  body();\n}\n");
        }
    }
    let _ = (cx.mode, cx.link, cx.sh);
    Ok(Output {
        wgsl: w,
        reflect: rf,
    })
}

/// Vertex fetch for the VS run as compute: decodes one attribute from the raw
/// vertex words. Formats as in `res::unit::VertexElement::format`.
const FETCH_FN: &str = r#"
fn word(vtx: u32, off: u32) -> u32 { return vertices.d[(vtx * fetch.stride + off) / 4u]; }
fn fetch_attr(vtx: u32, reg: u32) -> vec4<f32> {
  let e = fetch.regs[reg];
  if e.z == 0u { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
  let o = e.x;
  switch e.y {
    case 0u: { return vec4<f32>(bitcast<f32>(word(vtx, o)), 0.0, 0.0, 1.0); }
    case 1u: { return vec4<f32>(bitcast<f32>(word(vtx, o)), bitcast<f32>(word(vtx, o + 4u)), 0.0, 1.0); }
    case 2u: { return vec4<f32>(bitcast<f32>(word(vtx, o)), bitcast<f32>(word(vtx, o + 4u)), bitcast<f32>(word(vtx, o + 8u)), 1.0); }
    case 3u: { return vec4<f32>(bitcast<f32>(word(vtx, o)), bitcast<f32>(word(vtx, o + 4u)), bitcast<f32>(word(vtx, o + 8u)), bitcast<f32>(word(vtx, o + 12u))); }
    case 4u: { return bitcast<vec4<f32>>(unpack4xU8(word(vtx, o))); }
    case 5u: { return unpack4x8unorm(word(vtx, o)); }
    case 6u: { let h = unpack2x16float(word(vtx, o)); return vec4<f32>(h, 0.0, 1.0); }
    default: { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
  }
}
"#;
