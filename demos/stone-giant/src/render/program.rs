//! Shader programs: a shader-library template's stages translated to WGSL and
//! turned into pipelines with the template's D3D11 render states.

use std::collections::HashMap;

use crate::gpu::Gpu;
use crate::res::shaderlib::{Library, Program as LibProgram, Stage, States, Template, rs};
use crate::shader::dxbc::{self, Shader};
use crate::shader::wgsl::{self, Link, Mode, Reflect};

pub struct StageCode {
    pub module: wgpu::ShaderModule,
    pub reflect: Reflect,
    pub shader: Shader,
    pub lib: Stage,
}

pub struct Program {
    pub name: u32,
    pub layers: Vec<u32>,
    pub states: States,
    pub samplers: Vec<(u32, States)>,
    pub vs: Option<StageCode>,
    /// VS as compute, for tessellated drawing.
    pub vs_buf: Option<StageCode>,
    pub hs: Option<StageCode>,
    pub ds: Option<StageCode>,
    pub ps: Option<StageCode>,
    pub cs: Option<StageCode>,
    pub link: Link,
    pub template: Template,
    layouts: Layouts,
    pipelines: std::cell::RefCell<HashMap<PipeKey, wgpu::RenderPipeline>>,
    computes: std::cell::RefCell<HashMap<u8, wgpu::ComputePipeline>>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PipeKey {
    pub vertex: Vec<Option<wgpu::VertexBufferLayout<'static>>>,
    pub colors: Vec<wgpu::TextureFormat>,
    pub depth: Option<wgpu::TextureFormat>,
    pub tess: bool,
    pub wireframe: bool,
    pub topology: wgpu::PrimitiveTopology,
}

fn module(gpu: &Gpu, label: &str, src: &str) -> wgpu::ShaderModule {
    gpu.device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        })
}

fn stage(
    gpu: &Gpu,
    name: &str,
    s: &Stage,
    sh: &Shader,
    mode: Mode,
    link: &Link,
) -> Result<StageCode, String> {
    let out = wgsl::translate(sh, mode, link)?;
    if std::env::var_os("STONE_GIANT_DUMP").is_some() {
        let _ = std::fs::create_dir_all("target/wgsl");
        let _ = std::fs::write(format!("target/wgsl/{name}_{mode:?}.wgsl"), &out.wgsl);
    }
    Ok(StageCode {
        module: module(gpu, name, &out.wgsl),
        reflect: out.reflect,
        shader: sh.clone(),
        lib: s.clone(),
    })
}

/// Explicit pipeline layouts (auto layouts drop bindings a stage never reads,
/// which the D3D binding model doesn't care about).
struct Layouts {
    raster: Option<wgpu::PipelineLayout>,
    raster_tess: Option<wgpu::PipelineLayout>,
    vs_buf: Option<wgpu::PipelineLayout>,
    hs: Option<wgpu::PipelineLayout>,
    cs: Option<wgpu::PipelineLayout>,
}

