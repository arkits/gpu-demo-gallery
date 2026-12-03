//! Original D3D11 shaders (translated to WGSL) bound into wgpu pipelines.
//!
//! Bindings follow `shader::wgsl`: stage resources live in group 0 (VS) and
//! group 1 (PS) at `CB_BASE + cb`, `TEX_BASE + t`, `SAMP_BASE + s`.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::gpu::Gpu;
use crate::shader::dxbc::{self, Shader};
use crate::shader::wgsl::{self, Link, Mode, Reflect};

pub struct Stage {
    pub dxbc: Vec<u8>,
    pub module: wgpu::ShaderModule,
    pub reflect: Reflect,
    pub shader: Shader,
}

pub fn dump_dir() -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var("APOLLO_DUMP_WGSL").ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
}

pub fn stage(
    gpu: &Gpu,
    label: &str,
    dxbc: &[u8],
    sh: &Shader,
    mode: Mode,
    link: &Link,
) -> Result<Stage, String> {
    let out = wgsl::translate(sh, mode, link).map_err(|e| format!("{label}: {e}"))?;
    if let Some(d) = dump_dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(
            format!(
                "{d}/{}_{mode:?}.wgsl",
                label.replace(['/', ' ', ':', '<', '>'], "_")
            ),
            &out.wgsl,
        );
    }
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(out.wgsl.into()),
        });
    Ok(Stage {
        dxbc: dxbc.to_vec(),
        module,
        reflect: out.reflect,
        shader: sh.clone(),
    })
}

fn tex_binding(ty: &str) -> (wgpu::TextureSampleType, wgpu::TextureViewDimension) {
    use wgpu::TextureSampleType as S;
    use wgpu::TextureViewDimension as D;
    let f = S::Float { filterable: true };
    match ty {
        "texture_3d<f32>" => (f, D::D3),
        "texture_cube<f32>" => (f, D::Cube),
        "texture_cube_array<f32>" => (f, D::CubeArray),
        "texture_2d_array<f32>" => (f, D::D2Array),
        "texture_depth_2d" => (S::Depth, D::D2),
        "texture_depth_2d_array" => (S::Depth, D::D2Array),
        "texture_depth_cube" => (S::Depth, D::Cube),
        "texture_2d<u32>" => (S::Uint, D::D2),
        "texture_2d<i32>" => (S::Sint, D::D2),
        "texture_3d<u32>" => (S::Uint, D::D3),
        _ => (f, D::D2),
    }
}

