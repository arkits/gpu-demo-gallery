//! NV_gpu_program4 assembly, as Cg 1.6 writes it for the gp4vp and gp4fp profiles, to WGSL.
//!
//! Human Head's viewer compiles every program with the latest profile of the GPU
//! (`cgGLGetLatestProfile`); on the GeForce 8800 it was made for that is gp4vp/gp4fp. The
//! listings (`!!NVvp4.0`, `!!NVfp4.0`) are translated instruction by instruction, keeping
//! their order, swizzles, write masks, saturation and condition codes, in 32-bit floats as
//! the hardware ran them.
//!
//! Conventions kept from OpenGL: `program.local[n]` is `c[n]` in one uniform array; vertex
//! attribute n is location n; `result.texcoord[n]` is location n (all eight are written,
//! unwritten components (0, 0, 0, 1) as in GL); clip z is moved from [-w, w] to [0, w]
//! and, when `flip_y` is asked for (render to texture), y is negated so that rows land in
//! GL's bottom-up order. `IF`/`ENDIF` blocks are predicated (every instruction runs, its
//! writes are selected by the condition) so that texture sampling stays in uniform control
//! flow; the programs' blocks have no side effects other than register writes.
use std::collections::BTreeMap;
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Vertex,
    Fragment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    T2D,
    Cube,
    Shadow2D,
}

/// A `#var` line: `#var float4x4 shapeParams.model :  : c[16], 4 : 2 : 1`.
#[derive(Debug, Clone, PartialEq)]
pub struct Var {
    pub ty: String,
    pub name: String,
    pub binding: String,
    pub resource: String,
    pub referenced: bool,
}

