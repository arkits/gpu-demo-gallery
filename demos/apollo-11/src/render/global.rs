//! Global shaders (GlobalShaderCache) bound by parameter name, the way the
//! engine's FShaderParameter / FShaderResourceParameter bindings do.

use std::collections::HashMap;
use std::rc::Rc;

use super::program::Program;
use crate::gpu::Gpu;
use crate::shader::wgsl;
use crate::ue::global::GlobalShaders;
use crate::ue::shrec::{self, Param};

pub struct GlobalProgram {
    pub prog: Program,
    pub params: [Vec<Param>; 2],
    pub ubs: [Vec<(String, u32)>; 2],
}

/// A resource a pass offers by parameter name.
pub enum Res<'a> {
    Tex(&'a wgpu::TextureView),
    Sampler(&'a wgpu::Sampler),
    /// a typed UAV (RWTexture)
    Storage(&'a wgpu::TextureView),
}

pub struct Inputs<'a> {
    /// uniform buffers by struct name (e.g. "FViewUniformShaderParameters")
    pub ubs: Vec<(&'a str, &'a wgpu::Buffer)>,
    /// loose constants by parameter name
    pub consts: Vec<(&'a str, Vec<f32>)>,
    /// textures and samplers by parameter name
    pub res: Vec<(&'a str, Res<'a>)>,
}

impl<'a> Inputs<'a> {
    pub fn new() -> Self {
        Inputs {
            ubs: Vec::new(),
            consts: Vec::new(),
            res: Vec::new(),
        }
    }
    pub fn ub(mut self, name: &'a str, b: &'a wgpu::Buffer) -> Self {
        self.ubs.push((name, b));
        self
    }
    pub fn c(mut self, name: &'a str, v: &[f32]) -> Self {
        self.consts.push((name, v.to_vec()));
        self
    }
    pub fn tex(mut self, name: &'a str, v: &'a wgpu::TextureView) -> Self {
        self.res.push((name, Res::Tex(v)));
        self
    }
    pub fn samp(mut self, name: &'a str, s: &'a wgpu::Sampler) -> Self {
        self.res.push((name, Res::Sampler(s)));
        self
    }
    pub fn storage(mut self, name: &'a str, v: &'a wgpu::TextureView) -> Self {
        self.res.push((name, Res::Storage(v)));
        self
    }
    /// texture + `<name>Sampler`
    pub fn ts(self, name: &'a str, v: &'a wgpu::TextureView, s: &'a wgpu::Sampler) -> Self {
        let sname: &'a str = Box::leak(format!("{name}Sampler").into_boxed_str());
        self.tex(name, v).samp(sname, s)
    }
}

impl Default for Inputs<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl GlobalProgram {
    pub fn new(
        gpu: &Gpu,
        g: &GlobalShaders,
        vs: &str,
        ps: Option<&str>,
    ) -> Result<GlobalProgram, String> {
        Self::new_sampling(gpu, g, vs, ps, true)
    }

    /// See `Program::new_sampling`.
    pub fn new_sampling(
        gpu: &Gpu,
        g: &GlobalShaders,
        vs: &str,
        ps: Option<&str>,
        filtered: bool,
    ) -> Result<GlobalProgram, String> {
        let v = g.get(vs).ok_or(format!("no global shader {vs}"))?;
        let p = match ps {
            Some(ps) => Some(g.get(ps).ok_or(format!("no global shader {ps}"))?),
            None => None,
        };
        let prog = Program::new_sampling(
            gpu,
            &format!("{vs}+{}", ps.unwrap_or("")),
            &v.dxbc,
            p.map(|p| p.dxbc.as_slice()),
            filtered,
        )?;
        let vp = shrec::params(vs, &v.record, 0).unwrap_or_default();
        let pp = p
            .and_then(|p| shrec::params(&p.ty, &p.record, 0))
            .unwrap_or_default();
        Ok(GlobalProgram {
            prog,
            params: [vp, pp],
            ubs: [
                shrec::uniform_buffers(&v.record),
                p.map(|p| shrec::uniform_buffers(&p.record))
                    .unwrap_or_default(),
            ],
        })
    }

    /// Builds both stages' bind groups. Unknown inputs bind zero buffers /
    /// a black texture so the pipeline stays valid; `missing` collects names.
    pub fn bind(
        &self,
        gpu: &Gpu,
        dummies: &Dummies,
        inp: &Inputs,
        missing: &mut Vec<String>,
    ) -> Vec<wgpu::BindGroup> {
        let mut out = Vec::new();
        for (gi, st) in [Some(&self.prog.vs), self.prog.ps.as_ref()].into_iter().enumerate() {
            out.push(stage_group(gpu, dummies, st, &self.params[gi], &self.ubs[gi], &self.prog.groups[gi], inp, missing));
        }
        out
    }
}


/// One stage's bind group: uniform buffers by struct name, loose constants
/// and resources by parameter name (from the shader record).
#[allow(clippy::too_many_arguments)]
fn stage_group(
    gpu: &Gpu,
    dummies: &Dummies,
    st: Option<&super::program::Stage>,
    params: &[Param],
    ubs: &[(String, u32)],
    layout: &wgpu::BindGroupLayout,
    inp: &Inputs,
    missing: &mut Vec<String>,
) -> wgpu::BindGroup {
        let mut bufs: Vec<(u32, wgpu::Buffer)> = Vec::new();
        let mut views: Vec<(u32, wgpu::TextureView)> = Vec::new();
        let mut samplers: Vec<(u32, wgpu::Sampler)> = Vec::new();
        if let Some(st) = st {
            
            for &(slot, size) in &st.reflect.cbuffers {
                if let Some((name, _)) = ubs.iter().find(|u| u.1 == slot) {
                    if let Some((_, b)) = inp.ubs.iter().find(|u| u.0 == name) {
                        bufs.push((slot, (*b).clone()));
                    } else {
                        missing.push(format!("ub {name}"));
                        bufs.push((slot, dummies.zero_buffer(gpu, size as usize * 16)));
                    }
                    continue;
                }
                // $Globals: loose constants of this buffer
                let mut data = vec![0u8; (size as usize * 16).max(16)];
                for p in params
                    .iter()
                    .filter(|p| p.kind == 'P' && p.bound() && p.buffer as u32 == slot)
                {
                    match inp.consts.iter().find(|c| c.0 == p.name) {
                        Some((_, v)) => {
                            let bytes: &[u8] = bytemuck::cast_slice(v);
                            let n = bytes.len().min(p.size as usize);
                            let o = p.slot as usize;
                            if o + n <= data.len() {
                                data[o..o + n].copy_from_slice(&bytes[..n]);
                            }
                        }
                        None => missing.push(format!("const {}", p.name)),
                    }
                }
                bufs.push((slot, gpu.frame_uniform("globals", &data)));
            }
            for &(slot, ty) in &st.reflect.textures {
                let name = params
                    .iter()
                    .find(|p| {
                        p.kind == 'R'
                            && p.bound()
                            && p.slot as u32 == slot
                            && !p.name.ends_with("Sampler")
                    })
                    .map(|p| p.name);
                let v = name
                    .and_then(|n| inp.res.iter().find(|r| r.0 == n))
                    .and_then(|r| {
                        if let Res::Tex(v) = &r.1 {
                            Some((*v).clone())
                        } else {
                            None
                        }
                    });
                match v {
                    Some(v) => views.push((slot, v)),
                    None => {
                        missing.push(format!("texture {} (t{slot})", name.unwrap_or("?")));
                        views.push((slot, dummies.view(gpu, ty)));
                    }
                }
            }
            for &(slot, cmp) in &st.reflect.samplers {
                let name = params
                    .iter()
                    .find(|p| {
                        p.kind == 'R'
                            && p.bound()
                            && p.slot as u32 == slot
                            && p.name.ends_with("Sampler")
                    })
                    .map(|p| p.name);
                let s = name
                    .and_then(|n| inp.res.iter().find(|r| r.0 == n))
                    .and_then(|r| {
                        if let Res::Sampler(s) = &r.1 {
                            Some((*s).clone())
                        } else {
                            None
                        }
                    });
                samplers.push((
                    slot,
                    s.unwrap_or_else(|| {
                        if cmp {
                            dummies.cmp_sampler.clone()
                        } else {
                            dummies.sampler.clone()
                        }
                    }),
                ));
            }
        }
        let mut entries: Vec<wgpu::BindGroupEntry> = Vec::new();
        let mut storages: Vec<(u32, wgpu::TextureView)> = Vec::new();
        if let Some(st) = st {
            for &(slot, _, _) in &st.reflect.storage_textures {
                let v = params
                    .iter()
                    .filter(|p| p.kind == 'R' && p.bound() && p.slot as u32 == slot)
                    .find_map(|p| inp.res.iter().find(|r| r.0 == p.name).and_then(|r| if let Res::Storage(v) = &r.1 { Some((*v).clone()) } else { None }));
                match v {
                    Some(v) => storages.push((slot, v)),
                    None => missing.push(format!("storage texture u{slot}")),
                }
            }
        }
        for (slot, v) in &storages {
            entries.push(wgpu::BindGroupEntry {
                binding: wgsl::UAV_BASE + slot,
                resource: wgpu::BindingResource::TextureView(v),
            });
        }
        for (slot, b) in &bufs {
            entries.push(wgpu::BindGroupEntry {
                binding: wgsl::CB_BASE + slot,
                resource: b.as_entire_binding(),
            });
        }
        for (slot, v) in &views {
            entries.push(wgpu::BindGroupEntry {
                binding: wgsl::TEX_BASE + slot,
                resource: wgpu::BindingResource::TextureView(v),
            });
        }
        for (slot, s) in &samplers {
            entries.push(wgpu::BindGroupEntry {
                binding: wgsl::SAMP_BASE + slot,
                resource: wgpu::BindingResource::Sampler(s),
            });
        }
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout,
            entries: &entries,
        })
}