pub fn entries(s: Option<&Stage>, vis: wgpu::ShaderStages) -> Vec<wgpu::BindGroupLayoutEntry> {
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
        let (sample_type, view_dimension) = tex_binding(ty);
        out.push(wgpu::BindGroupLayoutEntry {
            binding: wgsl::TEX_BASE + slot,
            visibility: vis,
            ty: B::Texture {
                sample_type,
                view_dimension,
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
    if s.reflect.rt_index {
        out.push(wgpu::BindGroupLayoutEntry {
            binding: wgsl::RT_INDEX_BINDING,
            visibility: vis,
            ty: B::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    for &(slot, fmt, dim) in &s.reflect.storage_textures {
        out.push(wgpu::BindGroupLayoutEntry {
            binding: wgsl::UAV_BASE + slot,
            visibility: vis,
            ty: B::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: storage_format(fmt),
                view_dimension: match dim {
                    2 => wgpu::TextureViewDimension::D1,
                    4 => wgpu::TextureViewDimension::D2Array,
                    5 => wgpu::TextureViewDimension::D3,
                    _ => wgpu::TextureViewDimension::D2,
                },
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

/// wgpu format of a WGSL storage texel format name.
pub fn storage_format(f: &str) -> wgpu::TextureFormat {
    use wgpu::TextureFormat as T;
    match f {
        "rgba32float" => T::Rgba32Float,
        "r32float" => T::R32Float,
        "r32uint" => T::R32Uint,
        "rgba8unorm" => T::Rgba8Unorm,
        "rgba32uint" => T::Rgba32Uint,
        _ => T::Rgba16Float,
    }
}

/// A compute shader (CS) and its pipeline; resources in group 0.
pub struct ComputeProgram {
    pub cs: Stage,
    pub group: wgpu::BindGroupLayout,
    pub pipeline: wgpu::ComputePipeline,
}

impl ComputeProgram {
    pub fn new(gpu: &Gpu, label: &str, cs: &[u8], link: &Link) -> Result<ComputeProgram, String> {
        let sh = dxbc::parse(cs).map_err(|e| format!("{label}: {e}"))?;
        let cs = stage(gpu, label, cs, &sh, Mode::Compute, link)?;
        let group = gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(label),
            entries: &entries(Some(&cs), wgpu::ShaderStages::COMPUTE),
        });
        let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(&group)],
            immediate_size: 0,
        });
        let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            module: &cs.module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(ComputeProgram { cs, group, pipeline })
    }
}

/// Blend states that differ per render target.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TargetBlends {
    Uniform,
    /// DBM_Translucent in the GBuffer stage (TStaticBlendState of 0x1021a60):
    /// SceneColor += emissive * alpha; GBufferA kept; GBufferB, C lerp by
    /// alpha (RGB); GBufferD lerp by alpha (R).
    DecalTranslucent,
    /// as `DecalTranslucent` for a material with a normal: GBufferA (normal)
    /// lerps by alpha too (TStaticBlendState of 0x1021820)
    DecalTranslucentNormal,
}

impl TargetBlends {
    fn get(self, i: usize, blend: Option<wgpu::BlendState>, mask: wgpu::ColorWrites) -> (Option<wgpu::BlendState>, wgpu::ColorWrites) {
        use wgpu::{BlendComponent as C, BlendFactor as F, BlendOperation as O};
        let keep_alpha = C { src_factor: F::Zero, dst_factor: F::One, operation: O::Add };
        let rgb = wgpu::ColorWrites::COLOR;
        match self {
            TargetBlends::Uniform => (blend, mask),
            TargetBlends::DecalTranslucent | TargetBlends::DecalTranslucentNormal => match i {
                0 => (Some(wgpu::BlendState { color: C { src_factor: F::SrcAlpha, dst_factor: F::One, operation: O::Add }, alpha: keep_alpha }), rgb),
                1 if self == TargetBlends::DecalTranslucentNormal => {
                    (Some(wgpu::BlendState { color: C { src_factor: F::SrcAlpha, dst_factor: F::OneMinusSrcAlpha, operation: O::Add }, alpha: keep_alpha }), rgb)
                }
                1 => (Some(wgpu::BlendState { color: keep_alpha, alpha: keep_alpha }), rgb),
                2 | 3 => (Some(wgpu::BlendState { color: C { src_factor: F::SrcAlpha, dst_factor: F::OneMinusSrcAlpha, operation: O::Add }, alpha: keep_alpha }), rgb),
                4 => (Some(wgpu::BlendState { color: C { src_factor: F::SrcAlpha, dst_factor: F::OneMinusSrcAlpha, operation: O::Add }, alpha: keep_alpha }), wgpu::ColorWrites::RED),
                _ => (None, wgpu::ColorWrites::empty()),
            },
        }
    }
}

/// D3D11-style fixed-function state for one draw.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct States {
    pub cull: Option<wgpu::Face>,
    /// D3D front face is clockwise; UE flips it for negative determinants.
    pub front_ccw: bool,
    pub depth_write: bool,
    pub depth_compare: wgpu::CompareFunction,
    pub blend: Option<wgpu::BlendState>,
    pub write_mask: wgpu::ColorWrites,
    pub depth_bias: i32,
    pub slope_bias_bits: u32,
    pub stencil: Option<StencilState>,
    /// per-target blend set instead of `blend`/`write_mask` (decals)
    pub target_blends: TargetBlends,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct StencilState {
    pub compare: wgpu::CompareFunction,
    pub pass: wgpu::StencilOperation,
    pub read_mask: u32,
    pub write_mask: u32,
}

impl Default for States {
    fn default() -> Self {
        States {
            cull: Some(wgpu::Face::Back),
            front_ccw: false,
            depth_write: true,
            // UE4 uses reversed Z: nearer is greater.
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
            depth_bias: 0,
            slope_bias_bits: 0,
            stencil: None,
            target_blends: TargetBlends::Uniform,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PipeKey {
    pub vertex: Vec<wgpu::VertexBufferLayout<'static>>,
    pub colors: Vec<wgpu::TextureFormat>,
    pub depth: Option<wgpu::TextureFormat>,
    pub states: States,
    pub topology: wgpu::PrimitiveTopology,
}

pub struct Program {
    pub label: String,
    /// the vertex stage: the VS, or for a tessellated program the DS
    pub vs: Stage,
    pub ps: Option<Stage>,
    pub layout: wgpu::PipelineLayout,
    pub groups: Vec<wgpu::BindGroupLayout>,
    pipelines: RefCell<HashMap<PipeKey, wgpu::RenderPipeline>>,
    pub tess: Option<TessStages>,
}

/// The compute stages of a tessellated program (see `tess`).
pub struct TessStages {
    pub link: Link,
    pub vs_buf: Stage,
    pub hs: Stage,
    pub vs_pipe: wgpu::ComputePipeline,
    pub hs_pipe: wgpu::ComputePipeline,
    /// group 0 layouts of the VS and HS
    pub g0_vs: wgpu::BindGroupLayout,
    pub g0_hs: wgpu::BindGroupLayout,
}

fn sig_layout(sig: &[dxbc::SigElem]) -> wgsl::CpLayout {
    wgsl::CpLayout {
        elems: sig.iter().map(|e| (e.name.to_ascii_uppercase(), e.index, e.reg, e.mask.trailing_zeros())).collect(),
        regs: sig.iter().map(|e| e.reg + 1).max().unwrap_or(0),
    }
}

impl Program {
    pub fn new(gpu: &Gpu, label: &str, vs: &[u8], ps: Option<&[u8]>) -> Result<Program, String> {
        Self::new_sampling(gpu, label, vs, ps, true)
    }

    /// `filtered` false: every float texture of the fragment stage is read
    /// without filtering (point samplers, loads and gathers only), so a depth
    /// buffer can be bound as it is, as D3D binds one.
    pub fn new_sampling(gpu: &Gpu, label: &str, vs: &[u8], ps: Option<&[u8]>, filtered: bool) -> Result<Program, String> {
        let vsh = dxbc::parse(vs).map_err(|e| format!("{label} vs: {e}"))?;
        let psh = match ps {
            Some(p) => Some(dxbc::parse(p).map_err(|e| format!("{label} ps: {e}"))?),
            None => None,
        };
        let mut link = Link::default();
        if let Some(ps) = &psh {
            link.varyings = wgsl::fragment_varyings(ps);
        }
        let vs = stage(gpu, label, vs, &vsh, Mode::Vertex, &link)?;
        let ps = match &psh {
            Some(p) => Some(stage(gpu, label, ps.unwrap(), p, Mode::Fragment, &link)?),
            None => None,
        };
        let g0 = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("vs"),
                entries: &entries(Some(&vs), wgpu::ShaderStages::VERTEX),
            });
        let g1 = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("ps"),
                entries: &entries(ps.as_ref(), wgpu::ShaderStages::FRAGMENT)
                    .into_iter()
                    .map(|mut e| {
                        if !filtered {
                            match &mut e.ty {
                                wgpu::BindingType::Texture { sample_type: s @ wgpu::TextureSampleType::Float { .. }, .. } => *s = wgpu::TextureSampleType::Float { filterable: false },
                                wgpu::BindingType::Sampler(s @ wgpu::SamplerBindingType::Filtering) => *s = wgpu::SamplerBindingType::NonFiltering,
                                _ => {}
                            }
                        }
                        e
                    })
                    .collect::<Vec<_>>(),
            });
        let layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(&g0), Some(&g1)],
                immediate_size: 0,
            });
        Ok(Program {
            label: label.to_string(),
            vs,
            ps,
            layout,
            groups: vec![g0, g1],
            pipelines: Default::default(),
            tess: None,
        })
    }

    /// A tessellated program: VS (run as compute), HS, DS, PS.
    pub fn new_tess(
        gpu: &Gpu,
        label: &str,
        layouts: &super::tess::Layouts,
        vs: &[u8],
        hs: &[u8],
        ds: &[u8],
        ps: Option<&[u8]>,
    ) -> Result<Program, String> {
        let p = |b: &[u8], what: &str| dxbc::parse(b).map_err(|e| format!("{label} {what}: {e}"));
        let (vsh, hsh, dsh) = (p(vs, "vs")?, p(hs, "hs")?, p(ds, "ds")?);
        let psh = match ps {
            Some(b) => Some(p(b, "ps")?),
            None => None,
        };
        let (in_cps, out_cps) = wgsl::hs_counts(&hsh);
        let has_cp_phase = hsh.ins.iter().any(|i| i.op == dxbc::op::HS_CONTROL_POINT_PHASE);
        let link = Link {
            varyings: psh.as_ref().map(wgsl::fragment_varyings).unwrap_or_default(),
            cp: wgsl::cp_layout(&vsh),
            pc: wgsl::pc_layout(&hsh),
            hcp: if has_cp_phase { sig_layout(&hsh.osgn) } else { Default::default() },
            in_cps,
            out_cps,
            uav_formats: Vec::new(),
        };
        let vs_buf = stage(gpu, label, vs, &vsh, Mode::VertexToBuffer, &link)?;
        let hs = stage(gpu, label, hs, &hsh, Mode::Hull, &link)?;
        let ds = stage(gpu, label, ds, &dsh, Mode::Domain, &link)?;
        let ps = match (&psh, ps) {
            (Some(sh), Some(b)) => Some(stage(gpu, label, b, sh, Mode::Fragment, &link)?),
            _ => None,
        };
        let bgl = |l: &str, s: Option<&Stage>, vis| {
            gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(l), entries: &entries(s, vis) })
        };
        let g0 = bgl("ds", Some(&ds), wgpu::ShaderStages::VERTEX);
        let g1 = bgl("ps", ps.as_ref(), wgpu::ShaderStages::FRAGMENT);
        let g0_vs = bgl("vs", Some(&vs_buf), wgpu::ShaderStages::COMPUTE);
        let g0_hs = bgl("hs", Some(&hs), wgpu::ShaderStages::COMPUTE);
        let empty = bgl("empty", None, wgpu::ShaderStages::COMPUTE);
        let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(&g0), Some(&g1), Some(&layouts.ds)],
            immediate_size: 0,
        });
        let compute = |st: &Stage, g0: &wgpu::BindGroupLayout, g2: &wgpu::BindGroupLayout| {
            let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(g0), Some(&empty), Some(g2)],
                immediate_size: 0,
            });
            gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&pl),
                module: &st.module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let vs_pipe = compute(&vs_buf, &g0_vs, &layouts.vs);
        let hs_pipe = compute(&hs, &g0_hs, &layouts.hs);
        Ok(Program {
            label: label.to_string(),
            vs: ds,
            ps,
            layout,
            groups: vec![g0, g1],
            pipelines: Default::default(),
            tess: Some(TessStages { link, vs_buf, hs, vs_pipe, hs_pipe, g0_vs, g0_hs }),
        })
    }

    pub fn pipeline(&self, gpu: &Gpu, key: &PipeKey) -> wgpu::RenderPipeline {
        if let Some(p) = self.pipelines.borrow().get(key) {
            return p.clone();
        }
        let targets: Vec<Option<wgpu::ColorTargetState>> = key
            .colors
            .iter()
            .enumerate()
            .map(|(i, &format)| {
                let used = self
                    .ps
                    .as_ref()
                    .is_some_and(|p| p.reflect.targets.contains(&(i as u32)));
                let (blend, mask) = key.states.target_blends.get(i, key.states.blend, key.states.write_mask);
                Some(wgpu::ColorTargetState {
                    format,
                    blend,
                    write_mask: if used { mask } else { wgpu::ColorWrites::empty() },
                })
            })
            .collect();
        let st = key.states;
        let depth_stencil = key.depth.map(|format| wgpu::DepthStencilState {
            format,
            depth_write_enabled: Some(st.depth_write),
            depth_compare: Some(st.depth_compare),
            stencil: match st.stencil {
                Some(s) => {
                    let face = wgpu::StencilFaceState {
                        compare: s.compare,
                        fail_op: wgpu::StencilOperation::Keep,
                        depth_fail_op: wgpu::StencilOperation::Keep,
                        pass_op: s.pass,
                    };
                    wgpu::StencilState {
                        front: face,
                        back: face,
                        read_mask: s.read_mask,
                        write_mask: s.write_mask,
                    }
                }
                None => Default::default(),
            },
            bias: wgpu::DepthBiasState {
                constant: st.depth_bias,
                slope_scale: f32::from_bits(st.slope_bias_bits),
                clamp: 0.0,
            },
        });
        let p = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&self.label),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module: &self.vs.module,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    buffers: &key.vertex.iter().cloned().map(Some).collect::<Vec<_>>(),
                },
                fragment: self.ps.as_ref().map(|ps| wgpu::FragmentState {
                    module: &ps.module,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                primitive: wgpu::PrimitiveState {
                    topology: key.topology,
                    front_face: if st.front_ccw {
                        wgpu::FrontFace::Ccw
                    } else {
                        wgpu::FrontFace::Cw
                    },
                    cull_mode: st.cull,
                    ..Default::default()
                },
                depth_stencil,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        self.pipelines.borrow_mut().insert(key.clone(), p.clone());
        p
    }
}
