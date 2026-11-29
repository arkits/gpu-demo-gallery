//! The deferred renderer, rebuilt pass by pass after UE 4.2's
//! FDeferredShadingSceneRenderer as compiled into lunar.exe, running the
//! cooked material and global shaders.

pub mod frame;
pub mod global;
pub mod lighting;
pub mod post;
pub mod program;
pub mod shadows;
pub mod ublayout;
pub mod view;

use std::collections::HashMap;
use std::rc::Rc;

use glam::{Mat4, Vec3};

use crate::gpu::{self, Gpu};
use crate::material::{Instance, Materials, Times};
use crate::scene::World;
use crate::shader::wgsl;
use crate::ue::{self, Assets, mesh::StaticMesh};
use program::{PipeKey, Program, States};

pub const SCENE_COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub const GBUFFER_A: wgpu::TextureFormat = wgpu::TextureFormat::Rgb10a2Unorm;
pub const GBUFFER_8: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// GBufferC (base colour) is created with TexCreate_SRGB (0x10810a0).
pub const GBUFFER_C: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32FloatStencil8;

pub struct GpuMesh {
    pub mesh: StaticMesh,
    pub positions: wgpu::Buffer,
    pub vertices: wgpu::Buffer,
    pub colors: Option<wgpu::Buffer>,
    pub indices: wgpu::Buffer,
    pub index_format: wgpu::IndexFormat,
}

pub struct Draw {
    pub mesh: Rc<GpuMesh>,
    pub section: usize,
    pub material: usize,
    pub local_to_world: Mat4,
    pub primitive: wgpu::Buffer,
    pub cast_shadow: bool,
    pub component: usize,
}

/// A material instance with its GPU resources.
pub struct GpuMaterial {
    pub instance: Instance,
    pub uniform: wgpu::Buffer,
    /// per uniform 2D texture expression: (view, sampler)
    pub textures2d: Vec<(wgpu::TextureView, wgpu::Sampler)>,
    pub cubes: Vec<(wgpu::TextureView, wgpu::Sampler)>,
}

pub struct Targets {
    pub width: u32,
    pub height: u32,
    pub scene_color: wgpu::Texture,
    pub gbuffer: Vec<wgpu::Texture>,
    pub depth: wgpu::Texture,
}

impl Targets {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Targets {
        let mk = |label: &str, format| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        Targets {
            width,
            height,
            scene_color: mk("SceneColor", SCENE_COLOR),
            gbuffer: vec![
                mk("GBufferA", GBUFFER_A),
                mk("GBufferB", GBUFFER_8),
                mk("GBufferC", GBUFFER_C),
                mk("GBufferD", GBUFFER_8),
                mk("GBufferE", GBUFFER_8),
            ],
            depth: mk("SceneDepthZ", DEPTH),
        }
    }
}

pub struct Renderer {
    pub gpu: Gpu,
    pub materials: Materials,
    pub gpu_materials: Vec<GpuMaterial>,
    material_index: HashMap<String, usize>,
    textures: HashMap<String, Rc<(wgpu::TextureView, wgpu::Sampler)>>,
    meshes: HashMap<String, Rc<GpuMesh>>,
    programs: HashMap<(String, String), Option<Rc<Program>>>,
    pub draws: Vec<Draw>,
    white: wgpu::Buffer,
    pub missing: Vec<String>,
}

impl Renderer {
    pub fn new(gpu: Gpu) -> Renderer {
        let white = gpu.buffer("null color", &[255u8; 16], wgpu::BufferUsages::VERTEX);
        Renderer {
            gpu,
            materials: Materials::new(),
            gpu_materials: Vec::new(),
            material_index: HashMap::new(),
            textures: HashMap::new(),
            meshes: HashMap::new(),
            programs: HashMap::new(),
            draws: Vec::new(),
            white,
            missing: Vec::new(),
        }
    }