/// A global compute shader bound by parameter name.
pub struct GlobalCompute {
    pub prog: super::program::ComputeProgram,
    pub params: Vec<Param>,
    pub ubs: Vec<(String, u32)>,
}

impl GlobalCompute {
    pub fn new(gpu: &Gpu, g: &GlobalShaders, cs: &str, link: &wgsl::Link) -> Result<GlobalCompute, String> {
        let c = g.get(cs).ok_or(format!("no global shader {cs}"))?;
        Ok(GlobalCompute {
            prog: super::program::ComputeProgram::new(gpu, cs, &c.dxbc, link)?,
            params: shrec::params(cs, &c.record, 0).unwrap_or_default(),
            ubs: shrec::uniform_buffers(&c.record),
        })
    }

    pub fn bind(&self, gpu: &Gpu, dummies: &Dummies, inp: &Inputs, missing: &mut Vec<String>) -> wgpu::BindGroup {
        stage_group(gpu, dummies, Some(&self.prog.cs), &self.params, &self.ubs, &self.prog.group, inp, missing)
    }

    pub fn dispatch(&self, enc: &mut wgpu::CommandEncoder, group: &wgpu::BindGroup, x: u32, y: u32, z: u32) {
        let mut c = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes: crate::gpu::stamp_compute("compute") });
        c.set_pipeline(&self.prog.pipeline);
        c.set_bind_group(0, group, &[]);
        c.dispatch_workgroups(x, y, z);
    }
}

