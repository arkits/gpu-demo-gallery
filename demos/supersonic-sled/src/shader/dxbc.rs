//! DXBC containers and Shader Model 4/5 token streams, as fxc wrote them into the
//! `.bin` caches shipped next to each `.vsh`/`.psh` (`[u32 srclen][u32 dxbclen] src dxbc`).

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prog {
    Ps,
    Vs,
    Gs,
    Hs,
    Ds,
    Cs,
}

/// Opcode names in D3D10_SB/D3D11_SB numbering (index = opcode).
pub const OPS: &[&str] = &[
    "add",
    "and",
    "break",
    "breakc",
    "call",
    "callc",
    "case",
    "continue",
    "continuec",
    "cut",
    "default",
    "deriv_rtx",
    "deriv_rty",
    "discard",
    "div",
    "dp2",
    "dp3",
    "dp4",
    "else",
    "emit",
    "emitthencut",
    "endif",
    "endloop",
    "endswitch",
    "eq",
    "exp",
    "frc",
    "ftoi",
    "ftou",
    "ge",
    "iadd",
    "if",
    "ieq",
    "ige",
    "ilt",
    "imad",
    "imax",
    "imin",
    "imul",
    "ine",
    "ineg",
    "ishl",
    "ishr",
    "itof",
    "label",
    "ld",
    "ld_ms",
    "log",
    "loop",
    "lt",
    "mad",
    "min",
    "max",
    "customdata",
    "mov",
    "movc",
    "mul",
    "ne",
    "nop",
    "not",
    "or",
    "resinfo",
    "ret",
    "retc",
    "round_ne",
    "round_ni",
    "round_pi",
    "round_z",
    "rsq",
    "sample",
    "sample_c",
    "sample_c_lz",
    "sample_l",
    "sample_d",
    "sample_b",
    "sqrt",
    "switch",
    "sincos",
    "udiv",
    "ult",
    "uge",
    "umul",
    "umad",
    "umax",
    "umin",
    "ushr",
    "utof",
    "xor",
    "dcl_resource",
    "dcl_constantbuffer",
    "dcl_sampler",
    "dcl_index_range",
    "dcl_gs_output_topology",
    "dcl_gs_input_primitive",
    "dcl_max_output_vertex_count",
    "dcl_input",
    "dcl_input_sgv",
    "dcl_input_siv",
    "dcl_input_ps",
    "dcl_input_ps_sgv",
    "dcl_input_ps_siv",
    "dcl_output",
    "dcl_output_sgv",
    "dcl_output_siv",
    "dcl_temps",
    "dcl_indexable_temp",
    "dcl_global_flags",
    "reserved0",
    "lod",
    "gather4",
    "sample_pos",
    "sample_info",
    "reserved1",
    "hs_decls",
    "hs_control_point_phase",
    "hs_fork_phase",
    "hs_join_phase",
    "emit_stream",
    "cut_stream",
    "emitthencut_stream",
    "interface_call",
    "bufinfo",
    "deriv_rtx_coarse",
    "deriv_rtx_fine",
    "deriv_rty_coarse",
    "deriv_rty_fine",
    "gather4_c",
    "gather4_po",
    "gather4_po_c",
    "rcp",
    "f32tof16",
    "f16tof32",
    "uaddc",
    "usubb",
    "countbits",
    "firstbit_hi",
    "firstbit_lo",
    "firstbit_shi",
    "ubfe",
    "ibfe",
    "bfi",
    "bfrev",
    "swapc",
    "dcl_stream",
    "dcl_function_body",
    "dcl_function_table",
    "dcl_interface",
    "dcl_input_control_point_count",
    "dcl_output_control_point_count",
    "dcl_tessellator_domain",
    "dcl_tessellator_partitioning",
    "dcl_tessellator_output_primitive",
    "dcl_hs_max_tessfactor",
    "dcl_hs_fork_phase_instance_count",
    "dcl_hs_join_phase_instance_count",
    "dcl_thread_group",
    "dcl_uav_typed",
    "dcl_uav_raw",
    "dcl_uav_structured",
    "dcl_tgsm_raw",
    "dcl_tgsm_structured",
    "dcl_resource_raw",
    "dcl_resource_structured",
    "ld_uav_typed",
    "store_uav_typed",
    "ld_raw",
    "store_raw",
    "ld_structured",
    "store_structured",
];