impl Var {
    /// First constant register and count (`c[16], 4`).
    pub fn constants(&self) -> Option<(u32, u32)> {
        let r = self.resource.strip_prefix("c[")?;
        let (i, rest) = r.split_once(']')?;
        let n = rest
            .trim()
            .strip_prefix(',')
            .map_or(Some(1), |n| n.trim().parse().ok())?;
        Some((i.parse().ok()?, n))
    }
    /// `texunit 3`.
    pub fn texunit(&self) -> Option<u32> {
        self.resource.strip_prefix("texunit ")?.trim().parse().ok()
    }
    /// `ATTR8`.
    pub fn attribute(&self) -> Option<u32> {
        self.resource.strip_prefix("ATTR")?.trim().parse().ok()
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Reg {
    Temp(String),
    Const(u32),
    Literal([f32; 4]),
    Attrib(u32),
    TexCoordIn(u32),
    Position,
    TexCoordOut(u32),
    Color,
}

#[derive(Debug, Clone, PartialEq)]
struct Src {
    reg: Reg,
    neg: bool,
    abs: bool,
    swz: [u8; 4],
}

#[derive(Debug, Clone, PartialEq)]
struct Dst {
    reg: Reg,
    mask: [bool; 4],
}

#[derive(Debug, Clone, PartialEq)]
enum Ins {
    Op {
        op: String,
        ty: char,
        sat: bool,
        cc: bool,
        dst: Dst,
        src: Vec<Src>,
    },
    Tex {
        proj: bool,
        dst: Dst,
        coord: Src,
        unit: u32,
        target: Target,
    },
    If {
        test: String,
        comp: u8,
    },
    Else,
    EndIf,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub stage: Stage,
    pub vars: Vec<Var>,
    /// Size of `c[]`.
    pub constants: u32,
    /// Units the program samples and how.
    pub textures: BTreeMap<u32, Target>,
    temps: Vec<String>,
    code: Vec<Ins>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn err<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error(m.into()))
}

fn swizzle(s: &str) -> Result<[u8; 4], Error> {
    let c: Vec<u8> = s
        .bytes()
        .map(|b| match b {
            b'x' | b'r' => Ok(0),
            b'y' | b'g' => Ok(1),
            b'z' | b'b' => Ok(2),
            b'w' | b'a' => Ok(3),
            _ => err(format!("swizzle {s}")),
        })
        .collect::<Result<_, _>>()?;
    match c.len() {
        1 => Ok([c[0]; 4]),
        4 => Ok([c[0], c[1], c[2], c[3]]),
        _ => err(format!("swizzle {s}")),
    }
}

fn mask(s: &str) -> Result<[bool; 4], Error> {
    let mut m = [false; 4];
    let mut last = -1i32;
    for b in s.bytes() {
        let i = match b {
            b'x' => 0,
            b'y' => 1,
            b'z' => 2,
            b'w' => 3,
            _ => return err(format!("mask {s}")),
        };
        if i <= last {
            return err(format!("mask {s}"));
        }
        last = i;
        m[i as usize] = true;
    }
    Ok(m)
}

fn index(s: &str, prefix: &str) -> Option<u32> {
    s.strip_prefix(prefix)?.strip_suffix(']')?.parse().ok()
}

/// Splits `R0.xyz` or `{0, -3}.xxyx` or `c[22].x` into register text and suffix.
fn split_suffix(s: &str) -> (&str, Option<&str>) {
    if let Some(close) = s.find('}') {
        let (a, b) = s.split_at(close + 1);
        return (a, b.strip_prefix('.'));
    }
    // A suffix is after the last '.', unless that dot is in `vertex.attrib[0]` style names.
    if let Some(d) = s.rfind('.') {
        let tail = &s[d + 1..];
        if !tail.is_empty()
            && tail.bytes().all(|b| b"xyzwrgba".contains(&b))
            && !s[..d].ends_with("result")
            && !s[..d].ends_with("fragment")
            && !s[..d].ends_with("vertex")
        {
            return (&s[..d], Some(tail));
        }
    }
    (s, None)
}

fn reg(s: &str, temps: &[String], outputs: &BTreeMap<String, Reg>) -> Result<Reg, Error> {
    if let Some(l) = s.strip_prefix('{') {
        let l = l.strip_suffix('}').ok_or(Error(format!("literal {s}")))?;
        let v: Vec<f32> = l
            .split(',')
            .map(|x| {
                x.trim()
                    .parse::<f32>()
                    .map_err(|_| Error(format!("literal {s}")))
            })
            .collect::<Result<_, _>>()?;
        let mut out = [0.0, 0.0, 0.0, 1.0];
        match v.len() {
            1 => out = [v[0]; 4],
            2..=4 => out[..v.len()].copy_from_slice(&v),
            _ => return err(format!("literal {s}")),
        }
        return Ok(Reg::Literal(out));
    }
    if let Some(i) = index(s, "c[") {
        return Ok(Reg::Const(i));
    }
    if let Some(i) = index(s, "vertex.attrib[") {
        return Ok(Reg::Attrib(i));
    }
    if let Some(i) = index(s, "fragment.texcoord[") {
        return Ok(Reg::TexCoordIn(i));
    }
    if let Some(i) = index(s, "result.texcoord[") {
        return Ok(Reg::TexCoordOut(i));
    }
    match s {
        "result.position" => return Ok(Reg::Position),
        "result.color" => return Ok(Reg::Color),
        _ => {}
    }
    if let Some(r) = outputs.get(s) {
        return Ok(r.clone());
    }
    if temps.iter().any(|t| t == s) {
        return Ok(Reg::Temp(s.to_owned()));
    }
    err(format!("register {s}"))
}

fn src(s: &str, temps: &[String], outputs: &BTreeMap<String, Reg>) -> Result<Src, Error> {
    let mut s = s.trim();
    let mut neg = false;
    if let Some(r) = s.strip_prefix('-') {
        neg = true;
        s = r;
    }
    let mut abs = false;
    if let Some(r) = s.strip_prefix('|') {
        abs = true;
        s = r.strip_suffix('|').ok_or(Error(format!("abs {s}")))?;
    }
    let (r, suf) = split_suffix(s);
    Ok(Src {
        reg: reg(r, temps, outputs)?,
        neg,
        abs,
        swz: suf.map(swizzle).transpose()?.unwrap_or([0, 1, 2, 3]),
    })
}

fn dst(s: &str, temps: &[String], outputs: &BTreeMap<String, Reg>) -> Result<Dst, Error> {
    let (r, suf) = split_suffix(s.trim());
    Ok(Dst {
        reg: reg(r, temps, outputs)?,
        mask: suf.map(mask).transpose()?.unwrap_or([true; 4]),
    })
}

/// Splits operands at commas outside braces.
fn operands(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

pub fn parse(text: &str) -> Result<Program, Error> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let stage = match lines.next() {
        Some("!!NVvp4.0") => Stage::Vertex,
        Some("!!NVfp4.0") => Stage::Fragment,
        h => return err(format!("not a gp4 listing: {h:?}")),
    };
    let mut p = Program {
        stage,
        vars: vec![],
        constants: 0,
        textures: BTreeMap::new(),
        temps: vec![],
        code: vec![],
    };
    let mut outputs = BTreeMap::new();
    let mut ended = false;
    for line in lines {
        if let Some(v) = line.strip_prefix("#var ") {
            let f: Vec<&str> = v.split(" : ").collect();
            if f.len() < 5 {
                return err(format!("#var {v}"));
            }
            let (ty, name) = f[0].split_once(' ').ok_or(Error(format!("#var {v}")))?;
            p.vars.push(Var {
                ty: ty.into(),
                name: name.trim().into(),
                binding: f[1].trim().into(),
                resource: f[2].trim().into(),
                referenced: f[4].trim() == "1",
            });
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if ended {
            return err(format!("after END: {line}"));
        }
        if line == "END" {
            ended = true;
            continue;
        }
        let line = line
            .strip_suffix(';')
            .ok_or(Error(format!("no ';': {line}")))?;
        let (opc, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match opc {
            "OPTION" => {
                if rest != "ARB_fragment_program_shadow" {
                    return err(format!("option {rest}"));
                }
            }
            "PARAM" => {
                // PARAM c[29] = { program.local[0..28] };
                let n = rest
                    .strip_prefix("c[")
                    .and_then(|r| r.split_once(']'))
                    .and_then(|(n, _)| n.parse().ok());
                let n: u32 = n.ok_or(Error(format!("PARAM {rest}")))?;
                let want = if n == 1 {
                    "program.local[0]".to_string()
                } else {
                    format!("program.local[0..{}]", n - 1)
                };
                if !rest.contains(&want) {
                    return err(format!("PARAM {rest}"));
                }
                p.constants = n;
            }
            "TEMP" => p.temps.extend(rest.split(',').map(|t| t.trim().to_owned())),
            "OUTPUT" => {
                let (name, what) = rest
                    .split_once('=')
                    .ok_or(Error(format!("OUTPUT {rest}")))?;
                let r = reg(what.trim(), &[], &BTreeMap::new())?;
                outputs.insert(name.trim().to_owned(), r);
            }
            "IF" => {
                let (t, c) = rest.split_once('.').ok_or(Error(format!("IF {rest}")))?;
                let comp = swizzle(c)?;
                if !["EQ", "NE", "GT", "GE", "LT", "LE"].contains(&t) || c.len() != 1 {
                    return err(format!("IF {rest}"));
                }
                p.code.push(Ins::If {
                    test: t.into(),
                    comp: comp[0],
                });
            }
            "ELSE" => p.code.push(Ins::Else),
            "ENDIF" => p.code.push(Ins::EndIf),
            "TEX" | "TXP" => {
                let o = operands(rest);
                if o.len() != 4 {
                    return err(format!("{opc} {rest}"));
                }
                let unit = index(o[2], "texture[").ok_or(Error(format!("{opc} {rest}")))?;
                let target = match o[3] {
                    "2D" => Target::T2D,
                    "CUBE" => Target::Cube,
                    "SHADOW2D" => Target::Shadow2D,
                    t => return err(format!("target {t}")),
                };
                if let Some(&t) = p.textures.get(&unit)
                    && t != target
                {
                    return err(format!("unit {unit} sampled as two targets"));
                }
                p.textures.insert(unit, target);
                p.code.push(Ins::Tex {
                    proj: opc == "TXP",
                    dst: dst(o[0], &p.temps, &outputs)?,
                    coord: src(o[1], &p.temps, &outputs)?,
                    unit,
                    target,
                });
            }
            _ => {
                let mut parts = opc.split('.');
                let op = parts.next().unwrap().to_owned();
                let (mut ty, mut sat, mut cc) = ('F', false, false);
                for m in parts {
                    match m {
                        "F" => ty = 'F',
                        "U" => ty = 'U',
                        "S" => ty = 'S',
                        "SAT" => sat = true,
                        "CC" => cc = true,
                        _ => return err(format!("modifier {m} in {opc}")),
                    }
                }
                let n = match op.as_str() {
                    "MOV" | "RCP" | "RSQ" | "TRUNC" | "I2F" => 1,
                    "ADD" | "MUL" | "DP3" | "DP4" | "MIN" | "MAX" | "SGT" | "SLT" | "SGE"
                    | "SLE" | "POW" | "DIV" => 2,
                    "MAD" => 3,
                    _ => return err(format!("opcode {opc}")),
                };
                let o = operands(rest);
                if o.len() != n + 1 {
                    return err(format!("{opc} {rest}"));
                }
                p.code.push(Ins::Op {
                    op,
                    ty,
                    sat,
                    cc,
                    dst: dst(o[0], &p.temps, &outputs)?,
                    src: o[1..]
                        .iter()
                        .map(|s| src(s, &p.temps, &outputs))
                        .collect::<Result<_, _>>()?,
                });
            }
        }
    }
    if !ended {
        return err("no END");
    }
    check_integer_use(&p)?;
    Ok(p)
}

/// Registers are typeless in NV_gpu_program4; this translation keeps every register a float
/// vector. That is exact for what Cg emits here: `TRUNC.U` of a 0/1 compare result, read
/// only by `I2F` or for its condition code. Anything else is refused.
fn check_integer_use(p: &Program) -> Result<(), Error> {
    for (i, ins) in p.code.iter().enumerate() {
        if let Ins::Op { op, ty, dst, .. } = ins {
            let integer = *ty == 'U' || *ty == 'S';
            if integer && op != "TRUNC" {
                return err(format!("{op}.{ty} is not supported"));
            }
            if op == "TRUNC" {
                if *ty != 'U' {
                    return err("TRUNC without .U");
                }
                // The next reader of the written components must be I2F, or none (CC only).
                let Reg::Temp(t) = &dst.reg else {
                    return err("TRUNC to a non-temporary");
                };
                for later in &p.code[i + 1..] {
                    if let Ins::Op {
                        op: lop,
                        src,
                        dst: ldst,
                        ..
                    } = later
                    {
                        let reads = src.iter().any(|s| {
                            s.reg == Reg::Temp(t.clone())
                                && read_components(lop, s, ldst)
                                    .iter()
                                    .any(|&c| dst.mask[c as usize])
                        });
                        if reads {
                            if lop != "I2F" {
                                return err(format!("TRUNC result read by {lop}"));
                            }
                            break;
                        }
                        if ldst.reg == Reg::Temp(t.clone())
                            && (0..4).all(|c| !dst.mask[c] || ldst.mask[c])
                        {
                            break;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// The source components an instruction reads.
fn read_components(op: &str, s: &Src, d: &Dst) -> Vec<u8> {
    match op {
        "DP3" => s.swz[..3].to_vec(),
        "DP4" => s.swz.to_vec(),
        "RCP" | "RSQ" | "POW" => vec![s.swz[0]],
        _ => (0..4).filter(|&c| d.mask[c]).map(|c| s.swz[c]).collect(),
    }
}

/// What the translated module expects.
#[derive(Debug, Clone, Default)]
pub struct Interface {
    /// `c[]` length (at least 1).
    pub constants: u32,
    /// Vertex attribute locations read.
    pub attributes: Vec<u32>,
    /// Texture units, in binding order: unit k binds texture at 1 + 2k' and sampler at 2 + 2k',
    /// k' its position in this list.
    pub textures: Vec<(u32, Target)>,
    /// Fragment texcoord locations read.
    pub texcoords: Vec<u32>,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Negate clip y (rendering into a texture, so that rows are in GL order).
    pub flip_y: bool,
}

const C: [char; 4] = ['x', 'y', 'z', 'w'];

fn f(v: f32) -> String {
    if v.is_finite() {
        let s = format!("{v:?}");
        if s.contains('.') || s.contains('e') {
            s
        } else {
            format!("{s}.0")
        }
    } else if v.is_nan() {
        "bitcast<f32>(0x7fc00000u)".into()
    } else if v > 0.0 {
        "bitcast<f32>(0x7f800000u)".into()
    } else {
        "bitcast<f32>(0xff800000u)".into()
    }
}

fn reg_name(r: &Reg) -> String {
    match r {
        Reg::Temp(t) => format!("r_{t}"),
        Reg::Const(i) => format!("u.c[{i}]"),
        Reg::Literal(v) => format!(
            "vec4<f32>({}, {}, {}, {})",
            f(v[0]),
            f(v[1]),
            f(v[2]),
            f(v[3])
        ),
        Reg::Attrib(i) => format!("vin.a{i}"),
        Reg::TexCoordIn(i) => format!("fin.t{i}"),
        Reg::Position => "o_pos".into(),
        Reg::TexCoordOut(i) => format!("o_t{i}"),
        Reg::Color => "o_col".into(),
    }
}

fn src_expr(s: &Src) -> String {
    let mut e = reg_name(&s.reg);
    if s.swz != [0, 1, 2, 3] {
        e = format!(
            "{e}.{}",
            s.swz.iter().map(|&c| C[c as usize]).collect::<String>()
        );
    }
    if s.abs {
        e = format!("abs({e})");
    }
    if s.neg {
        e = format!("(-{e})");
    }
    e
}

pub fn wgsl(p: &Program, opts: &Options) -> Result<(String, Interface), Error> {
    let mut iface = Interface {
        constants: p.constants.max(1),
        ..Default::default()
    };
    let mut out = String::new();
    let mut attribs = std::collections::BTreeSet::new();
    let mut tcs = std::collections::BTreeSet::new();
    for ins in &p.code {
        let srcs: Vec<&Src> = match ins {
            Ins::Op { src, .. } => src.iter().collect(),
            Ins::Tex { coord, .. } => vec![coord],
            _ => vec![],
        };
        for s in srcs {
            match s.reg {
                Reg::Attrib(i) => {
                    attribs.insert(i);
                }
                Reg::TexCoordIn(i) => {
                    tcs.insert(i);
                }
                _ => {}
            }
        }
    }
    iface.attributes = attribs.iter().copied().collect();
    iface.texcoords = tcs.iter().copied().collect();
    iface.textures = p.textures.iter().map(|(&u, &t)| (u, t)).collect();

    // Vertex programs bind in group 0, fragment programs in group 1.
    let g = if p.stage == Stage::Vertex { 0 } else { 1 };
    writeln!(
        out,
        "struct L {{ c: array<vec4<f32>, {}> }};",
        iface.constants
    )
    .unwrap();
    writeln!(out, "@group({g}) @binding(0) var<uniform> u: L;").unwrap();
    for (k, &(unit, t)) in iface.textures.iter().enumerate() {
        let (tt, st) = match t {
            Target::T2D => ("texture_2d<f32>", "sampler"),
            Target::Cube => ("texture_cube<f32>", "sampler"),
            Target::Shadow2D => ("texture_depth_2d", "sampler_comparison"),
        };
        writeln!(
            out,
            "@group({g}) @binding({}) var tex{unit}: {tt};",
            1 + 2 * k
        )
        .unwrap();
        writeln!(
            out,
            "@group({g}) @binding({}) var smp{unit}: {st};",
            2 + 2 * k
        )
        .unwrap();
    }
    match p.stage {
        Stage::Vertex => {
            writeln!(out, "struct VIn {{").unwrap();
            for a in &iface.attributes {
                writeln!(out, "  @location({a}) a{a}: vec4<f32>,").unwrap();
            }
            if iface.attributes.is_empty() {
                writeln!(out, "  @builtin(vertex_index) vi: u32,").unwrap();
            }
            writeln!(out, "}};").unwrap();
            writeln!(out, "struct VOut {{\n  @builtin(position) pos: vec4<f32>,").unwrap();
            for i in 0..8 {
                writeln!(out, "  @location({i}) t{i}: vec4<f32>,").unwrap();
            }
            writeln!(out, "}};").unwrap();
            writeln!(out, "@vertex fn main(vin: VIn) -> VOut {{").unwrap();
            writeln!(out, "  var o_pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);").unwrap();
            for i in 0..8 {
                writeln!(out, "  var o_t{i} = vec4<f32>(0.0, 0.0, 0.0, 1.0);").unwrap();
            }
        }
        Stage::Fragment => {
            writeln!(out, "struct FIn {{").unwrap();
            for t in &iface.texcoords {
                writeln!(out, "  @location({t}) t{t}: vec4<f32>,").unwrap();
            }
            if iface.texcoords.is_empty() {
                writeln!(out, "  @builtin(position) fc: vec4<f32>,").unwrap();
            }
            writeln!(out, "}};").unwrap();
            writeln!(
                out,
                "@fragment fn main(fin: FIn) -> @location(0) vec4<f32> {{"
            )
            .unwrap();
            writeln!(out, "  var o_col = vec4<f32>(0.0, 0.0, 0.0, 0.0);").unwrap();
        }
    }
    for t in &p.temps {
        writeln!(out, "  var r_{t} = vec4<f32>(0.0);").unwrap();
    }
    writeln!(out, "  var cc = vec4<f32>(0.0);").unwrap();
    // Predicates of open IF blocks.
    let mut preds: Vec<String> = Vec::new();
    let mut npred = 0;
    for ins in &p.code {
        match ins {
            Ins::If { test, comp } => {
                let c = format!("cc.{}", C[*comp as usize]);
                let cond = match test.as_str() {
                    "EQ" => format!("{c} == 0.0"),
                    "NE" => format!("{c} != 0.0"),
                    "GT" => format!("{c} > 0.0"),
                    "GE" => format!("{c} >= 0.0"),
                    "LT" => format!("{c} < 0.0"),
                    _ => format!("{c} <= 0.0"),
                };
                let outer = preds.last().cloned();
                let name = format!("p{npred}");
                npred += 1;
                let full = match outer {
                    Some(o) => format!("{o} && ({cond})"),
                    None => cond,
                };
                writeln!(out, "  let {name} = {full};").unwrap();
                // ELSE needs the condition without the outer one; keep both in the name list.
                preds.push(name);
            }
            Ins::Else => {
                let Some(cur) = preds.pop() else {
                    return err("ELSE without IF");
                };
                let outer = preds.last().cloned();
                let name = format!("p{npred}");
                npred += 1;
                let full = match outer {
                    Some(o) => format!("{o} && !{cur}"),
                    None => format!("!{cur}"),
                };
                writeln!(out, "  let {name} = {full};").unwrap();
                preds.push(name);
            }
            Ins::EndIf => {
                preds.pop().ok_or(Error("ENDIF without IF".into()))?;
            }
            Ins::Tex {
                proj,
                dst,
                coord,
                unit,
                target,
            } => {
                let c = src_expr(coord);
                let e = match (target, proj) {
                    (Target::T2D, false) => {
                        format!("textureSample(tex{unit}, smp{unit}, ({c}).xy)")
                    }
                    (Target::T2D, true) => {
                        format!("textureSample(tex{unit}, smp{unit}, ({c}).xy / ({c}).w)")
                    }
                    (Target::Cube, false) => {
                        format!("textureSample(tex{unit}, smp{unit}, ({c}).xyz)")
                    }
                    (Target::Cube, true) => return err("TXP on a cube map"),
                    (Target::Shadow2D, p) => {
                        let div = if *p {
                            format!(" / ({c}).w")
                        } else {
                            String::new()
                        };
                        format!(
                            "vec4<f32>(textureSampleCompareLevel(tex{unit}, smp{unit}, ({c}).xy{div}, ({c}).z{div}))"
                        )
                    }
                };
                return_write(&mut out, dst, &e, false, false, preds.last())?;
            }
            Ins::Op {
                op,
                ty: _,
                sat,
                cc,
                dst,
                src,
            } => {
                let s: Vec<String> = src.iter().map(src_expr).collect();
                let sc = |i: usize| format!("{}.x", wrap(&s[i]));
                let e = match op.as_str() {
                    "MOV" | "I2F" => s[0].clone(),
                    "ADD" => format!("{} + {}", s[0], s[1]),
                    "MUL" => format!("{} * {}", s[0], s[1]),
                    "MAD" => format!("{} * {} + {}", s[0], s[1], s[2]),
                    "MIN" => format!("min({}, {})", s[0], s[1]),
                    "MAX" => format!("max({}, {})", s[0], s[1]),
                    "DP3" => format!("vec4<f32>(dot(({}).xyz, ({}).xyz))", s[0], s[1]),
                    "DP4" => format!("vec4<f32>(dot({}, {}))", s[0], s[1]),
                    "RCP" => format!("vec4<f32>(1.0 / {})", sc(0)),
                    "RSQ" => format!("vec4<f32>(inverseSqrt(abs({})))", sc(0)),
                    "POW" => format!("vec4<f32>(exp2({} * log2(abs({}))))", sc(1), sc(0)),
                    "DIV" => format!("{} / {}", s[0], sc(1)),
                    "SGT" => format!(
                        "select(vec4<f32>(0.0), vec4<f32>(1.0), {} > {})",
                        s[0], s[1]
                    ),
                    "SLT" => format!(
                        "select(vec4<f32>(0.0), vec4<f32>(1.0), {} < {})",
                        s[0], s[1]
                    ),
                    "SGE" => format!(
                        "select(vec4<f32>(0.0), vec4<f32>(1.0), {} >= {})",
                        s[0], s[1]
                    ),
                    "SLE" => format!(
                        "select(vec4<f32>(0.0), vec4<f32>(1.0), {} <= {})",
                        s[0], s[1]
                    ),
                    // Unsigned truncation of a value; see check_integer_use.
                    "TRUNC" => format!("trunc(max({}, vec4<f32>(0.0)))", s[0]),
                    _ => return err(format!("opcode {op}")),
                };
                return_write(&mut out, dst, &e, *sat, *cc, preds.last())?;
            }
        }
    }
    if !preds.is_empty() {
        return err("IF without ENDIF");
    }
    match p.stage {
        Stage::Vertex => {
            let y = if opts.flip_y { "-o_pos.y" } else { "o_pos.y" };
            writeln!(out, "  var vo: VOut;").unwrap();
            writeln!(
                out,
                "  vo.pos = vec4<f32>(o_pos.x, {y}, (o_pos.z + o_pos.w) * 0.5, o_pos.w);"
            )
            .unwrap();
            for i in 0..8 {
                writeln!(out, "  vo.t{i} = o_t{i};").unwrap();
            }
            writeln!(out, "  return vo;\n}}").unwrap();
        }
        Stage::Fragment => writeln!(out, "  return o_col;\n}}").unwrap(),
    }
    Ok((out, iface))
}

fn wrap(e: &str) -> String {
    if e.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'[' || b == b']')
    {
        e.to_owned()
    } else {
        format!("({e})")
    }
}

/// Writes `e` (a vec4 expression) to the masked components of `dst`, saturating and updating
/// the condition code as asked, under the predicate of the innermost IF.
fn return_write(
    out: &mut String,
    dst: &Dst,
    e: &str,
    sat: bool,
    cc: bool,
    pred: Option<&String>,
) -> Result<(), Error> {
    if matches!(
        dst.reg,
        Reg::Const(_) | Reg::Literal(_) | Reg::Attrib(_) | Reg::TexCoordIn(_)
    ) {
        return err("write to a read-only register");
    }
    let v = if sat {
        format!("clamp({e}, vec4<f32>(0.0), vec4<f32>(1.0))")
    } else {
        e.to_owned()
    };
    writeln!(out, "  {{\n    let v = {v};").unwrap();
    let d = reg_name(&dst.reg);
    for (&k, _) in C.iter().zip(dst.mask).filter(|m| m.1) {
        match pred {
            Some(p) => {
                writeln!(out, "    {d}.{k} = select({d}.{k}, v.{k}, {p});").unwrap();
                if cc {
                    writeln!(out, "    cc.{k} = select(cc.{k}, v.{k}, {p});").unwrap();
                }
            }
            None => {
                writeln!(out, "    {d}.{k} = v.{k};").unwrap();
                if cc {
                    writeln!(out, "    cc.{k} = v.{k};").unwrap();
                }
            }
        }
    }
    writeln!(out, "  }}").unwrap();
    Ok(())
}
