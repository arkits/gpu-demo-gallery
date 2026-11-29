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
    pub vs: Stage,
    pub ps: Option<Stage>,
    pub layout: wgpu::PipelineLayout,
    pub groups: Vec<wgpu::BindGroupLayout>,
    pipelines: RefCell<HashMap<PipeKey, wgpu::RenderPipeline>>,
}

impl Program {
    pub fn new(gpu: &Gpu, label: &str, vs: &[u8], ps: Option<&[u8]>) -> Result<Program, String> {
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
                entries: &entries(ps.as_ref(), wgpu::ShaderStages::FRAGMENT),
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
                Some(wgpu::ColorTargetState {
                    format,
                    blend: key.states.blend,
                    write_mask: if used {
                        key.states.write_mask
                    } else {
                        wgpu::ColorWrites::empty()
                    },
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
