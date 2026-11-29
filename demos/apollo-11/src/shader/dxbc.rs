//! DXBC containers and Shader Model 4/5 token streams (the subset fxc 9.27
//! produced for this demo, plus the usual declarations).

use super::rd::Rd;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prog {
    Ps,
    Vs,
    Gs,
    Hs,
    Ds,
    Cs,
}

/// Operand types (D3D10_SB_OPERAND_TYPE / D3D11_SB_OPERAND_TYPE).
pub mod ot {
    pub const TEMP: u32 = 0;
    pub const INPUT: u32 = 1;
    pub const OUTPUT: u32 = 2;
    pub const INDEXABLE_TEMP: u32 = 3;
    pub const IMM32: u32 = 4;
    pub const IMM64: u32 = 5;
    pub const SAMPLER: u32 = 6;
    pub const RESOURCE: u32 = 7;
    pub const CONSTANT_BUFFER: u32 = 8;
    pub const IMMEDIATE_CONSTANT_BUFFER: u32 = 9;
    pub const INPUT_PRIMITIVEID: u32 = 11;
    pub const OUTPUT_DEPTH: u32 = 12;
    pub const NULL: u32 = 13;
    pub const OUTPUT_CONTROL_POINT_ID: u32 = 22;
    pub const INPUT_FORK_INSTANCE_ID: u32 = 23;
    pub const INPUT_CONTROL_POINT: u32 = 25;
    pub const OUTPUT_CONTROL_POINT: u32 = 26;
    pub const INPUT_PATCH_CONSTANT: u32 = 27;
    pub const INPUT_DOMAIN_POINT: u32 = 28;
    pub const UAV: u32 = 30;
    pub const TGSM: u32 = 31;
    pub const INPUT_THREAD_ID: u32 = 32;
    pub const INPUT_THREAD_GROUP_ID: u32 = 33;
    pub const INPUT_THREAD_ID_IN_GROUP: u32 = 34;
    pub const INPUT_THREAD_ID_IN_GROUP_FLATTENED: u32 = 36;
}