/// Shared placeholder resources.
pub struct Dummies {
    pub sampler: wgpu::Sampler,
    pub cmp_sampler: wgpu::Sampler,
    views: std::cell::RefCell<HashMap<&'static str, wgpu::TextureView>>,
    zeros: std::cell::RefCell<HashMap<usize, wgpu::Buffer>>,
}

impl Dummies {
    pub fn new(gpu: &Gpu) -> Dummies {
        Dummies {
            sampler: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            cmp_sampler: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            }),
            views: Default::default(),
            zeros: Default::default(),
        }
    }

    pub fn zero_buffer(&self, gpu: &Gpu, size: usize) -> wgpu::Buffer {
        let size = size.max(16);
        self.zeros
            .borrow_mut()
            .entry(size)
            .or_insert_with(|| gpu.uniform("zero", &vec![0u8; size]))
            .clone()
    }

    pub fn view(&self, gpu: &Gpu, ty: &'static str) -> wgpu::TextureView {
        self.views
            .borrow_mut()
            .entry(ty)
            .or_insert_with(|| {
                let (dim, view_dim, layers, format) = match ty {
                    "texture_3d<f32>" => (
                        wgpu::TextureDimension::D3,
                        wgpu::TextureViewDimension::D3,
                        1,
                        wgpu::TextureFormat::Rgba8Unorm,
                    ),
                    "texture_cube<f32>" | "texture_depth_cube" => (
                        wgpu::TextureDimension::D2,
                        wgpu::TextureViewDimension::Cube,
                        6,
                        if ty.contains("depth") {
                            wgpu::TextureFormat::Depth32Float
                        } else {
                            wgpu::TextureFormat::Rgba8Unorm
                        },
                    ),
                    "texture_2d_array<f32>" => (
                        wgpu::TextureDimension::D2,
                        wgpu::TextureViewDimension::D2Array,
                        1,
                        wgpu::TextureFormat::Rgba8Unorm,
                    ),
                    "texture_depth_2d" => (
                        wgpu::TextureDimension::D2,
                        wgpu::TextureViewDimension::D2,
                        1,
                        wgpu::TextureFormat::Depth32Float,
                    ),
                    "texture_2d<u32>" => (
                        wgpu::TextureDimension::D2,
                        wgpu::TextureViewDimension::D2,
                        1,
                        wgpu::TextureFormat::Rgba8Uint,
                    ),
                    _ => (
                        wgpu::TextureDimension::D2,
                        wgpu::TextureViewDimension::D2,
                        1,
                        wgpu::TextureFormat::Rgba8Unorm,
                    ),
                };
                let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("dummy"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: layers,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: dim,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                t.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(view_dim),
                    ..Default::default()
                })
            })
            .clone()
    }
}