/// Operand types.
pub mod ot {
    pub const TEMP: u32 = 0;
    pub const INPUT: u32 = 1;
    pub const OUTPUT: u32 = 2;
    pub const INDEXABLE_TEMP: u32 = 3;
    pub const IMM32: u32 = 4;
    pub const SAMPLER: u32 = 6;
    pub const RESOURCE: u32 = 7;
    pub const CONSTANT_BUFFER: u32 = 8;
    pub const IMMEDIATE_CONSTANT_BUFFER: u32 = 9;
    pub const OUTPUT_DEPTH: u32 = 12;
    pub const NULL: u32 = 13;
}

#[derive(Clone, Debug)]
pub enum Index {
    Imm(u32),
    /// `imm + operand` (the operand selects one component).
    Rel(u32, Box<Operand>),
}

#[derive(Clone, Debug)]
pub struct Operand {
    pub ty: u32,
    /// 0, 1 or 4 components.
    pub ncomp: u32,
    /// Destination write mask (bit per component); 0xf for sources.
    pub mask: u32,
    /// Source swizzle (component per output position).
    pub swz: [u8; 4],
    pub idx: Vec<Index>,
    pub imm: [u32; 4],
    pub neg: bool,
    pub abs: bool,
}

impl Operand {
    pub fn reg(&self) -> u32 {
        match self.idx.first() {
            Some(Index::Imm(i)) => *i,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Instr {
    pub op: u32,
    pub name: &'static str,
    /// Opcode-specific control bits (11..23).
    pub ctrl: u32,
    pub sat: bool,
    /// `_nz` (true) or `_z` (false) for conditional instructions.
    pub nz: bool,
    pub offsets: Option<[i32; 3]>,
    pub ops: Vec<Operand>,
    /// Extra raw tokens for declarations (after the operand).
    pub extra: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct SigElem {
    pub name: String,
    pub index: u32,
    pub sv: u32,
    /// 1 uint, 2 sint, 3 float.
    pub ctype: u32,
    pub reg: u32,
    pub mask: u8,
    pub rw: u8,
}

impl SigElem {
    pub fn ncomp(&self) -> u32 {
        // Masks are contiguous from the first set bit.
        32 - (self.mask as u32).leading_zeros() - (self.mask as u32).trailing_zeros()
    }
    pub fn first(&self) -> u32 {
        (self.mask as u32).trailing_zeros()
    }
}

#[derive(Clone, Debug)]
pub struct CbVar {
    pub name: String,
    pub offset: u32,
    pub size: u32,
    /// D3D_SHADER_VARIABLE_CLASS: 0 scalar, 1 vector, 2 matrix rows, 3 matrix columns, 5 struct.
    pub class: u16,
    /// D3D_SHADER_VARIABLE_TYPE: 1 bool, 2 int, 3 float, 19 uint.
    pub vtype: u16,
    pub rows: u16,
    pub cols: u16,
    pub elems: u16,
    /// Bit 1 (2): used by the shader.
    pub flags: u32,
    pub default: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct CbDesc {
    pub name: String,
    pub size: u32,
    pub vars: Vec<CbVar>,
}

#[derive(Clone, Debug)]
pub struct BindDesc {
    pub name: String,
    /// D3D_SHADER_INPUT_TYPE: 0 cbuffer, 1 tbuffer, 2 texture, 3 sampler.
    pub ty: u32,
    pub ret: u32,
    /// D3D_SRV_DIMENSION: 1 buffer, 4 2d, 5 2d array, 8 3d, 9 cube.
    pub dim: u32,
    pub bind: u32,
    pub count: u32,
}

#[derive(Clone, Debug)]
pub struct Shader {
    pub prog: Prog,
    pub major: u32,
    pub minor: u32,
    pub ins: Vec<Instr>,
    pub isgn: Vec<SigElem>,
    pub osgn: Vec<SigElem>,
    pub pcsg: Vec<SigElem>,
    pub cbs: Vec<CbDesc>,
    pub binds: Vec<BindDesc>,
}

#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn err<T>(s: impl Into<String>) -> Result<T, Error> {
    Err(Error(s.into()))
}

fn u32_at(b: &[u8], o: usize) -> Result<u32, Error> {
    b.get(o..o + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| Error(format!("read past end at {o:#x}")))
}

fn u16_at(b: &[u8], o: usize) -> Result<u16, Error> {
    b.get(o..o + 2)
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| Error(format!("read past end at {o:#x}")))
}

fn cstr(b: &[u8], o: usize) -> Result<String, Error> {
    let s = b.get(o..).ok_or_else(|| Error("string offset".into()))?;
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    Ok(String::from_utf8_lossy(&s[..n]).into_owned())
}

/// The DXBC blob inside a shipped `.bin` (or a bare DXBC blob).
pub fn blob_from_bin(b: &[u8]) -> Result<&[u8], Error> {
    if b.starts_with(b"DXBC") {
        return Ok(b);
    }
    let src = u32_at(b, 0)? as usize;
    let len = u32_at(b, 4)? as usize;
    let o = 8 + src;
    match b.get(o..o + len) {
        Some(d) if d.starts_with(b"DXBC") => Ok(d),
        _ => err("no DXBC after the cached source"),
    }
}

/// The HLSL text cached in a `.bin` (what fxc compiled).
pub fn source_from_bin(b: &[u8]) -> Option<&str> {
    let src = u32_at(b, 0).ok()? as usize;
    std::str::from_utf8(b.get(8..8 + src)?).ok()
}

fn chunks(blob: &[u8]) -> Result<Vec<([u8; 4], &[u8])>, Error> {
    if !blob.starts_with(b"DXBC") {
        return err("not DXBC");
    }
    let n = u32_at(blob, 28)? as usize;
    let mut out = Vec::new();
    for i in 0..n {
        let o = u32_at(blob, 32 + 4 * i)? as usize;
        let tag: [u8; 4] = blob[o..o + 4].try_into().unwrap();
        let sz = u32_at(blob, o + 4)? as usize;
        out.push((tag, &blob[o + 8..o + 8 + sz]));
    }
    Ok(out)
}

fn parse_sig(d: &[u8]) -> Result<Vec<SigElem>, Error> {
    let n = u32_at(d, 0)? as usize;
    let mut v = Vec::new();
    for i in 0..n {
        let o = 8 + 24 * i;
        let name_off = u32_at(d, o)? as usize;
        v.push(SigElem {
            name: cstr(d, name_off)?,
            index: u32_at(d, o + 4)?,
            sv: u32_at(d, o + 8)?,
            ctype: u32_at(d, o + 12)?,
            reg: u32_at(d, o + 16)?,
            mask: d[o + 20],
            rw: d[o + 21],
        });
    }
    Ok(v)
}

fn parse_rdef(d: &[u8]) -> Result<(Vec<CbDesc>, Vec<BindDesc>), Error> {
    let ncb = u32_at(d, 0)? as usize;
    let cboff = u32_at(d, 4)? as usize;
    let nbind = u32_at(d, 8)? as usize;
    let bindoff = u32_at(d, 12)? as usize;
    let major = d[17];
    let mut binds = Vec::new();
    for i in 0..nbind {
        let o = bindoff + 32 * i;
        binds.push(BindDesc {
            name: cstr(d, u32_at(d, o)? as usize)?,
            ty: u32_at(d, o + 4)?,
            ret: u32_at(d, o + 8)?,
            dim: u32_at(d, o + 12)?,
            bind: u32_at(d, o + 20)?,
            count: u32_at(d, o + 24)?,
        });
    }
    let mut cbs = Vec::new();
    for i in 0..ncb {
        let o = cboff + 24 * i;
        let name = cstr(d, u32_at(d, o)? as usize)?;
        let nv = u32_at(d, o + 4)? as usize;
        let vo = u32_at(d, o + 8)? as usize;
        let size = u32_at(d, o + 12)?;
        let stride = if major >= 5 { 40 } else { 24 };
        let mut vars = Vec::new();
        for j in 0..nv {
            let p = vo + stride * j;
            let vname = cstr(d, u32_at(d, p)? as usize)?;
            let offset = u32_at(d, p + 4)?;
            let vsize = u32_at(d, p + 8)?;
            let flags = u32_at(d, p + 12)?;
            let t = u32_at(d, p + 16)? as usize;
            let def = u32_at(d, p + 20)? as usize;
            vars.push(CbVar {
                name: vname,
                offset,
                size: vsize,
                class: u16_at(d, t)?,
                vtype: u16_at(d, t + 2)?,
                rows: u16_at(d, t + 4)?,
                cols: u16_at(d, t + 6)?,
                elems: u16_at(d, t + 8)?,
                flags,
                default: if def != 0 {
                    d.get(def..def + vsize as usize).map(|s| s.to_vec())
                } else {
                    None
                },
            });
        }
        cbs.push(CbDesc { name, size, vars });
    }
    Ok((cbs, binds))
}

struct Toks<'a> {
    t: &'a [u32],
}

impl Toks<'_> {
    fn get(&self, p: usize) -> Result<u32, Error> {
        self.t
            .get(p)
            .copied()
            .ok_or_else(|| Error(format!("token {p} past end")))
    }

    fn operand(&self, p: &mut usize) -> Result<Operand, Error> {
        let t = self.get(*p)?;
        *p += 1;
        let nc = t & 3;
        let mode = (t >> 2) & 3;
        let mut o = Operand {
            ty: (t >> 12) & 0xff,
            ncomp: [0, 1, 4, 0][nc as usize],
            mask: 0xf,
            swz: [0, 1, 2, 3],
            idx: Vec::new(),
            imm: [0; 4],
            neg: false,
            abs: false,
        };
        if nc == 2 {
            match mode {
                0 => o.mask = (t >> 4) & 0xf,
                1 => {
                    let s = (t >> 4) & 0xff;
                    o.swz = [
                        (s & 3) as u8,
                        ((s >> 2) & 3) as u8,
                        ((s >> 4) & 3) as u8,
                        ((s >> 6) & 3) as u8,
                    ];
                }
                _ => {
                    let s = ((t >> 4) & 3) as u8;
                    o.swz = [s; 4];
                }
            }
        } else if nc == 1 {
            o.swz = [0; 4];
            o.mask = 1;
        }
        let mut ext = t & 0x8000_0000 != 0;
        while ext {
            let e = self.get(*p)?;
            *p += 1;
            if e & 0x3f == 1 {
                match (e >> 6) & 0xff {
                    1 => o.neg = true,
                    2 => o.abs = true,
                    3 => {
                        o.neg = true;
                        o.abs = true
                    }
                    _ => {}
                }
            }
            ext = e & 0x8000_0000 != 0;
        }
        if o.ty == ot::IMM32 {
            let n = if nc == 1 { 1 } else { 4 };
            for i in 0..n {
                o.imm[i] = self.get(*p)?;
                *p += 1;
            }
            if n == 1 {
                o.imm = [o.imm[0]; 4];
            }
            return Ok(o);
        }
        let dims = (t >> 20) & 3;
        for d in 0..dims {
            let rep = (t >> (22 + 3 * d)) & 7;
            let ix = match rep {
                0 => {
                    let v = self.get(*p)?;
                    *p += 1;
                    Index::Imm(v)
                }
                2 => Index::Rel(0, Box::new(self.operand(p)?)),
                3 => {
                    let v = self.get(*p)?;
                    *p += 1;
                    Index::Rel(v, Box::new(self.operand(p)?))
                }
                _ => return err(format!("index representation {rep}")),
            };
            o.idx.push(ix);
        }
        Ok(o)
    }
}

fn decode(tok: &[u32]) -> Result<(Prog, u32, u32, Vec<Instr>), Error> {
    let ver = tok[0];
    let prog = match ver >> 16 {
        0 => Prog::Ps,
        1 => Prog::Vs,
        2 => Prog::Gs,
        3 => Prog::Hs,
        4 => Prog::Ds,
        5 => Prog::Cs,
        x => return err(format!("program type {x}")),
    };
    let n = (tok[1] as usize).min(tok.len());
    let tk = Toks { t: &tok[..n] };
    let mut p = 2;
    let mut out = Vec::new();
    while p < n {
        let t = tk.get(p)?;
        let op = t & 0x7ff;
        let mut len = ((t >> 24) & 0x7f) as usize;
        if op == 53 {
            len = tk.get(p + 1)? as usize;
            out.push(Instr {
                op,
                name: "customdata",
                ctrl: (t >> 11) & 0x1f_ffff,
                sat: false,
                nz: false,
                offsets: None,
                ops: Vec::new(),
                extra: tok[p + 2..p + len].to_vec(),
            });
            p += len;
            continue;
        }
        if len == 0 {
            return err(format!("zero-length instruction at {p}"));
        }
        let end = p + len;
        let name = OPS.get(op as usize).copied().unwrap_or("unknown");
        let mut ins = Instr {
            op,
            name,
            ctrl: (t >> 11) & 0x1fff,
            sat: t & (1 << 13) != 0,
            nz: t & (1 << 18) != 0,
            offsets: None,
            ops: Vec::new(),
            extra: Vec::new(),
        };
        let mut q = p + 1;
        let mut ext = t & 0x8000_0000 != 0;
        while ext {
            let e = tk.get(q)?;
            q += 1;
            if e & 0x3f == 1 {
                let s4 = |v: u32| -> i32 {
                    let v = (v & 0xf) as i32;
                    if v & 8 != 0 { v - 16 } else { v }
                };
                ins.offsets = Some([s4(e >> 9), s4(e >> 13), s4(e >> 17)]);
            }
            ext = e & 0x8000_0000 != 0;
        }
        let dcl_with_operand = matches!(
            name,
            "dcl_resource"
                | "dcl_constantbuffer"
                | "dcl_sampler"
                | "dcl_input"
                | "dcl_input_sgv"
                | "dcl_input_siv"
                | "dcl_input_ps"
                | "dcl_input_ps_sgv"
                | "dcl_input_ps_siv"
                | "dcl_output"
                | "dcl_output_sgv"
                | "dcl_output_siv"
        );
        if dcl_with_operand {
            ins.ops.push(tk.operand(&mut q)?);
            ins.extra = tok[q..end].to_vec();
        } else if name.starts_with("dcl_") || name.starts_with("hs_") || name == "label" {
            ins.extra = tok[q..end].to_vec();
        } else {
            while q < end {
                ins.ops.push(tk.operand(&mut q)?);
            }
        }
        out.push(ins);
        p = end;
    }
    Ok((prog, (ver >> 4) & 0xf, ver & 0xf, out))
}

pub fn parse(blob: &[u8]) -> Result<Shader, Error> {
    let mut sh = Shader {
        prog: Prog::Vs,
        major: 0,
        minor: 0,
        ins: Vec::new(),
        isgn: Vec::new(),
        osgn: Vec::new(),
        pcsg: Vec::new(),
        cbs: Vec::new(),
        binds: Vec::new(),
    };
    let mut code = None;
    for (tag, data) in chunks(blob)? {
        match &tag {
            b"SHDR" | b"SHEX" => code = Some(data),
            b"ISGN" => sh.isgn = parse_sig(data)?,
            b"OSGN" => sh.osgn = parse_sig(data)?,
            b"PCSG" => sh.pcsg = parse_sig(data)?,
            b"RDEF" => (sh.cbs, sh.binds) = parse_rdef(data)?,
            _ => {}
        }
    }
    let code = code.ok_or_else(|| Error("no SHDR".into()))?;
    let tok: Vec<u32> = code
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect();
    let (prog, major, minor, ins) = decode(&tok)?;
    sh.prog = prog;
    sh.major = major;
    sh.minor = minor;
    sh.ins = ins;
    Ok(sh)
}
