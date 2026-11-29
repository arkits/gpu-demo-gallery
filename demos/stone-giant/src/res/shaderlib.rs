//! Shader libraries, version 12 (read order of 0x47ce40 and its callees).
//!
//! A library holds pass templates (resource bindings, constant buffer layouts,
//! the layer they draw in), one program set per template (render states and the
//! compiled DXBC of six stages: VS HS DS GS PS CS), and the shaders: name →
//! context ("default", "shadow_caster") → templates, each with an optional
//! condition (render caps such as feature_level DX11_0).

use super::reader::Rd;
use super::sjson::{self, Value};

#[derive(Clone, Debug)]
pub struct Binding {
    pub name: u32,
    /// 0 constant buffer, 1 engine buffer (global_*), 2 texture ([I]).
    pub kind: u32,
    pub offset: u32,
}

#[derive(Clone, Debug)]
pub struct CbVar {
    /// 0 scalar, 1 vector2, 2 vector4?, 3 matrix4x4 ([I] from sizes).
    pub kind: u32,
    pub name: u32,
    pub offset: u32,
}

#[derive(Clone, Debug)]
pub struct CbLayout {
    pub vars: Vec<CbVar>,
    pub size: u32,
    pub data_offset: u32,
}

#[derive(Clone, Debug)]
pub struct Template {
    pub name: u32,
    pub size: u32,
    pub bindings: Vec<Binding>,
    pub cbuffers: Vec<CbLayout>,
    pub layers: Vec<u32>,
    pub e: u32,
}

/// Render state id (engine enum, mapped from the names at 0x4b3870) → value.
pub type States = Vec<(u32, u32)>;

#[derive(Clone, Debug, Default)]
pub struct Stage {
    pub code: Vec<u8>,
    /// (binding index into the template, size, slot, count)
    pub cbuffers: Vec<[u32; 4]>,
    /// (name, binding index, slot, count)
    pub textures: Vec<[u32; 4]>,
    pub t2: Vec<[u32; 4]>,
    /// (sampler name, slot, count)
    pub samplers: Vec<[u32; 3]>,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub states: States,
    pub samplers: Vec<(u32, States)>,
    pub stages: [Stage; 6],
}

#[derive(Clone, Debug)]
pub struct ShaderPass {
    pub template: u32,
    pub condition: Value,
}

#[derive(Clone, Debug)]
pub struct Shader {
    pub name: u32,
    pub contexts: Vec<(u32, Vec<ShaderPass>)>,
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    pub templates: Vec<Template>,
    pub programs: Vec<Vec<Program>>,
    pub shaders: Vec<Shader>,
}

fn q4(r: &mut Rd) -> [u32; 4] {
    [r.u32(), r.u32(), r.u32(), r.u32()]
}

fn states(r: &mut Rd) -> States {
    r.list(|r| {
        let id = r.u32();
        r.u8();
        let v = r.u32();
        r.u32();
        (id, v)
    })
}

pub fn parse(d: &[u8]) -> Result<Library, String> {
    let mut r = Rd::new(d);
    let v = r.u32();
    if v != 12 {
        return Err(format!("shader library version {v}"));
    }
    let templates = r.list(|r| {
        let name = r.u32();
        let size = r.u32();
        let bindings = r.list(|r| Binding {
            name: r.u32(),
            kind: r.u32(),
            offset: r.u32(),
        });
        let cbuffers = r.list(|r| CbLayout {
            vars: r.list(|r| {
                let kind = r.u32();
                r.u32();
                CbVar {
                    kind,
                    name: r.u32(),
                    offset: r.u32(),
                }
            }),
            size: r.u32(),
            data_offset: r.u32(),
        });
        let layers = r.list(|r| r.u32());
        let e = r.u32();
        Template {
            name,
            size,
            bindings,
            cbuffers,
            layers,
            e,
        }
    });
    let programs = r.list(|r| {
        r.list(|r| {
            let st = states(r);
            let samplers = r.list(|r| (r.u32(), states(r)));
            let stages = std::array::from_fn(|_| Stage {
                code: r.blob().to_vec(),
                cbuffers: r.list(q4),
                textures: r.list(q4),
                t2: r.list(q4),
                samplers: r.list(|r| [r.u32(), r.u32(), r.u32()]),
            });
            Program {
                states: st,
                samplers,
                stages,
            }
        })
    });
    let shaders = r.list(|r| Shader {
        name: r.u32(),
        contexts: r.list(|r| {
            (
                r.u32(),
                r.list(|r| {
                    let template = r.u32();
                    let b = r.blob();
                    let condition = if b.is_empty() {
                        Value::Nil
                    } else {
                        sjson::parse(b)
                    };
                    ShaderPass {
                        template,
                        condition,
                    }
                }),
            )
        }),
    });
    if !r.done() {
        return Err(format!(
            "shader library parse ended at {} of {}",
            r.p,
            d.len()
        ));
    }
    Ok(Library {
        templates,
        programs,
        shaders,
    })
}

/// Render state ids, from the string table parsed at 0x4b3870. Values are D3D11's.
pub mod rs {
    pub const FILL_MODE: u32 = 0;
    pub const CULL_MODE: u32 = 1;
    pub const FRONT_CCW: u32 = 2;
    pub const DEPTH_BIAS: u32 = 3;
    pub const DEPTH_BIAS_CLAMP: u32 = 4;
    pub const SLOPE_SCALE_DEPTH_BIAS: u32 = 5;
    pub const DEPTH_CLIP_ENABLE: u32 = 6;
    pub const Z_ENABLE: u32 = 10;
    pub const Z_WRITE_ENABLE: u32 = 11;
    pub const Z_FUNC: u32 = 12;
    pub const STENCIL_ENABLE: u32 = 13;
    pub const STENCIL_MASK: u32 = 14;
    pub const STENCIL_WRITE_MASK: u32 = 15;
    pub const STENCIL_FAIL: u32 = 16;
    pub const STENCIL_Z_FAIL: u32 = 17;
    pub const STENCIL_PASS: u32 = 18;
    pub const STENCIL_FUNC: u32 = 19;
    pub const STENCIL_FAIL_BACK: u32 = 20;
    pub const STENCIL_Z_FAIL_BACK: u32 = 21;
    pub const STENCIL_PASS_BACK: u32 = 22;
    pub const STENCIL_FUNC_BACK: u32 = 23;
    pub const STENCIL_REF: u32 = 24;
    pub const ALPHA_TO_COVERAGE: u32 = 28;
    pub const INDEPENDENT_BLEND: u32 = 29;
    /// Per render target i: base + i.
    pub const BLEND_ENABLE: u32 = 30;
    pub const SRC_BLEND: u32 = 38;
    pub const DEST_BLEND: u32 = 46;
    pub const BLEND_OP: u32 = 54;
    pub const SEPARATE_ALPHA: u32 = 62;
    pub const SRC_BLEND_ALPHA: u32 = 70;
    pub const DEST_BLEND_ALPHA: u32 = 78;
    pub const BLEND_OP_ALPHA: u32 = 86;
    pub const WRITE_MASK: u32 = 94;
    pub const SAMPLE_MASK: u32 = 102;
    // Sampler states.
    pub const FILTER: u32 = 0;
    pub const ADDRESS_U: u32 = 1;
    pub const ADDRESS_V: u32 = 2;
    pub const ADDRESS_W: u32 = 3;
    pub const SRGB: u32 = 13;
}