/// Opcodes used here (D3D10_SB_OPCODE_TYPE numbering).
pub mod op {
    pub const ADD: u32 = 0;
    pub const AND: u32 = 1;
    pub const BREAK: u32 = 2;
    pub const BREAKC: u32 = 3;
    pub const CASE: u32 = 6;
    pub const CONTINUE: u32 = 7;
    pub const CONTINUEC: u32 = 8;
    pub const DEFAULT: u32 = 10;
    pub const DERIV_RTX: u32 = 11;
    pub const DERIV_RTY: u32 = 12;
    pub const DISCARD: u32 = 13;
    pub const DIV: u32 = 14;
    pub const DP2: u32 = 15;
    pub const DP3: u32 = 16;
    pub const DP4: u32 = 17;
    pub const ELSE: u32 = 18;
    pub const ENDIF: u32 = 21;
    pub const ENDLOOP: u32 = 22;
    pub const ENDSWITCH: u32 = 23;
    pub const EQ: u32 = 24;
    pub const EXP: u32 = 25;
    pub const FRC: u32 = 26;
    pub const FTOI: u32 = 27;
    pub const FTOU: u32 = 28;
    pub const GE: u32 = 29;
    pub const IADD: u32 = 30;
    pub const IF: u32 = 31;
    pub const IEQ: u32 = 32;
    pub const IGE: u32 = 33;
    pub const ILT: u32 = 34;
    pub const IMAD: u32 = 35;
    pub const IMAX: u32 = 36;
    pub const IMIN: u32 = 37;
    pub const IMUL: u32 = 38;
    pub const INE: u32 = 39;
    pub const INEG: u32 = 40;
    pub const ISHL: u32 = 41;
    pub const ISHR: u32 = 42;
    pub const ITOF: u32 = 43;
    pub const LD: u32 = 45;
    pub const LOG: u32 = 47;
    pub const LOOP: u32 = 48;
    pub const LT: u32 = 49;
    pub const MAD: u32 = 50;
    pub const MIN: u32 = 51;
    pub const MAX: u32 = 52;
    pub const CUSTOMDATA: u32 = 53;
    pub const MOV: u32 = 54;
    pub const MOVC: u32 = 55;
    pub const MUL: u32 = 56;
    pub const NE: u32 = 57;
    pub const NOP: u32 = 58;
    pub const NOT: u32 = 59;
    pub const OR: u32 = 60;
    pub const RESINFO: u32 = 61;
    pub const RET: u32 = 62;
    pub const RETC: u32 = 63;
    pub const ROUND_NE: u32 = 64;
    pub const ROUND_NI: u32 = 65;
    pub const ROUND_PI: u32 = 66;
    pub const ROUND_Z: u32 = 67;
    pub const RSQ: u32 = 68;
    pub const SAMPLE: u32 = 69;
    pub const SAMPLE_C: u32 = 70;
    pub const SAMPLE_C_LZ: u32 = 71;
    pub const SAMPLE_L: u32 = 72;
    pub const SAMPLE_D: u32 = 73;
    pub const SAMPLE_B: u32 = 74;
    pub const SQRT: u32 = 75;
    pub const SWITCH: u32 = 76;
    pub const SINCOS: u32 = 77;
    pub const UDIV: u32 = 78;
    pub const ULT: u32 = 79;
    pub const UGE: u32 = 80;
    pub const UMUL: u32 = 81;
    pub const UMAD: u32 = 82;
    pub const UMAX: u32 = 83;
    pub const UMIN: u32 = 84;
    pub const USHR: u32 = 85;
    pub const UTOF: u32 = 86;
    pub const XOR: u32 = 87;
    pub const DCL_RESOURCE: u32 = 88;
    pub const DCL_CONSTANT_BUFFER: u32 = 89;
    pub const DCL_SAMPLER: u32 = 90;
    pub const DCL_INDEX_RANGE: u32 = 91;
    pub const DCL_INPUT: u32 = 95;
    pub const DCL_INPUT_SGV: u32 = 96;
    pub const DCL_INPUT_SIV: u32 = 97;
    pub const DCL_INPUT_PS: u32 = 98;
    pub const DCL_INPUT_PS_SGV: u32 = 99;
    pub const DCL_INPUT_PS_SIV: u32 = 100;
    pub const DCL_OUTPUT: u32 = 101;
    pub const DCL_OUTPUT_SGV: u32 = 102;
    pub const DCL_OUTPUT_SIV: u32 = 103;
    pub const DCL_TEMPS: u32 = 104;
    pub const DCL_INDEXABLE_TEMP: u32 = 105;
    pub const DCL_GLOBAL_FLAGS: u32 = 106;
    pub const HS_DECLS: u32 = 113;
    pub const HS_CONTROL_POINT_PHASE: u32 = 114;
    pub const HS_FORK_PHASE: u32 = 115;
    pub const HS_JOIN_PHASE: u32 = 116;
    pub const DERIV_RTX_COARSE: u32 = 122;
    pub const DERIV_RTX_FINE: u32 = 123;
    pub const DERIV_RTY_COARSE: u32 = 124;
    pub const DERIV_RTY_FINE: u32 = 125;
    pub const RCP: u32 = 129;
    pub const F32TOF16: u32 = 130;
    pub const F16TOF32: u32 = 131;
    pub const COUNTBITS: u32 = 134;
    pub const FIRSTBIT_HI: u32 = 135;
    pub const FIRSTBIT_LO: u32 = 136;
    pub const UBFE: u32 = 138;
    pub const IBFE: u32 = 139;
    pub const BFI: u32 = 140;
    pub const BFREV: u32 = 141;
    pub const DCL_INPUT_CONTROL_POINT_COUNT: u32 = 147;
    pub const DCL_OUTPUT_CONTROL_POINT_COUNT: u32 = 148;
    pub const DCL_TESS_DOMAIN: u32 = 149;
    pub const DCL_TESS_PARTITIONING: u32 = 150;
    pub const DCL_TESS_OUTPUT_PRIMITIVE: u32 = 151;
    pub const DCL_HS_MAX_TESSFACTOR: u32 = 152;
    pub const DCL_HS_FORK_PHASE_INSTANCE_COUNT: u32 = 153;
    pub const DCL_HS_JOIN_PHASE_INSTANCE_COUNT: u32 = 154;
    pub const DCL_THREAD_GROUP: u32 = 155;
    pub const DCL_UAV_TYPED: u32 = 156;
    pub const DCL_UAV_RAW: u32 = 157;
    pub const DCL_UAV_STRUCTURED: u32 = 158;
    pub const DCL_TGSM_RAW: u32 = 159;
    pub const DCL_TGSM_STRUCTURED: u32 = 160;
    pub const DCL_RESOURCE_RAW: u32 = 161;
    pub const DCL_RESOURCE_STRUCTURED: u32 = 162;
    pub const LD_UAV_TYPED: u32 = 163;
    pub const STORE_UAV_TYPED: u32 = 164;
    pub const LD_RAW: u32 = 165;
    pub const STORE_RAW: u32 = 166;
    pub const LD_STRUCTURED: u32 = 167;
    pub const STORE_STRUCTURED: u32 = 168;
    pub const SYNC: u32 = 190;
    pub const CASE_: u32 = 6;
    pub const LD_MS: u32 = 46;
    pub const ENDSWITCH_: u32 = 23;
    pub const GATHER4: u32 = 109;
    pub const SAMPLE_INFO: u32 = 111;
    pub const GATHER4_C: u32 = 126;
    pub const GATHER4_PO: u32 = 127;
    pub const FIRSTBIT_SHI: u32 = 137;
    pub const UADDC: u32 = 132;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Index {
    pub imm: u32,
    pub rel: Option<Box<Operand>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Operand {
    pub ty: u32,
    /// 0, 1 or 4 components.
    pub ncomp: u8,
    /// 0 mask, 1 swizzle, 2 select-1.
    pub mode: u8,
    pub mask: u8,
    pub swz: [u8; 4],
    pub idx: Vec<Index>,
    pub imm: [u32; 4],
    pub neg: bool,
    pub abs: bool,
}

impl Operand {
    /// Register number (first index) when immediate.
    pub fn reg(&self) -> u32 {
        self.idx.first().map_or(0, |i| i.imm)
    }
    /// Components selected for reading, in order, given a destination mask.
    pub fn comp(&self, i: usize) -> u8 {
        if self.ncomp == 1 { 0 } else { self.swz[i] }
    }
}

#[derive(Clone, Debug)]
pub struct Instr {
    pub op: u32,
    pub sat: bool,
    pub nz: bool,
    /// Opcode-specific control bits (bits 11..23 of the opcode token).
    pub ctrl: u32,
    pub ops: Vec<Operand>,
    /// aoffimmi offsets for sample/ld.
    pub offs: [i32; 3],
    /// Declaration payload words after the operand (counts, return types...).
    pub extra: Vec<u32>,
    /// Immediate constant buffer data (customdata).
    pub icb: Vec<u32>,
}

#[derive(Clone, Debug)]
pub struct SigElem {
    pub name: String,
    pub index: u32,
    pub sv: u32,
    /// 1 uint, 2 int, 3 float.
    pub ctype: u32,
    pub reg: u32,
    pub mask: u8,
    pub rw: u8,
}

#[derive(Clone, Debug)]
pub struct RdefVar {
    pub name: String,
    pub offset: u32,
    pub size: u32,
}

#[derive(Clone, Debug)]
pub struct RdefCb {
    pub name: String,
    pub size: u32,
    pub vars: Vec<RdefVar>,
}

#[derive(Clone, Debug)]
pub struct RdefBind {
    pub name: String,
    /// D3D_SHADER_INPUT_TYPE: 0 cbuffer, 2 texture, 3 sampler, ...
    pub ty: u32,
    pub dim: u32,
    pub slot: u32,
    pub count: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Rdef {
    pub cbs: Vec<RdefCb>,
    pub binds: Vec<RdefBind>,
}

#[derive(Clone, Debug)]
pub struct Shader {
    pub prog: Prog,
    pub ins: Vec<Instr>,
    pub isgn: Vec<SigElem>,
    pub osgn: Vec<SigElem>,
    pub pcsg: Vec<SigElem>,
    pub rdef: Rdef,
}

fn operand(t: &[u32], p: &mut usize) -> Result<Operand, String> {
    let w = *t.get(*p).ok_or("operand past end")?;
    *p += 1;
    let nc = w & 3;
    let mut o = Operand {
        ty: (w >> 12) & 0xff,
        ncomp: [0, 1, 4, 4][nc as usize],
        mode: ((w >> 2) & 3) as u8,
        mask: 0xf,
        swz: [0, 1, 2, 3],
        idx: Vec::new(),
        imm: [0; 4],
        neg: false,
        abs: false,
    };
    if nc == 2 {
        match o.mode {
            0 => o.mask = ((w >> 4) & 0xf) as u8,
            1 => {
                let s = (w >> 4) & 0xff;
                o.swz = [
                    (s & 3) as u8,
                    (s >> 2 & 3) as u8,
                    (s >> 4 & 3) as u8,
                    (s >> 6 & 3) as u8,
                ];
            }
            _ => {
                let c = ((w >> 4) & 3) as u8;
                o.swz = [c; 4];
            }
        }
    }
    let dim = (w >> 20) & 3;
    let reps = [(w >> 22) & 7, (w >> 25) & 7, (w >> 28) & 7];
    let mut ext = w & 0x8000_0000 != 0;
    while ext {
        let e = *t.get(*p).ok_or("operand past end")?;
        *p += 1;
        if e & 0x3f == 1 {
            let m = (e >> 6) & 0xff;
            o.neg = m & 1 != 0;
            o.abs = m & 2 != 0;
        }
        ext = e & 0x8000_0000 != 0;
    }
    if o.ty == ot::IMM32 {
        let n = if nc == 1 { 1 } else { 4 };
        for i in 0..n {
            o.imm[i] = *t.get(*p).ok_or("imm past end")?;
            *p += 1;
        }
        if n == 1 {
            o.imm = [o.imm[0]; 4];
        }
    } else if o.ty == ot::IMM64 {
        return Err("64-bit immediates".into());
    }
    for &r in &reps[..dim as usize] {
        let mut imm = 0;
        if r == 0 || r == 3 {
            imm = *t.get(*p).ok_or("index past end")?;
            *p += 1;
        } else if r == 1 || r == 4 {
            return Err("64-bit index".into());
        }
        let rel = if r >= 2 {
            Some(Box::new(operand(t, p)?))
        } else {
            None
        };
        o.idx.push(Index { imm, rel });
    }
    Ok(o)
}

fn is_decl(op: u32) -> bool {
    (op::DCL_RESOURCE..=op::DCL_GLOBAL_FLAGS).contains(&op)
        || (op::HS_DECLS..=op::HS_JOIN_PHASE).contains(&op)
        || (op::DCL_INPUT_CONTROL_POINT_COUNT..=op::DCL_RESOURCE_STRUCTURED).contains(&op)
        || op == 143
        || op == 144
        || op == 145
        || op == 146
}

fn tokens(t: &[u32]) -> Result<(Prog, Vec<Instr>), String> {
    let prog = match t.first().ok_or("empty")? >> 16 {
        0 => Prog::Ps,
        1 => Prog::Vs,
        2 => Prog::Gs,
        3 => Prog::Hs,
        4 => Prog::Ds,
        5 => Prog::Cs,
        x => return Err(format!("program type {x}")),
    };
    let n = (t[1] as usize).min(t.len());
    let mut p = 2;
    let mut out = Vec::new();
    while p < n {
        let w = t[p];
        let opc = w & 0x7ff;
        let mut len = ((w >> 24) & 0x7f) as usize;
        let mut ins = Instr {
            op: opc,
            sat: w & (1 << 13) != 0,
            nz: w & (1 << 18) != 0,
            ctrl: (w >> 11) & 0x1fff,
            ops: Vec::new(),
            offs: [0; 3],
            extra: Vec::new(),
            icb: Vec::new(),
        };
        if opc == op::CUSTOMDATA {
            len = *t.get(p + 1).ok_or("customdata")? as usize;
            if (w >> 11) == 3 {
                ins.icb = t[p + 2..(p + len).min(n)].to_vec();
            }
            out.push(ins);
            p += len.max(2);
            continue;
        }
        if len == 0 {
            return Err(format!("zero-length instruction {opc}"));
        }
        let end = p + len;
        let mut q = p + 1;
        let mut ext = w & 0x8000_0000 != 0;
        while ext {
            let e = t[q];
            q += 1;
            if e & 0x3f == 1 {
                let s4 = |v: u32| ((v & 0xf) as i32) << 28 >> 28;
                ins.offs = [s4(e >> 9), s4(e >> 13), s4(e >> 17)];
            }
            ext = e & 0x8000_0000 != 0;
        }
        let declares_operand = matches!(
            opc,
            op::DCL_RESOURCE
                | op::DCL_CONSTANT_BUFFER
                | op::DCL_SAMPLER
                | op::DCL_INDEX_RANGE
                | op::DCL_INPUT..=op::DCL_OUTPUT_SIV
                | op::DCL_UAV_TYPED..=op::DCL_RESOURCE_STRUCTURED
        );
        if !is_decl(opc) || declares_operand {
            while q < end {
                ins.ops.push(operand(t, &mut q)?);
                if is_decl(opc) {
                    break;
                }
            }
        }
        ins.extra = t[q.min(end)..end].to_vec();
        out.push(ins);
        p = end;
    }
    Ok((prog, out))
}

fn cstr(d: &[u8], off: usize) -> String {
    let s = &d[off.min(d.len())..];
    let e = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..e]).into_owned()
}

fn signature(d: &[u8], big: bool) -> Vec<SigElem> {
    let mut r = Rd::new(d);
    let n = r.u32() as usize;
    r.u32();
    (0..n)
        .map(|i| {
            let mut r = Rd::at(d, 8 + i * if big { 28 } else { 24 });
            if big {
                r.u32(); // stream
            }
            let name = cstr(d, r.u32() as usize);
            SigElem {
                name,
                index: r.u32(),
                sv: r.u32(),
                ctype: r.u32(),
                reg: r.u32(),
                mask: r.u8(),
                rw: r.u8(),
            }
        })
        .collect()
}

fn rdef(d: &[u8]) -> Rdef {
    let mut r = Rd::new(d);
    let ncb = r.u32() as usize;
    let cboff = r.u32() as usize;
    let nbind = r.u32() as usize;
    let bindoff = r.u32() as usize;
    let _minor = r.u8();
    let major = r.u8();
    let binds = (0..nbind)
        .map(|i| {
            let mut r = Rd::at(d, bindoff + 32 * i);
            let name = cstr(d, r.u32() as usize);
            let ty = r.u32();
            let _ret = r.u32();
            let dim = r.u32();
            let _ns = r.u32();
            let slot = r.u32();
            let count = r.u32();
            RdefBind {
                name,
                ty,
                dim,
                slot,
                count,
            }
        })
        .collect();
    let stride = if major >= 5 { 40 } else { 24 };
    let cbs = (0..ncb)
        .map(|i| {
            let mut r = Rd::at(d, cboff + 24 * i);
            let name = cstr(d, r.u32() as usize);
            let nv = r.u32() as usize;
            let vo = r.u32() as usize;
            let size = r.u32();
            let vars = (0..nv)
                .map(|j| {
                    let mut r = Rd::at(d, vo + stride * j);
                    let name = cstr(d, r.u32() as usize);
                    RdefVar {
                        name,
                        offset: r.u32(),
                        size: r.u32(),
                    }
                })
                .collect();
            RdefCb { name, size, vars }
        })
        .collect();
    Rdef { cbs, binds }
}

pub fn parse(blob: &[u8]) -> Result<Shader, String> {
    if blob.get(..4) != Some(b"DXBC") {
        return Err("not DXBC".into());
    }
    let mut r = Rd::at(blob, 28);
    let n = r.u32() as usize;
    let mut code = None;
    let (mut isgn, mut osgn, mut pcsg, mut rd) =
        (Vec::new(), Vec::new(), Vec::new(), Rdef::default());
    for i in 0..n {
        let o = Rd::at(blob, 32 + 4 * i).u32() as usize;
        let tag = blob.get(o..o + 4).ok_or("chunk")?;
        let size = Rd::at(blob, o + 4).u32() as usize;
        let data = blob.get(o + 8..o + 8 + size).ok_or("chunk size")?;
        match tag {
            b"SHEX" | b"SHDR" => code = Some(data),
            b"ISGN" => isgn = signature(data, false),
            b"OSGN" => osgn = signature(data, false),
            b"OSG5" => osgn = signature(data, true),
            b"PCSG" => pcsg = signature(data, false),
            b"RDEF" => rd = rdef(data),
            _ => {}
        }
    }
    let code = code.ok_or("no code")?;
    let t: Vec<u32> = code
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
        .collect();
    let (prog, ins) = tokens(&t)?;
    Ok(Shader {
        prog,
        ins,
        isgn,
        osgn,
        pcsg,
        rdef: rd,
    })
}