/// UE's screen rectangle: FFilterVertex (float4 position, float2 UV) for the
/// four corners, drawn as a strip; FDrawRectangleParameters maps it.
pub fn rect_buffer(gpu: &Gpu) -> wgpu::Buffer {
    let v: [f32; 24] = [
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0,
        1.0, 1.0, 0.0, 1.0, 1.0, 1.0,
    ];
    gpu.buffer("rect", bytemuck::cast_slice(&v), wgpu::BufferUsages::VERTEX)
}

pub fn rect_layout() -> Vec<wgpu::VertexBufferLayout<'static>> {
    const A: &[wgpu::VertexAttribute] = &[
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: 0,
            shader_location: 0,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 16,
            shader_location: 1,
        },
    ];
    vec![wgpu::VertexBufferLayout {
        array_stride: 24,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: A,
    }]
}

/// FDrawRectangleParameters for drawing (x, y, w, h) of the target from
/// (u, v, uw, vh) of a texture (all in pixels).
pub fn draw_rect_params(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    u: f32,
    v: f32,
    uw: f32,
    vh: f32,
    target: (f32, f32),
    texture: (f32, f32),
) -> Vec<u8> {
    let d: [f32; 12] = [
        w,
        h,
        x,
        y,
        uw,
        vh,
        u,
        v,
        1.0 / target.0,
        1.0 / target.1,
        1.0 / texture.0,
        1.0 / texture.1,
    ];
    bytemuck::cast_slice(&d).to_vec()
}

pub type Shared = Rc<GlobalProgram>;
