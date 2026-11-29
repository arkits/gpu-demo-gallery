//! Translator from the OptiX PTX programs shipped in DesignGarage.exe to WGSL.
//!
//! The six RTFx programs (`:/programs/rtd_*_ptx.rtfx`, nvopencc 4.1 / PTX 1.4) are translated
//! instruction by instruction, so the shading math matches the original exactly up to the
//! precision of the GPU's approximate functions. OptiX semantics are mapped as follows:
//!
//! * `rtDeclareVariable` globals become reads of the hit record (ray, attributes, distance), the
//!   current payload, the context block (`ctx`) or the material block (`matp`);
//! * `.local` arrays (payloads of nested traces) become function-scope arrays;
//! * `_rt_trace` becomes a call of the trace function for that ray type. WGSL has no recursion,
//!   so programs that trace rays of their own ray type are emitted once per nesting depth;
//! * `_rt_ignore_intersection` / `_rt_terminate_ray` return a status from any-hit programs;
//! * control flow becomes a `loop { switch }` block dispatcher when a function has branches.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

use crate::Error;

#[derive(Clone, Debug)]
pub struct Global {
    pub name: String,
    pub space: String,
    pub size: usize,
    pub init: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
struct Ins {
    pred: Option<(bool, String)>,
    op: String,
    args: Vec<String>,
}

#[derive(Clone, Debug)]
enum Stmt {
    Label(String),
    Ins(Ins),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    locals: Vec<(String, usize)>,
    body: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub struct Module {
    pub globals: Vec<Global>,
    pub entries: Vec<Entry>,
    pub technique: String,
}

fn parse_bytes(init: &str) -> Vec<u8> {
    init.split(',')
        .filter_map(|v| {
            let v = v.trim();
            if let Some(h) = v.strip_prefix("0x") {
                u8::from_str_radix(h, 16).ok()
            } else {
                v.parse::<u8>().ok()
            }
        })
        .collect()
}

fn scalar_init(ty: &str, v: &str) -> Option<Vec<u8>> {
    let v = v.trim();
    if let Some(h) = v.strip_prefix("0f") {
        return u32::from_str_radix(&h[..8], 16)
            .ok()
            .map(|x| x.to_le_bytes().to_vec());
    }
    if ty == "f32" {
        return v.parse::<f32>().ok().map(|x| x.to_le_bytes().to_vec());
    }
    v.parse::<i64>()
        .ok()
        .map(|x| (x as u32).to_le_bytes().to_vec())
}

/// Split an operand list on commas that are not inside `[]` or `{}`.
fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut depth, mut cur) = (0, String::new());
    for c in s.chars() {
        match c {
            '[' | '{' | '(' => {
                depth += 1;
                cur.push(c)
            }
            ']' | '}' | ')' => {
                depth -= 1;
                cur.push(c)
            }
            ',' if depth == 0 => {
                out.push(cur.trim().to_string());
                cur.clear()
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

pub fn parse(text: &str) -> Result<Module, Error> {
    let mut m = Module {
        globals: Vec::new(),
        entries: Vec::new(),
        technique: String::new(),
    };
    let mut cur: Option<Entry> = None;
    let mut depth = 0;
    // Join statements: PTX statements end with ';' and may span lines (entry parameter lists).
    let mut pending = String::new();
    let mut func_proto = false;
    for raw in text.lines() {
        let line = match raw.find("//") {
            Some(i) => &raw[..i],
            None => raw,
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if cur.is_none() && func_proto {
            func_proto = false;
            if line == "{" {
                // Body of rt_undefined_use (an empty helper); skip it.
                cur = Some(Entry {
                    name: "__skip".into(),
                    locals: Vec::new(),
                    body: Vec::new(),
                });
                depth = 1;
                continue;
            }
        }
        if cur.is_none() {
            if line.starts_with(".entry") {
                let name = line[6..]
                    .trim()
                    .split(|c: char| c == '(' || c.is_whitespace())
                    .next()
                    .unwrap_or("")
                    .to_string();
                cur = Some(Entry {
                    name,
                    locals: Vec::new(),
                    body: Vec::new(),
                });
                depth = 0;
                continue;
            }
            if line.starts_with(".func") {
                func_proto = true;
                continue;
            }
            pending.push_str(line);
            pending.push(' ');
            if !line.ends_with(';') {
                continue;
            }
            let stmt = std::mem::take(&mut pending);
            let stmt = stmt.trim().trim_end_matches(';').trim();
            for space in [".global", ".const", ".local", ".tex"] {
                if let Some(rest) = stmt.strip_prefix(space) {
                    let (decl, init) = match rest.find('=') {
                        Some(i) => (&rest[..i], Some(rest[i + 1..].trim())),
                        None => (rest, None),
                    };
                    let toks: Vec<&str> = decl.split_whitespace().collect();
                    let Some(last) = toks.last() else { break };
                    let ty = toks
                        .iter()
                        .find(|t| t.starts_with('.') && *t != &".align")
                        .copied()
                        .unwrap_or(".u32");
                    let ty = ty.trim_start_matches('.');
                    let (name, size) = match last.find('[') {
                        Some(i) => (
                            last[..i].to_string(),
                            last[i + 1..last.len() - 1].parse::<usize>().unwrap_or(0),
                        ),
                        None => (last.to_string(), 4),
                    };
                    let init = init.map(|v| {
                        if v.starts_with('{') {
                            parse_bytes(v.trim_matches(|c| c == '{' || c == '}'))
                        } else {
                            scalar_init(ty, v).unwrap_or_default()
                        }
                    });
                    if name == "_ZN13rtfx_internal9techniqueE" {
                        if let Some(b) = &init {
                            m.technique = b
                                .iter()
                                .take_while(|&&c| c != 0)
                                .map(|&c| c as char)
                                .collect();
                        }
                    }
                    m.globals.push(Global {
                        name,
                        space: space[1..].to_string(),
                        size,
                        init,
                    });
                    break;
                }
            }
            continue;
        }
        // Inside an entry or func.
        if line.starts_with('(') || line.starts_with(".param") || line.starts_with(')') {
            continue;
        }
        if line == "{" {
            depth += 1;
            continue;
        }
        if line.starts_with('}') {
            depth -= 1;
            if depth == 0 {
                let e = cur.take().unwrap();
                if e.name != "__skip" {
                    m.entries.push(e);
                }
            }
            continue;
        }
        let e = cur.as_mut().unwrap();
        if (line.starts_with(".loc") && !line.starts_with(".local"))
            || line.starts_with(".reg")
            || line.starts_with(".file")
            || line.starts_with(".pragma")
        {
            continue;
        }
        if line.starts_with(".local") {
            let decl = line.trim_end_matches(';');
            let last = decl.split_whitespace().last().unwrap_or("");
            if let Some(i) = last.find('[') {
                e.locals.push((
                    last[..i].to_string(),
                    last[i + 1..last.len() - 1].parse().unwrap_or(0),
                ));
            }
            continue;
        }
        if line.ends_with(':') {
            e.body
                .push(Stmt::Label(line.trim_end_matches(':').to_string()));
            continue;
        }
        let stmt = line.trim_end_matches(';').trim();
        let (pred, rest) = if let Some(r) = stmt.strip_prefix('@') {
            let (p, r) = r.split_once(char::is_whitespace).ok_or("bad predicate")?;
            let neg = p.starts_with('!');
            (
                Some((
                    neg,
                    p.trim_start_matches('!')
                        .trim_start_matches('%')
                        .to_string(),
                )),
                r.trim(),
            )
        } else {
            (None, stmt)
        };
        let (op, args) = match rest.split_once(char::is_whitespace) {
            Some((o, a)) => (o.to_string(), split_args(a)),
            None => (rest.to_string(), Vec::new()),
        };
        e.body.push(Stmt::Ins(Ins { pred, op, args }));
    }
    Ok(m)
}

/// How one OptiX global variable is accessed by the generated code.
#[derive(Clone, Copy, PartialEq)]
enum Sym {
    Payload,
    Ray,
    Distance,
    Attr(usize),
    Launch,
    Ctx(usize),
    Mat(usize),
    Const(usize),
    Local(usize),
    Texture(usize),
    Opaque,
}

/// Context block layout (words); filled by `render::Context`.
pub const CTX: &[(&str, usize)] = &[
    ("iterationIndex", 1),
    ("overcast", 1),
    ("sceneEpsilon", 1),
    ("maxReflectionDepth", 1),
    ("maxRefractionDepth", 1),
    ("camFocalDistance", 1),
    ("camLensRadius", 1),
    ("camSensorDistance", 1),
    ("stereoIndicator", 1),
    ("__launch_w", 1),
    ("__launch_h", 1),
    ("topObject", 1),
    ("eye", 4),
    ("U", 4),
    ("V", 4),
    ("W", 4),
    ("sunDirection", 4),
    ("sunColor", 4),
    ("inv_divisor_Yxy", 4),
    ("c0", 4),
    ("c1", 4),
    ("c2", 4),
    ("c3", 4),
    ("c4", 4),
];

/// Material block layout (words per material = MAT_STRIDE). Texture parameters hold a texture
/// index or 0xffffffff.
pub const MAT: &[(&str, usize)] = &[
    ("componentState", 1),
    ("diffuseColor", 4),
    ("diffuseTexCoordID", 1),
    ("specularColor", 4),
    ("specularTexCoordID", 1),
    ("reflectivityMin", 1),
    ("reflectivityMax", 1),
    ("shininess", 1),
    ("bumpTexCoordID", 1),
    ("bumpScale", 1),
    ("transparentColor", 4),
    ("transparentTexCoordID", 1),
    ("transparency", 1),
    ("shininess_u", 1),
    ("shininess_v", 1),
    ("absorption", 1),
    ("refractionIndex", 1),
    ("refractionColor", 4),
    ("reflectionColor", 4),
    ("diffuseColor0", 4),
    ("diffuseColor1", 4),
    ("reflectivityFalloff", 1),
    ("glossyColor", 4),
    ("glossiness", 1),
    ("diffuseTexture", 1),
    ("specularTexture", 1),
    ("bumpTexture", 1),
    ("transparentTexture", 1),
    ("__program", 1),
];
pub const MAT_STRIDE: usize = 64;

/// UI annotations of the RTFx parameters (`rti_internal_annotation` strings), e.g.
/// `float UIMin = 1.0f; float UIMax = 10000000.0f; float UIStepsPower = 7.0f; string UILabel = "Gloss U";`.
pub fn annotations(m: &Module) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for g in &m.globals {
        let Some(rest) = g.name.strip_prefix("_ZN23rti_internal_annotation") else {
            continue;
        };
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(n) = digits.parse::<usize>() else {
            continue;
        };
        let name = &rest[digits.len()..digits.len() + n];
        let text: String = g
            .init
            .as_ref()
            .map(|b| {
                b.iter()
                    .take_while(|&&c| c != 0)
                    .map(|&c| c as char)
                    .collect()
            })
            .unwrap_or_default();
        if text.contains("UILabel") {
            out.push((name.to_string(), text));
        }
    }
    out
}

pub fn slot(table: &[(&str, usize)], name: &str) -> Option<usize> {
    let mut o = 0;
    for (n, w) in table {
        if *n == name {
            return Some(o);
        }
        o += w;
    }
    None
}

const ATTRS: &[&str] = &["normal", "faceNormal", "tangent", "texcoord0", "texcoord1"];
pub const PAYLOAD_WORDS: [usize; 3] = [14, 4, 5];

/// Constant tables (`sobolMat`, `permute_4`) share one storage buffer; returns word bases.
pub fn const_tables(m: &Module) -> Vec<(String, Vec<u32>)> {
    m.globals
        .iter()
        .filter(|g| g.space == "const")
        .map(|g| {
            let b = g.init.clone().unwrap_or_default();
            (
                g.name.clone(),
                b.chunks(4)
                    .map(|c| {
                        u32::from_le_bytes([
                            c[0],
                            *c.get(1).unwrap_or(&0),
                            *c.get(2).unwrap_or(&0),
                            *c.get(3).unwrap_or(&0),
                        ])
                    })
                    .collect(),
            )
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    RayGen,
    Miss,
    Closest,
    AnyHit,
}

pub struct Gen<'a> {
    pub module: &'a Module,
    pub prefix: &'a str,
    pub entry: &'a str,
    pub kind: Kind,
    /// Ray type whose payload `thePrd*` aliases (0 radiance, 1 shadow, 2 whitted).
    pub ray_type: usize,
    /// Nesting depth; nested `_rt_trace` calls of ray type 2 go to depth + 1.
    pub depth: usize,
    pub const_base: &'a HashMap<String, usize>,
}

fn reg_type(r: &str) -> char {
    let r = r.trim_start_matches('%');
    if r.starts_with('f') {
        'f'
    } else if r.starts_with('p') {
        'p'
    } else {
        'u'
    }
}

fn reg(r: &str) -> String {
    format!("v_{}", r.trim_start_matches('%'))
}

fn imm_u32(s: &str) -> Option<u32> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0f") {
        return u32::from_str_radix(h, 16).ok();
    }
    if let Some(h) = s.strip_prefix("0x") {
        return u32::from_str_radix(h, 16).ok();
    }
    s.parse::<i64>().ok().map(|v| v as u32)
}

fn f32_lit(bits: u32) -> String {
    if f32::from_bits(bits).is_finite() {
        format!("bitcast<f32>({bits}u)")
    } else {
        // Infinities and NaNs are not representable as WGSL constants; `opaque` keeps the
        // value out of constant evaluation.
        format!("bitcast<f32>(opaque({bits}u))")
    }
}

impl<'a> Gen<'a> {
    fn symbol(&self, name: &str, locals: &HashMap<String, usize>) -> Sym {
        if let Some(&i) = locals.get(name) {
            return Sym::Local(i);
        }
        match name {
            "thePrd" | "thePrdShadow" | "thePrdWhitted" => return Sym::Payload,
            "theRay" | "ray" => return Sym::Ray,
            "theIntersectionDistance" => return Sym::Distance,
            "launchIndex" => return Sym::Launch,
            "outputBuffer" => return Sym::Opaque,
            _ => {}
        }
        if let Some(i) = ATTRS.iter().position(|a| *a == name) {
            return Sym::Attr(i * 4);
        }
        if let Some(&b) = self.const_base.get(name) {
            return Sym::Const(b);
        }
        if let Some(o) = slot(CTX, name) {
            return Sym::Ctx(o);
        }
        if let Some(g) = self.module.globals.iter().find(|g| g.name == name) {
            if g.space == "tex" {
                return Sym::Texture(slot(MAT, name).unwrap_or(usize::MAX));
            }
        }
        if let Some(o) = slot(MAT, name) {
            return Sym::Mat(o);
        }
        Sym::Opaque
    }

    /// WGSL expression reading one 32-bit word of a symbol as u32.
    fn word(&self, s: Sym, off: usize) -> Result<String, Error> {
        let w = off / 4;
        Ok(match s {
            Sym::Payload => format!("pl[{w}]"),
            Sym::Ray => format!("ray[{w}]"),
            Sym::Distance => "bitcast<u32>(tdist)".into(),
            Sym::Attr(b) => format!("attr[{}]", b + w),
            Sym::Launch => format!("launch[{w}]"),
            Sym::Ctx(o) => format!("ctx[{}]", o + w),
            Sym::Mat(o) => format!("matp[mb + {}u]", o + w),
            Sym::Const(b) => format!("consts[{}]", b + w),
            Sym::Local(i) => format!("loc{i}[{w}]"),
            _ => return Err("read of an opaque symbol".into()),
        })
    }

    fn coroutine(&self) -> bool {
        self.kind == Kind::Closest && self.ray_type == 2
    }

    /// Emit the function; returns (frame local words, frame saved-register words) used.
    pub fn emit(&self, out: &mut String) -> Result<(usize, usize), Error> {
        let e = self
            .module
            .entries
            .iter()
            .find(|e| e.name == self.entry)
            .ok_or_else(|| format!("missing entry {}", self.entry))?;
        let fname = fn_name(self.prefix, self.entry, self.kind, 0);
        let plw = PAYLOAD_WORDS[self.ray_type];
        let co = self.coroutine();
        // nvopencc declares the payload arrays of nested traces as `.local`s.
        let mut all_locals = e.locals.clone();
        for g in &self.module.globals {
            if g.space == "local" {
                all_locals.push((g.name.clone(), g.size));
            }
        }
        let used: Vec<(String, usize)> = all_locals
            .into_iter()
            .filter(|(n, _)| {
                e.body.iter().any(
                    |s| matches!(s, Stmt::Ins(i) if i.args.iter().any(|a| a.contains(n.as_str()))),
                )
            })
            .collect();
        let locals: HashMap<String, usize> = used
            .iter()
            .enumerate()
            .map(|(i, (n, _))| (n.clone(), i))
            .collect();
        let mut loc_off = Vec::new();
        let mut loc_words = 0;
        for (_, size) in &used {
            loc_off.push(loc_words);
            loc_words += size.div_ceil(4).max(1);
        }
        // Registers.
        let mut regs: BTreeMap<String, char> = BTreeMap::new();
        for s in &e.body {
            if let Stmt::Ins(i) = s {
                for a in &i.args {
                    for r in regs_in(a) {
                        regs.insert(r.clone(), reg_type(&r));
                    }
                }
                if let Some((_, p)) = &i.pred {
                    regs.insert(p.clone(), 'p');
                }
            }
        }
        // Blocks: split at labels and after every _rt_trace call (resume points).
        let mut blocks: Vec<(Option<String>, Vec<Ins>)> = vec![(None, Vec::new())];
        for s in &e.body {
            match s {
                Stmt::Label(l) => {
                    if blocks.len() == 1 && blocks[0].1.is_empty() && blocks[0].0.is_none() {
                        blocks[0].0 = Some(l.clone());
                    } else {
                        blocks.push((Some(l.clone()), Vec::new()));
                    }
                }
                Stmt::Ins(i) => {
                    let is_trace =
                        i.op.starts_with("call") && i.args.iter().any(|a| a.trim() == "_rt_trace");
                    blocks.last_mut().unwrap().1.push(i.clone());
                    if is_trace {
                        blocks.push((None, Vec::new()));
                    }
                }
            }
        }
        let label_ix: HashMap<String, usize> = blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.0.clone().map(|l| (l, i)))
            .collect();
        // Successors and liveness (only needed to save registers across suspensions).
        let n = blocks.len();
        let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (bi, (_, ins)) in blocks.iter().enumerate() {
            let mut falls = true;
            for i in ins {
                if i.op.starts_with("bra") {
                    succ[bi].push(*label_ix.get(i.args[0].as_str()).ok_or("unknown label")?);
                    if i.pred.is_none() {
                        falls = false;
                        break;
                    }
                }
                if i.op == "ret"
                    || i.op == "exit"
                    || (i.op.starts_with("call")
                        && i.args.iter().any(|a| {
                            a.contains("_rt_ignore_intersection") || a.contains("_rt_terminate_ray")
                        }))
                {
                    falls = false;
                    break;
                }
            }
            if falls && bi + 1 < n {
                succ[bi].push(bi + 1);
            }
        }
        let mut live_in: Vec<std::collections::BTreeSet<String>> = vec![Default::default(); n];
        if co {
            let (mut uses, mut defs) = (Vec::new(), Vec::new());
            for (_, ins) in &blocks {
                let (mut u, mut d) = (
                    std::collections::BTreeSet::new(),
                    std::collections::BTreeSet::new(),
                );
                for i in ins {
                    let (iu, id) = uses_defs(i);
                    for r in iu {
                        if !d.contains(&r) {
                            u.insert(r);
                        }
                    }
                    for r in id {
                        d.insert(r);
                    }
                }
                uses.push(u);
                defs.push(d);
            }
            loop {
                let mut changed = false;
                for b in (0..n).rev() {
                    let mut out_set = std::collections::BTreeSet::new();
                    for &s in &succ[b] {
                        out_set.extend(live_in[s].iter().cloned());
                    }
                    let mut inn = uses[b].clone();
                    for r in out_set {
                        if !defs[b].contains(&r) {
                            inn.insert(r);
                        }
                    }
                    if inn != live_in[b] {
                        live_in[b] = inn;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
        }
        // Signature and prologue.
        match self.kind {
            Kind::RayGen => writeln!(out, "fn {fname}(launch: vec2<u32>) -> vec4<f32> {{")?,
            Kind::Closest if co => writeln!(out, "fn {fname}(fr: ptr<function, Frame>) -> u32 {{")?,
            Kind::Miss | Kind::Closest => writeln!(
                out,
                "fn {fname}(pl_in: array<u32, {plw}>, mb: u32) -> array<u32, {plw}> {{"
            )?,
            Kind::AnyHit => writeln!(
                out,
                "fn {fname}(pl_in: array<u32, {plw}>, mb: u32) -> AH{plw} {{"
            )?,
        }
        if co {
            writeln!(
                out,
                "  var pl = (*fr).pl; let ray = (*fr).ray; let attr = (*fr).attr; let tdist = (*fr).t; let mb = (*fr).mb;"
            )?;
        } else if self.kind != Kind::RayGen {
            writeln!(out, "  var pl = pl_in;")?;
            writeln!(
                out,
                "  let ray = h_ray; let attr = h_attr; let tdist = h_t;"
            )?;
        } else {
            writeln!(
                out,
                "  var pl: array<u32, 1>; var out_color = vec4<f32>(0.0);"
            )?;
            writeln!(
                out,
                "  let ray = h_ray; let attr = h_attr; let tdist = h_t;"
            )?;
        }
        for (i, (_, size)) in used.iter().enumerate() {
            let w = size.div_ceil(4).max(1);
            if co {
                writeln!(
                    out,
                    "  var loc{i}: array<u32, {w}>; for (var k = 0u; k < {w}u; k++) {{ loc{i}[k] = (*fr).loc[{}u + k]; }}",
                    loc_off[i]
                )?;
            } else {
                writeln!(out, "  var loc{i}: array<u32, {w}>;")?;
            }
        }
        for (r, t) in &regs {
            let ty = match t {
                'f' => "f32",
                'p' => "bool",
                _ => "u32",
            };
            writeln!(out, "  var {}: {ty};", reg(r))?;
        }
        let store_locals = |out: &mut String| -> Result<(), Error> {
            for (i, (_, size)) in used.iter().enumerate() {
                let w = size.div_ceil(4).max(1);
                write!(
                    out,
                    "for (var k = 0u; k < {w}u; k++) {{ (*fr).loc[{}u + k] = loc{i}[k]; }} ",
                    loc_off[i]
                )?;
            }
            Ok(())
        };
        let mut saved_words = 0;
        let dispatch = co
            || blocks
                .iter()
                .any(|b| b.1.iter().any(|i| i.op.starts_with("bra")));
        let mut st = State {
            symregs: HashMap::new(),
            consts: HashMap::new(),
        };
        let ret = match self.kind {
            Kind::RayGen => "return out_color;".to_string(),
            Kind::AnyHit => format!("return AH{plw}(pl, 0u);"),
            Kind::Closest if co => "(*fr).pl = pl; return 0u;".to_string(),
            _ => "return pl;".to_string(),
        };
        if dispatch {
            if co {
                writeln!(out, "  var pc: u32 = (*fr).pc;")?;
                // Restore registers live into resume blocks.
                writeln!(out, "  switch pc {{")?;
                for (bi, (_, ins)) in blocks.iter().enumerate() {
                    if bi == 0
                        || !blocks[bi - 1]
                            .1
                            .last()
                            .map(|i| {
                                i.op.starts_with("call")
                                    && i.args.iter().any(|a| a.trim() == "_rt_trace")
                            })
                            .unwrap_or(false)
                    {
                        continue;
                    }
                    let _ = ins;
                    write!(out, "    case {bi}u: {{ ")?;
                    for (k, r) in live_in[bi].iter().enumerate() {
                        let v = match reg_type(r) {
                            'f' => format!("bitcast<f32>((*fr).saved[{k}])"),
                            'p' => format!("(*fr).saved[{k}] != 0u"),
                            _ => format!("(*fr).saved[{k}]"),
                        };
                        write!(out, "{} = {v}; ", reg(r))?;
                    }
                    writeln!(out, "}}")?;
                }
                writeln!(out, "    default: {{}}\n  }}")?;
            } else {
                writeln!(out, "  var pc: u32 = 0u;")?;
            }
            writeln!(out, "  loop {{\n    switch pc {{")?;
        }
        for (bi, (_, ins)) in blocks.iter().enumerate() {
            let ind = if dispatch { "        " } else { "  " };
            if dispatch {
                writeln!(out, "      case {bi}u: {{")?;
            }
            let mut terminated = false;
            for i in ins {
                if i.op.starts_with("bra") {
                    let target = *label_ix
                        .get(i.args[0].as_str())
                        .ok_or_else(|| format!("unknown label {}", i.args[0]))?;
                    match &i.pred {
                        None => {
                            writeln!(out, "{ind}pc = {target}u; break;")?;
                            terminated = true;
                        }
                        Some((neg, p)) => {
                            let c = if *neg { format!("!{}", reg(p)) } else { reg(p) };
                            writeln!(out, "{ind}if ({c}) {{ pc = {target}u; break; }}")?;
                        }
                    }
                    if terminated {
                        break;
                    }
                    continue;
                }
                if i.op == "ret" || i.op == "exit" {
                    writeln!(out, "{ind}{ret}")?;
                    terminated = true;
                    break;
                }
                if co && i.op.starts_with("call") && i.args.iter().any(|a| a.trim() == "_rt_trace")
                {
                    let ins_args = split_args(
                        i.args
                            .last()
                            .unwrap()
                            .trim_matches(|c| c == '(' || c == ')'),
                    );
                    let rt = st
                        .consts
                        .get(ins_args[7].trim_start_matches('%'))
                        .copied()
                        .ok_or("ray type of _rt_trace is not constant")?;
                    if rt == 2 {
                        // Suspend: save live registers, payload, locals; request the trace.
                        let preg = ins_args[10].trim_start_matches('%');
                        let psym = st
                            .symregs
                            .get(preg)
                            .cloned()
                            .ok_or("payload of _rt_trace is not a local")?;
                        let Sym::Local(li) = self.symbol(&psym, &locals) else {
                            return Err("payload is not a local array".into());
                        };
                        let resume = bi + 1;
                        let mut code = String::new();
                        for (k, r) in live_in[resume].iter().enumerate() {
                            let v = match reg_type(r) {
                                'f' => format!("bitcast<u32>({})", reg(r)),
                                'p' => format!("select(0u, 1u, {})", reg(r)),
                                _ => reg(r),
                            };
                            write!(code, "(*fr).saved[{k}] = {v}; ")?;
                        }
                        saved_words = saved_words.max(live_in[resume].len());
                        let f: Vec<String> = (1..7)
                            .map(|k| self.src(&ins_args[k], 'f', &st))
                            .collect::<Result<_, _>>()?;
                        write!(
                            code,
                            "(*fr).req = array<f32, 8>({}, {}, {}, {}, {}, {}, {}, {}); ",
                            f[0],
                            f[1],
                            f[2],
                            f[3],
                            f[4],
                            f[5],
                            self.src(&ins_args[8], 'f', &st)?,
                            self.src(&ins_args[9], 'f', &st)?
                        )?;
                        write!(
                            code,
                            "(*fr).req_local = {}u; (*fr).pl = pl; (*fr).pc = {resume}u; ",
                            loc_off[li]
                        )?;
                        store_locals(&mut code)?;
                        code.push_str("return 1u;");
                        writeln!(out, "{ind}{code}")?;
                        terminated = true;
                        break;
                    }
                }
                let code = self.lower(i, &locals, &mut st, plw)?;
                if let Some((neg, p)) = &i.pred {
                    let c = if *neg { format!("!{}", reg(p)) } else { reg(p) };
                    writeln!(out, "{ind}if ({c}) {{ {code} }}")?;
                } else if !code.is_empty() {
                    writeln!(out, "{ind}{code}")?;
                }
                if code.starts_with("return") {
                    terminated = true;
                    break;
                }
            }
            if dispatch {
                if !terminated {
                    if bi + 1 < blocks.len() {
                        writeln!(out, "{ind}pc = {}u; break;", bi + 1)?;
                    } else {
                        writeln!(out, "{ind}{ret}")?;
                    }
                }
                writeln!(out, "      }}")?;
            } else if !terminated && bi + 1 == blocks.len() {
                writeln!(out, "  {ret}")?;
            }
        }
        if dispatch {
            writeln!(out, "      default: {{ {ret} }}\n    }}\n  }}\n  {ret}")?;
        }
        writeln!(out, "}}\n")?;
        Ok((if co { loc_words } else { 0 }, saved_words))
    }

    fn src(&self, a: &str, want: char, st: &State) -> Result<String, Error> {
        let a = a.trim();
        if let Some(r) = a.strip_prefix('%') {
            if r == "clock" {
                return Ok(if want == 'f' {
                    "0.0".into()
                } else {
                    "0u".into()
                });
            }
            let have = reg_type(r);
            let v = reg(r);
            return Ok(match (have, want) {
                (h, w) if h == w => v,
                ('f', 'u') => format!("bitcast<u32>({v})"),
                ('u', 'f') => format!("bitcast<f32>({v})"),
                ('u', 'i') => format!("bitcast<i32>({v})"),
                ('f', 'i') => format!("bitcast<i32>({v})"),
                ('p', _) => format!("select(0u, 1u, {v})"),
                _ => return Err(format!("operand {a} as {want}").into()),
            });
        }
        let _ = st;
        let bits = imm_u32(a).ok_or_else(|| format!("bad operand {a}"))?;
        Ok(match want {
            'f' => {
                if a.starts_with("0f") {
                    f32_lit(bits)
                } else {
                    format!("{}.0", a)
                }
            }
            'i' => format!("i32({}i)", bits as i32),
            _ => format!("{bits}u"),
        })
    }

    fn dst(&self, a: &str) -> String {
        reg(a)
    }

    /// Assign `expr` (of type `have`) to register `d`, converting if the register class differs.
    fn assign(&self, d: &str, expr: String, have: char) -> String {
        let dt = reg_type(d.trim_start_matches('%'));
        let e = match (have, dt) {
            (h, t) if h == t => expr,
            ('u', 'f') => format!("bitcast<f32>({expr})"),
            ('f', 'u') => format!("bitcast<u32>({expr})"),
            ('i', 'u') => format!("bitcast<u32>({expr})"),
            ('i', 'f') => format!("bitcast<f32>({expr})"),
            _ => expr,
        };
        format!("{} = {e};", self.dst(d))
    }

    fn addr(
        &self,
        a: &str,
        locals: &HashMap<String, usize>,
        st: &State,
    ) -> Result<(Option<Sym>, Option<String>, usize), Error> {
        let a = a.trim().trim_start_matches('[').trim_end_matches(']');
        let (base, off) = match a.split_once('+') {
            Some((b, o)) => (
                b.trim(),
                o.trim()
                    .parse::<i64>()
                    .map_err(|_| format!("bad offset {a}"))? as usize,
            ),
            None => (a, 0usize),
        };
        if let Some(r) = base.strip_prefix('%') {
            if let Some(s) = st.symregs.get(r) {
                return Ok((Some(self.symbol(s, locals)), None, off));
            }
            return Ok((None, Some(reg(r)), off));
        }
        Ok((Some(self.symbol(base, locals)), None, off))
    }

    fn lower(
        &self,
        i: &Ins,
        locals: &HashMap<String, usize>,
        st: &mut State,
        plw: usize,
    ) -> Result<String, Error> {
        let parts: Vec<&str> = i.op.split('.').collect();
        let base = parts[0];
        let ty = *parts.last().unwrap();
        let tc = match ty {
            "f32" => 'f',
            "s32" => 'i',
            "pred" => 'p',
            _ => 'u',
        };
        let a = &i.args;
        let bin = |op: &str| -> Result<String, Error> {
            if tc == 'i' {
                let e = format!(
                    "({} {op} {})",
                    self.src(&a[1], 'i', st)?,
                    self.src(&a[2], 'i', st)?
                );
                Ok(self.assign(&a[0], e, 'i'))
            } else {
                let w = if tc == 'f' { 'f' } else { 'u' };
                let e = format!(
                    "({} {op} {})",
                    self.src(&a[1], w, st)?,
                    self.src(&a[2], w, st)?
                );
                Ok(self.assign(&a[0], e, w))
            }
        };
        let un = |f: &str| -> Result<String, Error> {
            let w = if tc == 'f' {
                'f'
            } else if tc == 'i' {
                'i'
            } else {
                'u'
            };
            Ok(self.assign(&a[0], format!("{f}({})", self.src(&a[1], w, st)?), w))
        };
        Ok(match base {
            "mov" => {
                let s = a[1].trim();
                if !s.starts_with('%') && imm_u32(s).is_none() {
                    // Address of a symbol.
                    let r = a[0].trim_start_matches('%').to_string();
                    st.symregs.insert(r.clone(), s.to_string());
                    if let Sym::Const(b) = self.symbol(s, locals) {
                        return Ok(self.assign(&a[0], format!("{}u", b * 4), 'u'));
                    }
                    return Ok(self.assign(&a[0], "0u".into(), 'u'));
                }
                if let Some(r) = s.strip_prefix('%') {
                    let d = a[0].trim_start_matches('%').to_string();
                    if let Some(sym) = st.symregs.get(r).cloned() {
                        st.symregs.insert(d.clone(), sym);
                    } else {
                        st.symregs.remove(&d);
                    }
                    if let Some(c) = st.consts.get(r).copied() {
                        st.consts.insert(d, c);
                    }
                } else if let Some(v) = imm_u32(s) {
                    st.consts
                        .insert(a[0].trim_start_matches('%').to_string(), v);
                }
                let dt = reg_type(a[0].trim_start_matches('%'));
                let have = if s.starts_with('%') {
                    reg_type(&s[1..])
                } else {
                    dt
                };
                let want = if have == 'p' { 'p' } else { dt };
                if s.starts_with('%') {
                    self.assign(&a[0], self.src(s, have, st)?, have)
                } else {
                    self.assign(&a[0], self.src(s, want, st)?, want)
                }
            }
            "add" => bin("+")?,
            "sub" => bin("-")?,
            "mul" => {
                if parts.contains(&"hi") || parts.contains(&"wide") {
                    return Err(format!("unsupported {}", i.op).into());
                }
                bin("*")?
            }
            "div" => bin("/")?,
            "rem" => bin("%")?,
            "and" => bin("&")?,
            "or" => bin("|")?,
            "xor" => bin("^")?,
            "shl" => {
                let e = format!(
                    "({} << ({} & 31u))",
                    self.src(&a[1], 'u', st)?,
                    self.src(&a[2], 'u', st)?
                );
                self.assign(&a[0], e, 'u')
            }
            "shr" => {
                if tc == 'i' {
                    let e = format!(
                        "({} >> ({} & 31u))",
                        self.src(&a[1], 'i', st)?,
                        self.src(&a[2], 'u', st)?
                    );
                    self.assign(&a[0], e, 'i')
                } else {
                    let e = format!(
                        "({} >> ({} & 31u))",
                        self.src(&a[1], 'u', st)?,
                        self.src(&a[2], 'u', st)?
                    );
                    self.assign(&a[0], e, 'u')
                }
            }
            "min" | "max" => {
                let w = if tc == 'f' {
                    'f'
                } else if tc == 'i' {
                    'i'
                } else {
                    'u'
                };
                let e = format!(
                    "{base}({}, {})",
                    self.src(&a[1], w, st)?,
                    self.src(&a[2], w, st)?
                );
                self.assign(&a[0], e, w)
            }
            "mad" | "fma" => {
                let w = if tc == 'f' {
                    'f'
                } else if tc == 'i' {
                    'i'
                } else {
                    'u'
                };
                let e = format!(
                    "({} * {} + {})",
                    self.src(&a[1], w, st)?,
                    self.src(&a[2], w, st)?,
                    self.src(&a[3], w, st)?
                );
                self.assign(&a[0], e, w)
            }
            "neg" => {
                let w = if tc == 'f' { 'f' } else { 'i' };
                self.assign(&a[0], format!("(-{})", self.src(&a[1], w, st)?), w)
            }
            "not" => self.assign(&a[0], format!("(~{})", self.src(&a[1], 'u', st)?), 'u'),
            "abs" => un("abs")?,
            "sqrt" => un("sqrt")?,
            "rsqrt" => un("inverseSqrt")?,
            "sin" => un("sin")?,
            "cos" => un("cos")?,
            "ex2" => un("exp2")?,
            "lg2" => un("log2")?,
            "rcp" => self.assign(&a[0], format!("(1.0 / {})", self.src(&a[1], 'f', st)?), 'f'),
            "cvt" => {
                // cvt[.rnd].dst.src
                let dt = parts[parts.len() - 2];
                let stype = parts[parts.len() - 1];
                let s = match stype {
                    "f32" => self.src(&a[1], 'f', st)?,
                    "s32" => self.src(&a[1], 'i', st)?,
                    _ => self.src(&a[1], 'u', st)?,
                };
                match dt {
                    "f32" => self.assign(&a[0], format!("f32({s})"), 'f'),
                    "s32" => self.assign(&a[0], format!("i32({s})"), 'i'),
                    "u32" => self.assign(&a[0], format!("u32({s})"), 'u'),
                    _ => return Err(format!("unsupported {}", i.op).into()),
                }
            }
            "setp" | "set" => {
                let cmp = parts[1];
                let stype = if base == "set" { parts[3] } else { ty };
                let w = match stype {
                    "f32" => 'f',
                    "s32" => 'i',
                    _ => 'u',
                };
                let op = match cmp.trim_end_matches('u') {
                    "eq" => "==",
                    "ne" => "!=",
                    "lt" | "lo" => "<",
                    "le" | "ls" => "<=",
                    "gt" | "hi" => ">",
                    "ge" | "hs" => ">=",
                    _ => return Err(format!("unsupported compare {cmp}").into()),
                };
                let (x, y) = (self.src(&a[1], w, st)?, self.src(&a[2], w, st)?);
                let unordered = w == 'f' && cmp.len() == 3 && cmp.ends_with('u') && cmp != "neu";
                let c = if unordered {
                    format!("(({x} {op} {y}) || ({x} != {x}) || ({y} != {y}))")
                } else {
                    format!("({x} {op} {y})")
                };
                if base == "setp" {
                    format!("{} = {c};", self.dst(&a[0]))
                } else {
                    self.assign(&a[0], format!("select(0u, 0xffffffffu, {c})"), 'u')
                }
            }
            "selp" => {
                let w = if tc == 'f' { 'f' } else { 'u' };
                let e = format!(
                    "select({}, {}, {})",
                    self.src(&a[2], w, st)?,
                    self.src(&a[1], w, st)?,
                    self.src(&a[3], 'p', st)?
                );
                self.assign(&a[0], e, w)
            }
            "slct" => return Err("slct unsupported".into()),
            "ld" => {
                let space = parts[1];
                let vec = parts
                    .iter()
                    .find_map(|p| p.strip_prefix('v'))
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(1);
                let dsts: Vec<String> = if vec > 1 {
                    a[0].trim_matches(|c| c == '{' || c == '}')
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .collect()
                } else {
                    vec![a[0].clone()]
                };
                let (sym, regaddr, off) = self.addr(&a[1], locals, st)?;
                let mut code = String::new();
                for (k, d) in dsts.iter().enumerate() {
                    if d == "_" {
                        continue;
                    }
                    let w = match (sym, &regaddr) {
                        (Some(s), _) => self.word(s, off + 4 * k)?,
                        (None, Some(r)) if space == "const" => {
                            format!("consts[({r} + {}u) / 4u]", off + 4 * k)
                        }
                        _ => return Err(format!("unsupported load {} {}", i.op, a[1]).into()),
                    };
                    code.push_str(&self.assign(d, w, 'u'));
                    code.push(' ');
                }
                code
            }
            "st" => {
                let vec = parts
                    .iter()
                    .find_map(|p| p.strip_prefix('v'))
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(1);
                let srcs: Vec<String> = if vec > 1 {
                    a[1].trim_matches(|c| c == '{' || c == '}')
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .collect()
                } else {
                    vec![a[1].clone()]
                };
                let (sym, regaddr, off) = self.addr(&a[0], locals, st)?;
                let mut code = String::new();
                for (k, s) in srcs.iter().enumerate() {
                    let v = self.src(s, 'u', st)?;
                    let w = (off + 4 * k) / 4;
                    match (sym, &regaddr) {
                        (Some(Sym::Payload), _) => {
                            if w < plw {
                                write!(code, "pl[{w}] = {v}; ")?;
                            }
                        }
                        (Some(Sym::Local(li)), _) => write!(code, "loc{li}[{w}] = {v}; ")?,
                        (None, Some(_)) if self.kind == Kind::RayGen => {
                            let c = ["x", "y", "z", "w"][w.min(3)];
                            write!(code, "out_color.{c} = bitcast<f32>({v}); ")?;
                        }
                        _ => return Err(format!("unsupported store {} {}", i.op, a[0]).into()),
                    }
                }
                code
            }
            "tex" => {
                let dsts: Vec<String> = a[0]
                    .trim_matches(|c| c == '{' || c == '}')
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .collect();
                let inner = a[1].trim_matches(|c| c == '[' || c == ']');
                let (tex, coords) = inner.split_once(',').ok_or("bad tex operand")?;
                let cs: Vec<&str> = coords
                    .trim()
                    .trim_matches(|c| c == '{' || c == '}')
                    .split(',')
                    .map(|s| s.trim())
                    .collect();
                let slotw =
                    slot(MAT, tex.trim()).ok_or_else(|| format!("unknown texture {tex}"))?;
                let mut code = format!(
                    "{{ let tx = tex2d(matp[mb + {slotw}u], {}, {}); ",
                    self.src(cs[0], 'f', st)?,
                    self.src(cs[1], 'f', st)?
                );
                for (k, d) in dsts.iter().enumerate() {
                    if d != "_" {
                        code.push_str(&self.assign(d, format!("tx[{k}]"), 'f'));
                        code.push(' ');
                    }
                }
                code.push('}');
                code
            }
            "call" => self.call(i, locals, st, plw)?,
            _ => return Err(format!("unsupported instruction {}", i.op).into()),
        })
    }

    fn call(
        &self,
        i: &Ins,
        locals: &HashMap<String, usize>,
        st: &mut State,
        plw: usize,
    ) -> Result<String, Error> {
        // call (outs), name, (ins)   or   call name, (ins)
        let a = &i.args;
        let (outs, name, ins): (Vec<String>, String, Vec<String>) = if a[0].starts_with('(') {
            (
                split_args(a[0].trim_matches(|c| c == '(' || c == ')')),
                a[1].clone(),
                a.get(2)
                    .map(|s| split_args(s.trim_matches(|c| c == '(' || c == ')')))
                    .unwrap_or_default(),
            )
        } else {
            (
                Vec::new(),
                a[0].clone(),
                a.get(1)
                    .map(|s| split_args(s.trim_matches(|c| c == '(' || c == ')')))
                    .unwrap_or_default(),
            )
        };
        let name = name.trim();
        Ok(match name {
            "_ZN5optix16rt_undefined_useEi" => String::new(),
            "_rt_buffer_get_size" => {
                let w = slot(CTX, "__launch_w").unwrap();
                let mut c = self.assign(&outs[0], format!("ctx[{w}]"), 'u');
                c.push_str(&self.assign(&outs[1], format!("ctx[{}]", w + 1), 'u'));
                for o in &outs[2..] {
                    c.push_str(&self.assign(o, "1u".into(), 'u'));
                }
                c
            }
            "_rt_buffer_get" => self.assign(&outs[0], "0u".into(), 'u'),
            "_rt_transform_tuple" => {
                let mut c = String::new();
                for (k, o) in outs.iter().enumerate() {
                    c.push_str(&self.assign(o, self.src(&ins[k + 1], 'f', st)?, 'f'));
                }
                c
            }
            "_rt_ignore_intersection" => format!("return AH{plw}(pl, 1u);"),
            "_rt_terminate_ray" => format!("return AH{plw}(pl, 2u);"),
            "_rt_trace" => {
                let rt_reg = ins[7].trim_start_matches('%');
                let ray_type = st
                    .consts
                    .get(rt_reg)
                    .copied()
                    .ok_or("ray type of _rt_trace is not constant")?
                    as usize;
                let preg = ins[10].trim_start_matches('%');
                let psym = st
                    .symregs
                    .get(preg)
                    .cloned()
                    .ok_or("payload of _rt_trace is not a local")?;
                let Sym::Local(li) = self.symbol(&psym, locals) else {
                    return Err("payload is not a local array".into());
                };
                let fname = match ray_type {
                    0 => "trace_r0",
                    1 => "trace_r1",
                    _ => "trace_r2",
                };
                let w = PAYLOAD_WORDS[ray_type];
                let f: Vec<String> = (1..7)
                    .map(|k| self.src(&ins[k], 'f', st))
                    .collect::<Result<_, _>>()?;
                let (tmin, tmax) = (self.src(&ins[8], 'f', st)?, self.src(&ins[9], 'f', st)?);
                let mut c = format!(
                    "{{ var tp: array<u32, {w}>; for (var k = 0u; k < {w}u; k++) {{ tp[k] = loc{li}[k]; }} "
                );
                write!(
                    c,
                    "tp = {fname}(vec3<f32>({}, {}, {}), vec3<f32>({}, {}, {}), {tmin}, {tmax}, tp); ",
                    f[0], f[1], f[2], f[3], f[4], f[5]
                )?;
                write!(
                    c,
                    "for (var k = 0u; k < {w}u; k++) {{ loc{li}[k] = tp[k]; }} }}"
                )?;
                c
            }
            other => return Err(format!("unsupported call {other}").into()),
        })
    }
}

fn regs_in(a: &str) -> Vec<String> {
    let mut v = Vec::new();
    for tok in a.split(|c: char| !(c.is_alphanumeric() || c == '%' || c == '_')) {
        if let Some(r) = tok.strip_prefix('%') {
            if !r.is_empty() && r != "clock" && r.chars().next().unwrap().is_alphabetic() {
                v.push(r.to_string());
            }
        }
    }
    v
}

/// Registers read and written by one instruction.
fn uses_defs(i: &Ins) -> (Vec<String>, Vec<String>) {
    let mut uses = Vec::new();
    let mut defs = Vec::new();
    if let Some((_, p)) = &i.pred {
        uses.push(p.clone());
    }
    let base = i.op.split('.').next().unwrap_or("");
    match base {
        "st" | "bra" => {
            for a in &i.args {
                uses.extend(regs_in(a));
            }
        }
        "call" => {
            for (k, a) in i.args.iter().enumerate() {
                if k == 0 && a.starts_with('(') {
                    defs.extend(regs_in(a));
                } else {
                    uses.extend(regs_in(a));
                }
            }
        }
        _ => {
            for (k, a) in i.args.iter().enumerate() {
                if k == 0 {
                    defs.extend(regs_in(a));
                } else {
                    uses.extend(regs_in(a));
                }
            }
        }
    }
    (uses, defs)
}

struct State {
    symregs: HashMap<String, String>,
    consts: HashMap<String, u32>,
}

pub fn fn_name(prefix: &str, entry: &str, kind: Kind, depth: usize) -> String {
    let short: String = entry
        .trim_start_matches("_Z")
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_end_matches('v')
        .to_string();
    match kind {
        Kind::Closest | Kind::AnyHit | Kind::Miss if depth > 0 => {
            format!("{prefix}_{short}_d{depth}")
        }
        _ => format!("{prefix}_{short}"),
    }
}

/// Program names per ray type from an RTFx technique string.
#[derive(Default, Debug, Clone)]
pub struct Technique {
    pub closest: [Option<String>; 3],
    pub any: [Option<String>; 3],
    pub miss: [Option<String>; 3],
    pub raygen: Vec<String>,
}

pub fn technique(t: &str, m: &Module) -> Technique {
    let mut out = Technique::default();
    let mangled = |n: &str| -> String {
        m.entries
            .iter()
            .find(|e| {
                e.name
                    .trim_start_matches("_Z")
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .trim_end_matches('v')
                    == n
            })
            .map(|e| e.name.clone())
            .unwrap_or_default()
    };
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        let head = rest[..i].trim();
        let j = rest[i..].find('}').map(|j| i + j).unwrap_or(rest.len());
        let body = &rest[i + 1..j];
        let num: usize = head
            .split_whitespace()
            .last()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        for kv in body.split(';') {
            let Some((k, v)) = kv.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), mangled(v.trim()));
            if head.starts_with("raytype") {
                match k {
                    "ClosestHitProgram" => out.closest[num] = Some(v),
                    "AnyHitProgram" => out.any[num] = Some(v),
                    "MissProgram" => out.miss[num] = Some(v),
                    _ => {}
                }
            } else if k == "RayGenerationProgram" {
                if out.raygen.len() <= num {
                    out.raygen.resize(num + 1, String::new());
                }
                out.raygen[num] = v;
            }
        }
        rest = &rest[j + 1..];
    }
    out
}