fn entries(s: Option<&StageCode>, vis: wgpu::ShaderStages) -> Vec<wgpu::BindGroupLayoutEntry> {
    use wgpu::BindingType as B;
    let mut out = Vec::new();
    let Some(s) = s else { return out };
    for &(slot, _) in &s.reflect.cbuffers {
        out.push(wgpu::BindGroupLayoutEntry {
            binding: wgsl::CB_BASE + slot,
            visibility: vis,
            ty: B::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    for &(slot, ty) in &s.reflect.textures {
        let (sample_type, dim) = match ty {
            "texture_3d<f32>" => (
                wgpu::TextureSampleType::Float { filterable: true },
                wgpu::TextureViewDimension::D3,
            ),
            "texture_cube<f32>" => (
                wgpu::TextureSampleType::Float { filterable: true },
                wgpu::TextureViewDimension::Cube,
            ),
            "texture_2d_array<f32>" => (
                wgpu::TextureSampleType::Float { filterable: true },
                wgpu::TextureViewDimension::D2Array,
            ),
            "texture_depth_2d" => (
                wgpu::TextureSampleType::Depth,
                wgpu::TextureViewDimension::D2,
            ),
            "texture_depth_cube" => (
                wgpu::TextureSampleType::Depth,
                wgpu::TextureViewDimension::Cube,
            ),
            _ => (
                wgpu::TextureSampleType::Float { filterable: true },
                wgpu::TextureViewDimension::D2,
            ),
        };
        out.push(wgpu::BindGroupLayoutEntry {
            binding: wgsl::TEX_BASE + slot,
            visibility: vis,
            ty: B::Texture {
                sample_type,
                view_dimension: dim,
                multisampled: false,
            },
            count: None,
        });
    }
    for &(slot, cmp) in &s.reflect.samplers {
        out.push(wgpu::BindGroupLayoutEntry {
            binding: wgsl::SAMP_BASE + slot,
            visibility: vis,
            ty: B::Sampler(if cmp {
                wgpu::SamplerBindingType::Comparison
            } else {
                wgpu::SamplerBindingType::Filtering
            }),
            count: None,
        });
    }
    for &(slot, _) in &s.reflect.buffers {
        out.push(wgpu::BindGroupLayoutEntry {
            binding: wgsl::BUF_BASE + slot,
            visibility: vis,
            ty: B::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    for &(slot, _) in &s.reflect.uavs {
        out.push(wgpu::BindGroupLayoutEntry {
            binding: wgsl::UAV_BASE + slot,
            visibility: vis,
            ty: B::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    out
}

fn storage_entry(
    binding: u32,
    vis: wgpu::ShaderStages,
    read_only: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn pipeline_layout(gpu: &Gpu, groups: &[Vec<wgpu::BindGroupLayoutEntry>]) -> wgpu::PipelineLayout {
    let bgls: Vec<wgpu::BindGroupLayout> = groups
        .iter()
        .map(|e| {
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: e,
                })
        })
        .collect();
    let refs: Vec<Option<&wgpu::BindGroupLayout>> = bgls.iter().map(Some).collect();
    gpu.device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &refs,
            immediate_size: 0,
        })
}

impl Program {
    /// Program `k` of template `ti`: a template draws once per layer it lists,
    /// each with its own program (the WIREFRAME shaders add a wireframe pass).
    pub fn new(
        gpu: &Gpu,
        lib: &Library,
        ti: usize,
        k: usize,
        label: &str,
    ) -> Result<Program, String> {
        let t = &lib.templates[ti];
        let p: &LibProgram = lib.programs[ti].get(k).ok_or("template without program")?;
        let parsed: Vec<Option<Shader>> = p
            .stages
            .iter()
            .map(|s| {
                if s.code.is_empty() {
                    Ok(None)
                } else {
                    dxbc::parse(&s.code).map(Some)
                }
            })
            .collect::<Result<_, _>>()?;
        // The library stores stages as VS, DS, HS, GS, PS, CS; index them by type.
        let by = |t: dxbc::Prog| {
            parsed
                .iter()
                .position(|s| s.as_ref().is_some_and(|s| s.prog == t))
                .unwrap_or(usize::MAX)
        };
        let (i_vs, i_hs, i_ds, i_ps, i_cs) = (
            by(dxbc::Prog::Vs),
            by(dxbc::Prog::Hs),
            by(dxbc::Prog::Ds),
            by(dxbc::Prog::Ps),
            by(dxbc::Prog::Cs),
        );
        let get = |i: usize| parsed.get(i).and_then(|s| s.as_ref());
        let mut link = Link::default();
        if let Some(ps) = get(i_ps) {
            link.varyings = wgsl::fragment_varyings(ps);
        }
        if let Some(vs) = get(i_vs) {
            link.cp = wgsl::cp_layout(vs);
        }
        if let Some(hs) = get(i_hs) {
            link.pc = wgsl::pc_layout(hs);
        }
        let tess = get(i_ds).is_some();
        let mk = |i: usize, mode: Mode| -> Result<Option<StageCode>, String> {
            match get(i) {
                Some(sh) => stage(gpu, label, &p.stages[i], sh, mode, &link).map(Some),
                None => Ok(None),
            }
        };
        let vs = if tess { None } else { mk(i_vs, Mode::Vertex)? };
        let vs_buf = if tess {
            mk(i_vs, Mode::VertexToBuffer)?
        } else {
            None
        };
        let hs = mk(i_hs, Mode::Hull)?;
        let ds = mk(i_ds, Mode::Domain)?;
        let ps = mk(i_ps, Mode::Fragment)?;
        let cs = mk(i_cs, Mode::Compute)?;
        let v = wgpu::ShaderStages::VERTEX;
        let f = wgpu::ShaderStages::FRAGMENT;
        let c = wgpu::ShaderStages::COMPUTE;
        let layouts = Layouts {
            raster: vs
                .as_ref()
                .map(|_| pipeline_layout(gpu, &[entries(vs.as_ref(), v), entries(ps.as_ref(), f)])),
            raster_tess: ds.as_ref().map(|_| {
                pipeline_layout(
                    gpu,
                    &[
                        entries(ds.as_ref(), v),
                        entries(ps.as_ref(), f),
                        vec![
                            storage_entry(0, v, true),
                            storage_entry(1, v, true),
                            storage_entry(2, v, true),
                            storage_entry(3, v, true),
                        ],
                    ],
                )
            }),
            vs_buf: vs_buf.as_ref().map(|_| {
                pipeline_layout(
                    gpu,
                    &[
                        entries(vs_buf.as_ref(), c),
                        vec![],
                        vec![
                            storage_entry(0, c, false),
                            storage_entry(1, c, true),
                            uniform_entry(2, c),
                        ],
                    ],
                )
            }),
            hs: hs.as_ref().map(|_| {
                pipeline_layout(
                    gpu,
                    &[
                        entries(hs.as_ref(), c),
                        vec![],
                        vec![
                            storage_entry(0, c, true),
                            storage_entry(1, c, true),
                            storage_entry(2, c, false),
                            uniform_entry(3, c),
                        ],
                    ],
                )
            }),
            cs: cs
                .as_ref()
                .map(|_| pipeline_layout(gpu, &[entries(cs.as_ref(), c)])),
        };
        Ok(Program {
            layouts,
            name: t.name,
            layers: t
                .layers
                .get(k)
                .map_or_else(|| t.layers.clone(), |l| vec![*l]),
            states: p.states.clone(),
            samplers: p.samplers.clone(),
            vs,
            vs_buf,
            hs,
            ds,
            ps,
            cs,
            link,
            template: t.clone(),
            pipelines: Default::default(),
            computes: Default::default(),
        })
    }

    pub fn tessellated(&self) -> bool {
        self.ds.is_some()
    }

    pub fn state(&self, id: u32) -> Option<u32> {
        self.states.iter().find(|s| s.0 == id).map(|s| s.1)
    }

    pub fn pipeline(&self, gpu: &Gpu, key: &PipeKey) -> wgpu::RenderPipeline {
        if let Some(p) = self.pipelines.borrow().get(key) {
            return p.clone();
        }
        let vs = if key.tess {
            self.ds.as_ref()
        } else {
            self.vs.as_ref()
        }
        .expect("vertex stage");
        let st = |id| self.state(id);
        let blend_factor = |v: Option<u32>| -> wgpu::BlendFactor {
            use wgpu::BlendFactor as B;
            match v.unwrap_or(2) {
                1 => B::Zero,
                2 => B::One,
                3 => B::Src,
                4 => B::OneMinusSrc,
                5 => B::SrcAlpha,
                6 => B::OneMinusSrcAlpha,
                7 => B::DstAlpha,
                8 => B::OneMinusDstAlpha,
                9 => B::Dst,
                10 => B::OneMinusDst,
                11 => B::SrcAlphaSaturated,
                14 => B::Constant,
                15 => B::OneMinusConstant,
                16 => B::Src1,
                17 => B::OneMinusSrc1,
                18 => B::Src1Alpha,
                19 => B::OneMinusSrc1Alpha,
                _ => B::One,
            }
        };
        let blend_op = |v: Option<u32>| -> wgpu::BlendOperation {
            use wgpu::BlendOperation as O;
            match v.unwrap_or(1) {
                2 => O::Subtract,
                3 => O::ReverseSubtract,
                4 => O::Min,
                5 => O::Max,
                _ => O::Add,
            }
        };
        let independent = st(rs::INDEPENDENT_BLEND).unwrap_or(0) != 0;
        let targets: Vec<Option<wgpu::ColorTargetState>> = key
            .colors
            .iter()
            .enumerate()
            .map(|(i, &format)| {
                let i = if independent { i as u32 } else { 0 };
                let enable = st(rs::BLEND_ENABLE + i).unwrap_or(0) != 0;
                let color = wgpu::BlendComponent {
                    src_factor: blend_factor(st(rs::SRC_BLEND + i)),
                    dst_factor: blend_factor(st(rs::DEST_BLEND + i).or(Some(1))),
                    operation: blend_op(st(rs::BLEND_OP + i)),
                };
                let sep = st(rs::SEPARATE_ALPHA + i).unwrap_or(0) != 0;
                let alpha = if sep {
                    wgpu::BlendComponent {
                        src_factor: blend_factor(st(rs::SRC_BLEND_ALPHA + i)),
                        dst_factor: blend_factor(st(rs::DEST_BLEND_ALPHA + i).or(Some(1))),
                        operation: blend_op(st(rs::BLEND_OP_ALPHA + i)),
                    }
                } else {
                    color
                };
                // Alpha factors may not use color terms in WebGPU's model; D3D maps
                // SRC_COLOR in alpha to SRC_ALPHA.
                let fix = |f: wgpu::BlendFactor| match f {
                    wgpu::BlendFactor::Src => wgpu::BlendFactor::SrcAlpha,
                    wgpu::BlendFactor::OneMinusSrc => wgpu::BlendFactor::OneMinusSrcAlpha,
                    wgpu::BlendFactor::Dst => wgpu::BlendFactor::DstAlpha,
                    wgpu::BlendFactor::OneMinusDst => wgpu::BlendFactor::OneMinusDstAlpha,
                    x => x,
                };
                let alpha = wgpu::BlendComponent {
                    src_factor: fix(alpha.src_factor),
                    dst_factor: fix(alpha.dst_factor),
                    ..alpha
                };
                let mask = st(rs::WRITE_MASK + i).unwrap_or(15);
                let writes = self
                    .ps
                    .as_ref()
                    .is_none_or(|ps| ps.reflect.targets.contains(&{ i }) || !independent);
                Some(wgpu::ColorTargetState {
                    format,
                    blend: enable.then_some(wgpu::BlendState { color, alpha }),
                    write_mask: if writes {
                        wgpu::ColorWrites::from_bits_truncate(mask)
                    } else {
                        wgpu::ColorWrites::empty()
                    },
                })
            })
            .collect();
        let cmp = |v: Option<u32>| -> wgpu::CompareFunction {
            use wgpu::CompareFunction as C;
            match v.unwrap_or(2) {
                1 => C::Never,
                2 => C::Less,
                3 => C::Equal,
                4 => C::LessEqual,
                5 => C::Greater,
                6 => C::NotEqual,
                7 => C::GreaterEqual,
                _ => C::Always,
            }
        };
        let sop = |v: Option<u32>| -> wgpu::StencilOperation {
            use wgpu::StencilOperation as S;
            match v.unwrap_or(1) {
                2 => S::Zero,
                3 => S::Replace,
                4 => S::IncrementClamp,
                5 => S::DecrementClamp,
                6 => S::Invert,
                7 => S::IncrementWrap,
                8 => S::DecrementWrap,
                _ => S::Keep,
            }
        };
        let depth = key.depth.map(|format| {
            let z = st(rs::Z_ENABLE).unwrap_or(1) != 0;
            let stencil = st(rs::STENCIL_ENABLE).unwrap_or(0) != 0 && format.has_stencil_aspect();
            wgpu::DepthStencilState {
                format,
                depth_write_enabled: Some(z && st(rs::Z_WRITE_ENABLE).unwrap_or(1) != 0),
                depth_compare: Some(if z {
                    cmp(st(rs::Z_FUNC))
                } else {
                    wgpu::CompareFunction::Always
                }),
                stencil: if stencil {
                    wgpu::StencilState {
                        front: wgpu::StencilFaceState {
                            compare: cmp(st(rs::STENCIL_FUNC)),
                            fail_op: sop(st(rs::STENCIL_FAIL)),
                            depth_fail_op: sop(st(rs::STENCIL_Z_FAIL)),
                            pass_op: sop(st(rs::STENCIL_PASS)),
                        },
                        back: wgpu::StencilFaceState {
                            compare: cmp(st(rs::STENCIL_FUNC_BACK)),
                            fail_op: sop(st(rs::STENCIL_FAIL_BACK)),
                            depth_fail_op: sop(st(rs::STENCIL_Z_FAIL_BACK)),
                            pass_op: sop(st(rs::STENCIL_PASS_BACK)),
                        },
                        read_mask: st(rs::STENCIL_MASK).unwrap_or(255),
                        write_mask: st(rs::STENCIL_WRITE_MASK).unwrap_or(255),
                    }
                } else {
                    wgpu::StencilState::default()
                },
                bias: wgpu::DepthBiasState {
                    constant: st(rs::DEPTH_BIAS).unwrap_or(0) as i32,
                    slope_scale: f32::from_bits(st(rs::SLOPE_SCALE_DEPTH_BIAS).unwrap_or(0)),
                    clamp: f32::from_bits(st(rs::DEPTH_BIAS_CLAMP).unwrap_or(0)),
                },
            }
        });
        let cull = match st(rs::CULL_MODE).unwrap_or(3) {
            2 => Some(wgpu::Face::Front),
            3 => Some(wgpu::Face::Back),
            _ => None,
        };
        let front_ccw = st(rs::FRONT_CCW).unwrap_or(0) != 0;
        let wire = key.wireframe || st(rs::FILL_MODE) == Some(2);
        let layout = if key.tess {
            self.layouts.raster_tess.as_ref()
        } else {
            self.layouts.raster.as_ref()
        };
        let desc = wgpu::RenderPipelineDescriptor {
            label: None,
            layout,
            vertex: wgpu::VertexState {
                module: &vs.module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &key.vertex,
            },
            primitive: wgpu::PrimitiveState {
                topology: key.topology,
                strip_index_format: None,
                // D3D measures winding in y-down screen space, WebGPU in y-up NDC.
                front_face: if front_ccw {
                    wgpu::FrontFace::Cw
                } else {
                    wgpu::FrontFace::Ccw
                },
                cull_mode: cull,
                unclipped_depth: false,
                polygon_mode: if wire
                    && gpu
                        .device
                        .features()
                        .contains(wgpu::Features::POLYGON_MODE_LINE)
                {
                    wgpu::PolygonMode::Line
                } else {
                    wgpu::PolygonMode::Fill
                },
                conservative: false,
            },
            depth_stencil: depth,
            multisample: wgpu::MultisampleState::default(),
            fragment: self.ps.as_ref().map(|ps| wgpu::FragmentState {
                module: &ps.module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        };
        let p = gpu.device.create_render_pipeline(&desc);
        self.pipelines.borrow_mut().insert(key.clone(), p.clone());
        p
    }

    /// 0: VS to buffer, 1: HS, 2: CS.
    pub fn compute(&self, gpu: &Gpu, which: u8) -> Option<wgpu::ComputePipeline> {
        if let Some(p) = self.computes.borrow().get(&which) {
            return Some(p.clone());
        }
        let s = match which {
            0 => self.vs_buf.as_ref(),
            1 => self.hs.as_ref(),
            _ => self.cs.as_ref(),
        }?;
        let layout = match which {
            0 => self.layouts.vs_buf.as_ref(),
            1 => self.layouts.hs.as_ref(),
            _ => self.layouts.cs.as_ref(),
        };
        let p = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout,
                module: &s.module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
        self.computes.borrow_mut().insert(which, p.clone());
        Some(p)
    }
}

/// Programs of all libraries by shader name: name → context → passes (template
/// indices in fallback order, with conditions).
pub struct Programs {
    pub libs: Vec<Library>,
    /// (lib, template) → compiled program
    cache: std::cell::RefCell<HashMap<(usize, usize, usize), std::rc::Rc<Program>>>,
    pub index: HashMap<u32, (usize, usize)>,
}

impl Programs {
    pub fn new(libs: Vec<Library>) -> Self {
        let mut index = HashMap::new();
        for (li, l) in libs.iter().enumerate() {
            for (si, s) in l.shaders.iter().enumerate() {
                index.entry(s.name).or_insert((li, si));
            }
        }
        Programs {
            libs,
            cache: Default::default(),
            index,
        }
    }

    /// The pass templates of a shader in a context, after picking the first one
    /// whose condition holds (render caps: feature_level DX11_0).
    pub fn passes(&self, gpu: &Gpu, shader: u32, context: u32) -> Vec<std::rc::Rc<Program>> {
        let Some(&(li, si)) = self.index.get(&shader) else {
            return Vec::new();
        };
        let lib = &self.libs[li];
        let s = &lib.shaders[si];
        let Some((_, passes)) = s.contexts.iter().find(|c| c.0 == context) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        // A context lists alternatives; the first whose condition holds is used.
        if let Some(p) = passes.iter().find(|p| condition_holds(&p.condition))
            && let Some(ti) = lib.templates.iter().position(|t| t.name == p.template)
        {
            for k in 0..self.libs[li].programs[ti].len() {
                if let Some(prog) = self.program_k(gpu, li, ti, k) {
                    out.push(prog);
                }
            }
        }
        out
    }

    pub fn program(&self, gpu: &Gpu, li: usize, ti: usize) -> Option<std::rc::Rc<Program>> {
        self.program_k(gpu, li, ti, 0)
    }

    pub fn program_k(
        &self,
        gpu: &Gpu,
        li: usize,
        ti: usize,
        k: usize,
    ) -> Option<std::rc::Rc<Program>> {
        if let Some(p) = self.cache.borrow().get(&(li, ti, k)) {
            return Some(p.clone());
        }
        let label = format!("{li}_{ti}_{k}");
        match Program::new(gpu, &self.libs[li], ti, k, &label) {
            Ok(p) => {
                let p = std::rc::Rc::new(p);
                self.cache.borrow_mut().insert((li, ti, k), p.clone());
                Some(p)
            }
            Err(e) => {
                log(&format!("program {label}: {e}"));
                None
            }
        }
    }
}

fn condition_holds(c: &crate::res::sjson::Value) -> bool {
    use crate::res::sjson::Value;
    match c {
        Value::Nil => true,
        Value::Object(kv) => kv.iter().all(|(k, v)| match (k.as_str(), v.str()) {
            ("feature_level", Some(f)) => f == "DX11_0" || f == "DX10_0" || f == "DX10_1",
            _ => true,
        }),
        _ => true,
    }
}

pub fn log(s: &str) {
    #[cfg(target_arch = "wasm32")]
    web_sys_log(s);
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{s}");
}

#[cfg(target_arch = "wasm32")]
fn web_sys_log(s: &str) {
    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = console)]
        fn log(s: &str);
    }
    log(s);
}