    fn texture(&mut self, a: &Assets, path: &str) -> Rc<(wgpu::TextureView, wgpu::Sampler)> {
        if let Some(t) = self.textures.get(path) {
            return t.clone();
        }
        let r = (|| -> ue::Result<_> {
            let (p, i) = a.object(path)?;
            let t = ue::tex::load(&p, i)?;
            let tex = gpu::upload(&self.gpu, &t, 0);
            let view = tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(if t.cube {
                    wgpu::TextureViewDimension::Cube
                } else {
                    wgpu::TextureViewDimension::D2
                }),
                ..Default::default()
            });
            let sampler = self.gpu.device.create_sampler(&gpu::sampler_desc(&t));
            Ok(Rc::new((view, sampler)))
        })();
        let t = r.unwrap_or_else(|e| {
            self.missing.push(format!("texture {path}: {e}"));
            let tex = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("missing"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            Rc::new((
                tex.create_view(&Default::default()),
                self.gpu.device.create_sampler(&Default::default()),
            ))
        });
        self.textures.insert(path.to_string(), t.clone());
        t
    }

    pub fn material(&mut self, a: &Assets, path: &str) -> Option<usize> {
        if let Some(&i) = self.material_index.get(path) {
            return Some(i);
        }
        let inst = match self.materials.instance(a, path) {
            Ok(i) => i,
            Err(e) => {
                self.missing.push(format!("material {path}: {e}"));
                return None;
            }
        };
        let sm = inst.shader_map();
        let tex2d: Vec<String> = sm
            .textures2d
            .iter()
            .map(|e| {
                inst.texture(e)
                    .unwrap_or_else(|| crate::material::DEFAULT_TEXTURE.into())
            })
            .collect();
        let cubes: Vec<String> = sm
            .cubes
            .iter()
            .map(|e| inst.texture(e).unwrap_or_default())
            .collect();
        let textures2d = tex2d
            .iter()
            .map(|p| {
                let t = self.texture(a, p);
                (t.0.clone(), t.1.clone())
            })
            .collect();
        let cubes = cubes
            .iter()
            .map(|p| {
                let t = self.texture(a, p);
                (t.0.clone(), t.1.clone())
            })
            .collect();
        let uniform = self
            .gpu
            .uniform(path, &inst.uniform_data(&Times::default()));
        self.gpu_materials.push(GpuMaterial {
            instance: inst,
            uniform,
            textures2d,
            cubes,
        });
        let i = self.gpu_materials.len() - 1;
        self.material_index.insert(path.to_string(), i);
        Some(i)
    }

    pub fn mesh(&mut self, a: &Assets, path: &str) -> Option<Rc<GpuMesh>> {
        if let Some(m) = self.meshes.get(path) {
            return Some(m.clone());
        }
        let m = match a.object(path).and_then(|(p, i)| ue::mesh::load(&p, i)) {
            Ok(m) => m,
            Err(e) => {
                self.missing.push(format!("mesh {path}: {e}"));
                return None;
            }
        };
        let g = &self.gpu;
        let gm = Rc::new(GpuMesh {
            positions: g.buffer("positions", &m.positions, wgpu::BufferUsages::VERTEX),
            vertices: g.buffer("vertices", &m.vertices, wgpu::BufferUsages::VERTEX),
            colors: m
                .colors
                .as_ref()
                .map(|c| g.buffer("colors", c, wgpu::BufferUsages::VERTEX)),
            indices: g.buffer("indices", &m.indices.data, wgpu::BufferUsages::INDEX),
            index_format: if m.indices.wide {
                wgpu::IndexFormat::Uint32
            } else {
                wgpu::IndexFormat::Uint16
            },
            mesh: m,
        });
        self.meshes.insert(path.to_string(), gm.clone());
        Some(gm)
    }

    /// Program for a material shader pair (vertex factory, VS type, PS type).
    pub fn material_program(
        &mut self,
        mat: usize,
        vf: &str,
        vs: &str,
        ps: Option<&str>,
    ) -> Option<Rc<Program>> {
        let base = self.gpu_materials[mat]
            .instance
            .shader_map()
            .friendly
            .clone();
        let key = (
            format!("{base}|{}", self.gpu_materials[mat].instance.path),
            format!("{vf}|{vs}|{}", ps.unwrap_or("")),
        );
        if let Some(p) = self.programs.get(&key) {
            return p.clone();
        }
        let sm = self.gpu_materials[mat].instance.shader_map();
        let v = sm.find(Some(vf), vs);
        let p = ps.map(|ps| sm.find(Some(vf), ps));
        let prog = match (v, p) {
            (Some(v), Some(Some(p))) => {
                Program::new(&self.gpu, &format!("{base}.{vs}"), &v.dxbc, Some(&p.dxbc))
            }
            (Some(v), None) => Program::new(&self.gpu, &format!("{base}.{vs}"), &v.dxbc, None),
            _ => Err(format!("{base}: no {vs}/{ps:?} for {vf}")),
        };
        let prog = match prog {
            Ok(p) => Some(Rc::new(p)),
            Err(e) => {
                self.missing.push(e);
                None
            }
        };
        self.programs.insert(key, prog.clone());
        prog
    }

    /// Creates draws for every visible static mesh component.
    pub fn build_scene(&mut self, a: &Assets, world: &World) {
        let none = |_: usize, _: &str| None;
        for (ci, o) in world.objects.iter().enumerate() {
            if o.class != "StaticMeshComponent" {
                continue;
            }
            if o.bool("bVisible") == Some(false) || o.bool("bHiddenInGame") == Some(true) {
                continue;
            }
            if let Some(owner) = o.owner {
                if world.objects[owner].bool("bHidden") == Some(true) {
                    continue;
                }
            }
            let Some(mesh_path) = o.get("StaticMesh").and_then(|v| world.ref_path(ci, v)) else {
                continue;
            };
            let Some(mesh) = self.mesh(a, &mesh_path) else {
                continue;
            };
            let t = world.component_world(ci, &none);
            let l2w = t.matrix();
            let overrides: Vec<Option<String>> = o
                .get("Materials")
                .and_then(|v| {
                    if let ue::Value::Array(a) = v {
                        Some(a.clone())
                    } else {
                        None
                    }
                })
                .unwrap_or_default()
                .iter()
                .map(|v| world.ref_path(ci, v))
                .collect();
            let mp = a.object(&mesh_path).ok();
            for (si, s) in mesh.mesh.sections.iter().enumerate() {
                let mi = s.material as usize;
                let path = overrides.get(mi).cloned().flatten().or_else(|| {
                    let (p, _) = mp.as_ref()?;
                    let o = *mesh.mesh.materials.get(mi)?;
                    if o == 0 { None } else { Some(p.obj_path(o)) }
                });
                let Some(path) = path else { continue };
                let Some(mat) = self.material(a, &path) else {
                    continue;
                };
                let m = &mesh.mesh;
                let origin = Vec3::from(m.bounds_origin);
                let ext = Vec3::from(m.bounds_extent);
                let wo = l2w.transform_point3(origin);
                let prim = view::primitive_uniforms(
                    &l2w,
                    wo,
                    ext * t.scale,
                    m.bounds_radius * t.scale.max_element(),
                    origin - ext,
                    origin + ext,
                    l2w.w_axis.truncate(),
                );
                let primitive = self.gpu.uniform("primitive", &prim);
                self.draws.push(Draw {
                    mesh: mesh.clone(),
                    section: si,
                    material: mat,
                    local_to_world: l2w,
                    primitive,
                    cast_shadow: o.bool("CastShadow").unwrap_or(true) && s.cast_shadow,
                    component: ci,
                });
            }
        }
    }

    pub fn white_buffer(&self) -> wgpu::Buffer {
        self.white.clone()
    }

    pub fn vertex_layout_pub(
        m: &StaticMesh,
        has_color: bool,
    ) -> Vec<wgpu::VertexBufferLayout<'static>> {
        Self::vertex_layout(m, has_color)
    }

    /// Vertex buffer layouts for FLocalVertexFactory's inputs (ATTRIBUTE0 position,
    /// 1 tangent X, 2 tangent Z, 3 colour, 4.. texture coordinates).
    fn vertex_layout(m: &StaticMesh, has_color: bool) -> Vec<wgpu::VertexBufferLayout<'static>> {
        let pos: &'static [wgpu::VertexAttribute] = &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }];
        let mut tangent = vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Unorm8x4,
                offset: 0,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Unorm8x4,
                offset: 4,
                shader_location: 2,
            },
        ];
        for k in 0..m.num_texcoords.min(4) {
            tangent.push(if m.full_precision_uvs {
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 8 + 8 * k as u64,
                    shader_location: 4 + k,
                }
            } else {
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float16x2,
                    offset: 8 + 4 * k as u64,
                    shader_location: 4 + k,
                }
            });
        }
        let tangent: &'static [wgpu::VertexAttribute] = Box::leak(tangent.into_boxed_slice());
        let color: &'static [wgpu::VertexAttribute] = &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Unorm8x4,
            offset: 0,
            shader_location: 3,
        }];
        vec![
            wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: pos,
            },
            wgpu::VertexBufferLayout {
                array_stride: m.vertex_stride as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: tangent,
            },
            wgpu::VertexBufferLayout {
                array_stride: if has_color { 4 } else { 0 },
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: color,
            },
        ]
    }

    /// Bind groups for a material program: View, Primitive and Material
    /// uniform buffers at the slots the shader records name, material
    /// textures and samplers at theirs; anything else gets a zero buffer or
    /// a dummy texture (and is reported).
    pub fn bind_groups(
        &self,
        prog: &Program,
        mat: usize,
        view: &wgpu::Buffer,
        prim: &wgpu::Buffer,
    ) -> Vec<wgpu::BindGroup> {
        self.bind_groups_with(prog, mat, view, prim, &[])
    }

    /// As `bind_groups`, filling the shader's loose constants ($Globals) from
    /// `consts` by parameter name (decoded from the shader record).
    pub fn bind_groups_with(
        &self,
        prog: &Program,
        mat: usize,
        view: &wgpu::Buffer,
        prim: &wgpu::Buffer,
        consts: &[(&str, Vec<f32>)],
    ) -> Vec<wgpu::BindGroup> {
        let gm = &self.gpu_materials[mat];
        let sm = gm.instance.shader_map();
        let mut out = Vec::new();
        for (gi, st) in [Some(&prog.vs), prog.ps.as_ref()].into_iter().enumerate() {
            let mut bufs: Vec<(u32, wgpu::Buffer)> = Vec::new();
            let mut views: Vec<(u32, wgpu::TextureView)> = Vec::new();
            let mut samplers: Vec<(u32, wgpu::Sampler)> = Vec::new();
            if let Some(st) = st {
                let b = sm
                    .shaders
                    .iter()
                    .find(|s| s.dxbc == st.dxbc)
                    .and_then(|s| ue::shrec::material(&s.record))
                    .unwrap_or_default();
                for &(slot, size) in &st.reflect.cbuffers {
                    let buf = if b.ub("FViewUniformShaderParameters") == Some(slot) {
                        view.clone()
                    } else if b.ub("FPrimitiveUniformShaderParameters") == Some(slot) {
                        prim.clone()
                    } else if b.material == Some(slot) {
                        gm.uniform.clone()
                    } else {
                        // loose constants of this shader type
                        let rec = sm.shaders.iter().find(|s| s.dxbc == st.dxbc);
                        let params = rec
                            .and_then(|r| ue::shrec::params(&r.ty, &r.record, r.params_start?))
                            .unwrap_or_default();
                        let mut data = vec![0u8; (size as usize * 16).max(16)];
                        for p in params
                            .iter()
                            .filter(|p| p.kind == 'P' && p.bound() && p.buffer as u32 == slot)
                        {
                            if let Some((_, v)) = consts.iter().find(|c| c.0 == p.name) {
                                let bytes: &[u8] = bytemuck::cast_slice(v);
                                let n = bytes.len().min(p.size as usize);
                                let o = p.slot as usize;
                                if o + n <= data.len() {
                                    data[o..o + n].copy_from_slice(&bytes[..n]);
                                }
                            }
                        }
                        self.gpu.uniform("globals", &data)
                    };
                    bufs.push((slot, buf));
                }
                for &(slot, _) in &st.reflect.textures {
                    let t = b
                        .textures2d
                        .iter()
                        .find(|t| t.1 == slot)
                        .and_then(|t| gm.textures2d.get(t.0 as usize))
                        .or_else(|| {
                            b.cubes
                                .iter()
                                .find(|t| t.1 == slot)
                                .and_then(|t| gm.cubes.get(t.0 as usize))
                        });
                    views.push((
                        slot,
                        t.map(|t| t.0.clone()).unwrap_or_else(|| self.dummy_view()),
                    ));
                }
                for &(slot, _) in &st.reflect.samplers {
                    let s = b
                        .samplers2d
                        .iter()
                        .find(|t| t.1 == slot)
                        .and_then(|t| gm.textures2d.get(t.0 as usize))
                        .or_else(|| {
                            b.cube_samplers
                                .iter()
                                .find(|t| t.1 == slot)
                                .and_then(|t| gm.cubes.get(t.0 as usize))
                        });
                    samplers.push((
                        slot,
                        s.map(|t| t.1.clone())
                            .unwrap_or_else(|| self.gpu.device.create_sampler(&Default::default())),
                    ));
                }
            }
            let mut entries: Vec<wgpu::BindGroupEntry> = Vec::new();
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
            out.push(
                self.gpu
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: None,
                        layout: &prog.groups[gi],
                        entries: &entries,
                    }),
            );
        }
        out
    }

    #[allow(dead_code)]
    fn zero_buffer(&self, size: usize) -> wgpu::Buffer {
        self.gpu.uniform("zero", &vec![0u8; size.max(16)])
    }

    fn dummy_view(&self) -> wgpu::TextureView {
        let tex = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dummy"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        tex.create_view(&Default::default())
    }

    /// Base pass into the GBuffer (FBasePassOpaqueDrawingPolicyFactory with
    /// FNoLightMapPolicy: the level has no built lighting).
    pub fn base_pass(&mut self, enc: &mut wgpu::CommandEncoder, t: &Targets, view: &wgpu::Buffer) {
        let mut items = Vec::new();
        for d in 0..self.draws.len() {
            let mat = self.draws[d].material;
            let Some(prog) = self.material_program(
                mat,
                "FLocalVertexFactory",
                "TBasePassVSFNoLightMapPolicy",
                Some("TBasePassPSFNoLightMapPolicy"),
            ) else {
                continue;
            };
            let dr = &self.draws[d];
            let base = &self.gpu_materials[mat].instance.base;
            let key = PipeKey {
                vertex: Self::vertex_layout(&dr.mesh.mesh, dr.mesh.colors.is_some()),
                colors: vec![
                    SCENE_COLOR,
                    GBUFFER_A,
                    GBUFFER_8,
                    GBUFFER_C,
                    GBUFFER_8,
                    GBUFFER_8,
                ],
                depth: Some(DEPTH),
                states: States {
                    cull: if base.two_sided {
                        None
                    } else {
                        Some(wgpu::Face::Back)
                    },
                    front_ccw: dr.local_to_world.determinant() >= 0.0,
                    ..Default::default()
                },
                topology: wgpu::PrimitiveTopology::TriangleList,
            };
            let pipe = prog.pipeline(&self.gpu, &key);
            let groups = self.bind_groups(&prog, mat, view, &dr.primitive);
            items.push((d, pipe, groups));
        }
        let views: Vec<wgpu::TextureView> = std::iter::once(&t.scene_color)
            .chain(t.gbuffer.iter())
            .map(|x| x.create_view(&Default::default()))
            .collect();
        let mut gb_views = views.clone();
        gb_views.push(t.gbuffer[4].create_view(&Default::default()));
        let depth = t.depth.create_view(&Default::default());
        let color_atts: Vec<Option<wgpu::RenderPassColorAttachment>> = gb_views
            .iter()
            .take(6)
            .map(|v| {
                Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("BasePass"),
            color_attachments: &color_atts,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Store,
                }),
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for (d, pipe, groups) in &items {
            let dr = &self.draws[*d];
            let s = &dr.mesh.mesh.sections[dr.section];
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &groups[0], &[]);
            pass.set_bind_group(1, &groups[1], &[]);
            pass.set_vertex_buffer(0, dr.mesh.positions.slice(..));
            pass.set_vertex_buffer(1, dr.mesh.vertices.slice(..));
            pass.set_vertex_buffer(2, dr.mesh.colors.as_ref().unwrap_or(&self.white).slice(..));
            pass.set_index_buffer(dr.mesh.indices.slice(..), dr.mesh.index_format);
            pass.draw_indexed(s.first_index..s.first_index + s.triangles * 3, 0, 0..1);
        }
    }
}
