//! The scene on the GPU: the shadow pass and the screen pass as the scene
//! files describe them, then the menu.
use std::collections::HashMap;

use glam::{Mat4, Quat, Vec3};
use wgpu::util::DeviceExt;

use crate::Error;
use crate::data::Files;
use crate::dds;
use crate::geom::{Mesh, Vertex};
use crate::gpu::Gpu;
use crate::model::{Cull, Model, Shape};
use crate::show::{Cast, Fit, Frame, Show, Style};
use crate::tga;

/// Matches `Globals` in `shaders/ogre.wgsl`.
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct Globals {
    light_dir: [f32; 4],
    eye: [f32; 4],
}

/// Matches `Draw` in `shaders/ogre.wgsl`.
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct DrawUniforms {
    model_view_proj: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
    shadow: [[f32; 4]; 4],
    light_mvp: [[f32; 4]; 4],
    diffuse: [f32; 4],
    specular: [f32; 4],
    ambient: [f32; 4],
    shadow_ambient: [f32; 2],
    bump_scale: [f32; 2],
    displace: f32,
    flags: u32,
    _pad: [f32; 2],
}

#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct UiVertex {
    at: [f32; 2],
    uv: [f32; 2],
    color: [f32; 3],
}

const SLOT: u64 = 512;
const SHADOW_SIZE: u32 = 1024;
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Both cameras file a field of view of 0.7 radians and an aspect ratio of
/// 1 without `useScreenAspectRatio`, so the program never widens them to
/// the window (`FUN_00412bb8`): the picture is stretched to it [V]. The
/// port keeps that as `Fit::Stretch` and by default fits the view instead.
const FIELD_OF_VIEW: f32 = 0.7;
const ASPECT: f32 = 1.0;

/// The viewer's projection and the part of the window it is drawn to.
fn fitted(fit: Fit, (w, h): (u32, u32)) -> (Mat4, [f32; 4]) {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let whole = [0.0, 0.0, w, h];
    match fit {
        Fit::Stretch => (perspective(FIELD_OF_VIEW, ASPECT, NEAR, FAR), whole),
        Fit::Fill => {
            let aspect = w / h;
            // Wider than square: the program's height, more beside it.
            // Taller: its width, more above and below.
            let fov = if aspect >= 1.0 {
                FIELD_OF_VIEW
            } else {
                2.0 * ((FIELD_OF_VIEW * 0.5).tan() / aspect).atan()
            };
            (perspective(fov, aspect, NEAR, FAR), whole)
        }
        Fit::Box => {
            let side = w.min(h);
            (
                perspective(FIELD_OF_VIEW, ASPECT, NEAR, FAR),
                [
                    ((w - side) * 0.5).floor(),
                    ((h - side) * 0.5).floor(),
                    side,
                    side,
                ],
            )
        }
    }
}
/// camera1: far 2000; its near plane follows the scene (`dynamicNear`),
/// taken as 1 here [I]. shadowCamera: 10 to 1000.
const NEAR: f32 = 1.0;
const FAR: f32 = 2000.0;
const SHADOW_NEAR: f32 = 10.0;
const SHADOW_FAR: f32 = 1000.0;
/// `dp_shadow_bias`: glPolygonOffset(4, 512).
const SHADOW_BIAS: wgpu::DepthBiasState = wgpu::DepthBiasState {
    constant: 512,
    slope_scale: 4.0,
    clamp: 0.0,
};
/// The screen pass clears to grey (`screen_pass.clearColor`).
const CLEAR: wgpu::Color = wgpu::Color {
    r: 0.5,
    g: 0.5,
    b: 0.5,
    a: 1.0,
};

/// OpenGL clip depth (-w..w) to wgpu's (0..w).
const GL_DEPTH: Mat4 = Mat4::from_cols_array(&[
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.5, 1.0,
]);

/// `FUN_00485398`: gluPerspective, the field of view vertical.
fn perspective(fov: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fov * 0.5).tan();
    let k = 1.0 / (near - far);
    Mat4::from_cols_array(&[
        f / aspect,
        0.0,
        0.0,
        0.0,
        0.0,
        f,
        0.0,
        0.0,
        0.0,
        0.0,
        (far + near) * k,
        -1.0,
        0.0,
        0.0,
        2.0 * far * near * k,
        0.0,
    ])
}

/// `FUN_00451ec8`: clip space to window space, x, y and z halved and
/// moved by a half.
fn window() -> Mat4 {
    Mat4::from_translation(Vec3::splat(0.5)) * Mat4::from_scale(Vec3::splat(0.5))
}

/// `FUN_00484e88`: the world as a camera sees it.
fn view((q, at): (Quat, Vec3)) -> Mat4 {
    Mat4::from_quat(q.conjugate()) * Mat4::from_translation(-at)
}

fn mat(m: Mat4) -> [[f32; 4]; 4] {
    m.to_cols_array_2d()
}

struct GpuMesh {
    mesh: Mesh,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
    lines: wgpu::Buffer,
    line_count: u32,
    vertex_count: u32,
}

struct Draw {
    shape: usize,
    mesh: usize,
    /// Shaded, wireframe, points.
    pipelines: [wgpu::RenderPipeline; 3],
    group: wgpu::BindGroup,
    slot: u32,
}

pub struct Scene {
    model: Model,
    meshes: Vec<GpuMesh>,
    mesh_of: HashMap<String, usize>,
    /// The screen pass's order.
    draws: Vec<Draw>,
    casters: Vec<usize>,
    shadow_pipelines: HashMap<Cull, wgpu::RenderPipeline>,
    globals: wgpu::Buffer,
    global_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    draw_group: wgpu::BindGroup,
    shadow_view: wgpu::TextureView,
    depth: Option<(u32, u32, wgpu::TextureView)>,
    /// The menu quads, reused each frame: wgpu does not free a dropped buffer on the
    /// web, and one made per frame filled a phone's memory.
    ui_buffer: Option<wgpu::Buffer>,
    ui_pipeline: wgpu::RenderPipeline,
    ui_groups: HashMap<String, wgpu::BindGroup>,
    fill_pipeline: wgpu::RenderPipeline,
    /// The animation state last uploaded.
    shown: Option<(f64, bool)>,
}

fn texture_view(
    gpu: &Gpu,
    files: &Files,
    file: &str,
    mips: bool,
) -> Result<wgpu::TextureView, Error> {
    let data = files.get(file)?;
    let texture = if file.to_ascii_lowercase().ends_with(".dds") {
        let mut image = dds::Image::read(data)?;
        if !mips {
            image.levels.truncate(1);
        }
        gpu.upload(&[image])?
    } else {
        let (w, h, pixels) = tga::read(data)?;
        gpu.upload_rgba((w as u32, h as u32), &[pixels], mips)
    };
    Ok(texture.create_view(&Default::default()))
}

/// `FUN_0051a780`'s wrap modes.
fn address(wrap: u32) -> wgpu::AddressMode {
    match wrap {
        1 => wgpu::AddressMode::Repeat,
        3 => wgpu::AddressMode::MirrorRepeat,
        _ => wgpu::AddressMode::ClampToEdge,
    }
}

fn layout_entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty,
        count: None,
    }
}

fn float_texture() -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    }
}

impl Scene {
    pub fn new(gpu: &Gpu, files: &Files, format: wgpu::TextureFormat) -> Result<Self, Error> {
        let model = Model::new(files)?;
        let device = &gpu.device;
        // Pictures and their samplers, by texture name.
        let mut views: HashMap<String, wgpu::TextureView> = HashMap::new();
        let mut samplers: HashMap<(u32, u32, bool), wgpu::Sampler> = HashMap::new();
        let mut picture = |name: &str| -> Result<(wgpu::TextureView, wgpu::Sampler), Error> {
            let t = model
                .textures
                .get(name)
                .ok_or_else(|| format!("no texture {name}"))?;
            if !views.contains_key(name) {
                views.insert(name.to_owned(), texture_view(gpu, files, &t.file, t.mips)?);
            }
            let sampler = samplers
                .entry((t.wrap[0], t.wrap[1], t.mips))
                .or_insert_with(|| {
                    device.create_sampler(&wgpu::SamplerDescriptor {
                        address_mode_u: address(t.wrap[0]),
                        address_mode_v: address(t.wrap[1]),
                        mag_filter: wgpu::FilterMode::Linear,
                        min_filter: wgpu::FilterMode::Linear,
                        mipmap_filter: if t.mips {
                            wgpu::MipmapFilterMode::Linear
                        } else {
                            wgpu::MipmapFilterMode::Nearest
                        },
                        ..Default::default()
                    })
                })
                .clone();
            Ok((views[name].clone(), sampler))
        };

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ogre"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/ogre.wgsl").into()),
        });
        let uniform = |dynamic| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        };
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let global_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                layout_entry(0, uniform(false)),
                layout_entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                layout_entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                ),
            ],
        });
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[layout_entry(0, uniform(true))],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                layout_entry(0, float_texture()),
                layout_entry(1, float_texture()),
                layout_entry(2, float_texture()),
                layout_entry(3, filtering),
                layout_entry(4, filtering),
                layout_entry(5, filtering),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[
                Some(&global_layout),
                Some(&draw_layout),
                Some(&material_layout),
            ],
            ..Default::default()
        });
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[None, Some(&draw_layout)],
            ..Default::default()
        });

        let shadow = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depthtarget_shadowPass"),
            size: wgpu::Extent3d {
                width: SHADOW_SIZE,
                height: SHADOW_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_view = shadow.create_view(&Default::default());
        // Linear filtering: NVIDIA's hardware blends four depth tests.
        let compare = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let global_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &global_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&compare),
                },
            ],
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("draws"),
            size: SLOT * model.shapes.len().max(1) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let draw_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &draw_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &uniforms,
                    offset: 0,
                    size: wgpu::BufferSize::new(size_of::<DrawUniforms>() as u64),
                }),
            }],
        });

        // Meshes.
        let (mut meshes, mut mesh_of) = (Vec::new(), HashMap::new());
        let mut names: Vec<&String> = model.geometries.keys().collect();
        names.sort();
        for name in names {
            let g = &model.geometries[name];
            let mesh = Mesh::new(g);
            let verts = mesh.vertices(g.rest());
            let lines = mesh.lines();
            let buffer = |data: &[u8], usage| {
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(name),
                    contents: data,
                    usage,
                })
            };
            let vertex_usage = wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST;
            mesh_of.insert(name.clone(), meshes.len());
            meshes.push(GpuMesh {
                vertices: buffer(bytemuck::cast_slice(&verts), vertex_usage),
                indices: buffer(
                    bytemuck::cast_slice(&mesh.indices),
                    wgpu::BufferUsages::INDEX,
                ),
                count: mesh.indices.len() as u32,
                lines: buffer(bytemuck::cast_slice(&lines), wgpu::BufferUsages::INDEX),
                line_count: lines.len() as u32,
                vertex_count: verts.len() as u32,
                mesh,
            });
        }

        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 3 => Float32x2, 4 => Float32
        ];
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        })];
        let primitive = |cull: Cull, topology| {
            let (cull_mode, ccw) = match cull {
                Cull::None => (None, true),
                Cull::Back { ccw_front } => (Some(wgpu::Face::Back), ccw_front),
                Cull::Front { ccw_front } => (Some(wgpu::Face::Front), ccw_front),
            };
            wgpu::PrimitiveState {
                topology,
                cull_mode,
                front_face: if ccw {
                    wgpu::FrontFace::Ccw
                } else {
                    wgpu::FrontFace::Cw
                },
                ..Default::default()
            }
        };
        let mut pipelines: HashMap<(String, String, Cull, bool, u8), wgpu::RenderPipeline> =
            HashMap::new();
        let mut pipeline = |s: &Shape, topology: wgpu::PrimitiveTopology, style: u8| {
            let key = (s.vertex.clone(), s.fragment.clone(), s.cull, s.blend, style);
            pipelines
                .entry(key)
                .or_insert_with(|| {
                    let blend = s.blend.then_some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            dst_factor: wgpu::BlendFactor::SrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            dst_factor: wgpu::BlendFactor::SrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                    });
                    let targets = [Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::COLOR,
                    })];
                    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some(&s.name),
                        layout: Some(&layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some(&s.vertex),
                            compilation_options: Default::default(),
                            buffers: &buffers,
                        },
                        fragment: Some(wgpu::FragmentState {
                            module: &shader,
                            entry_point: Some(&s.fragment),
                            compilation_options: Default::default(),
                            targets: &targets,
                        }),
                        primitive: primitive(s.cull, topology),
                        depth_stencil: Some(wgpu::DepthStencilState {
                            format: DEPTH,
                            depth_write_enabled: Some(true),
                            depth_compare: Some(wgpu::CompareFunction::LessEqual),
                            stencil: Default::default(),
                            bias: Default::default(),
                        }),
                        multisample: Default::default(),
                        multiview_mask: None,
                        cache: None,
                    })
                })
                .clone()
        };

        // Draws: sort type 2 first, then 1 (the ground, blended over the
        // backdrop) [I]; file order within each.
        let mut order: Vec<usize> = (0..model.shapes.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(model.shapes[i].sort));
        let mut draws = Vec::new();
        for (slot, &si) in order.iter().enumerate() {
            let s = &model.shapes[si];
            let mesh = *mesh_of
                .get(&s.geometry)
                .ok_or_else(|| format!("{}: no geometry {}", s.name, s.geometry))?;
            // The colour map, the bump map and the phong table, whichever
            // the program reads.
            let name = |param: &str| s.textures.get(param).cloned();
            let color = name("diffTex")
                .or_else(|| name("colorTexture"))
                .or_else(|| name("texture"))
                .ok_or_else(|| format!("{}: no colour map", s.name))?;
            let bump = name("bumpTex").unwrap_or_else(|| color.clone());
            let phong = name("phongTex").unwrap_or_else(|| color.clone());
            let (cv, cs) = picture(&color)?;
            let (bv, bs) = picture(&bump)?;
            let (pv, ps) = picture(&phong)?;
            let view = wgpu::BindingResource::TextureView;
            let sampler = wgpu::BindingResource::Sampler;
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(&s.name),
                layout: &material_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: view(&cv),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: view(&bv),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: view(&pv),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: sampler(&cs),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: sampler(&bs),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: sampler(&ps),
                    },
                ],
            });
            draws.push(Draw {
                shape: si,
                mesh,
                pipelines: [
                    pipeline(s, wgpu::PrimitiveTopology::TriangleList, 0),
                    pipeline(s, wgpu::PrimitiveTopology::LineList, 1),
                    pipeline(s, wgpu::PrimitiveTopology::PointList, 2),
                ],
                group,
                slot: slot as u32,
            });
        }
        let casters = draws
            .iter()
            .enumerate()
            .filter(|(_, d)| model.casters.contains(&model.shapes[d.shape].name))
            .map(|(i, _)| i)
            .collect();

        // The shadow pass: `transform_v`, no colour, `dp_shadow_bias`, each
        // shape's own culling.
        let mut shadow_pipelines = HashMap::new();
        for d in &draws {
            let cull = model.shapes[d.shape].cull;
            shadow_pipelines.entry(cull).or_insert_with(|| {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("shadowPass"),
                    layout: Some(&shadow_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("transform_v"),
                        compilation_options: Default::default(),
                        buffers: &buffers,
                    },
                    fragment: None,
                    primitive: primitive(cull, wgpu::PrimitiveTopology::TriangleList),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: SHADOW_FORMAT,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Less),
                        stencil: Default::default(),
                        bias: SHADOW_BIAS,
                    }),
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                })
            });
        }

        // The menu.
        let ui_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/ui.wgsl").into()),
        });
        let ui_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[layout_entry(0, float_texture()), layout_entry(1, filtering)],
        });
        let ui_attributes =
            wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x3];
        let ui_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("menu"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&ui_layout)],
                    ..Default::default()
                }),
            ),
            vertex: wgpu::VertexState {
                module: &ui_shader,
                entry_point: Some("ui_v"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<UiVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &ui_attributes,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &ui_shader,
                entry_point: Some("ui_f"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let fill_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fill"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor::default()),
            ),
            vertex: wgpu::VertexState {
                module: &ui_shader,
                entry_point: Some("fill_v"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &ui_shader,
                entry_point: Some("fill_f"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let mut ui_groups = HashMap::new();
        let menu = &model.menu;
        for name in menu.textures() {
            if ui_groups.contains_key(&name) || !model.textures.contains_key(&name) {
                continue;
            }
            let (v, s) = picture(&name)?;
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(&name),
                layout: &ui_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&v),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&s),
                    },
                ],
            });
            ui_groups.insert(name, group);
        }

        Ok(Self {
            model,
            meshes,
            mesh_of,
            draws,
            casters,
            shadow_pipelines,
            globals,
            global_group,
            uniforms,
            draw_group,
            shadow_view,
            depth: None,
            ui_buffer: None,
            ui_pipeline,
            ui_groups,
            fill_pipeline,
            shown: None,
        })
    }

    pub fn show(&self) -> Show {
        Show::new(self.model.length, self.model.menu.clone())
    }

    fn shown(shape: &str, cast: &Cast) -> bool {
        match shape {
            "creep_A_shape" => cast.creep_a,
            "creepB_shape" => cast.creep_b,
            "creep_Bx_shape" => cast.creep_bx,
            "creepC_shape" => cast.creep_c,
            "creepCx_shape" => cast.creep_cx,
            "string_shape" => cast.string,
            _ => true,
        }
    }

    /// Moves everything to the frame's moment and fills the uniforms.
    fn update(&mut self, gpu: &Gpu, frame: &Frame, proj: Mat4) {
        let sample = self.model.sample(frame.local, frame.again);
        if self.shown != Some((frame.local, frame.again)) {
            self.shown = Some((frame.local, frame.again));
            for (name, f) in &sample.frames {
                let m = &self.meshes[self.mesh_of[name]];
                gpu.queue
                    .write_buffer(&m.vertices, 0, bytemuck::cast_slice(&m.mesh.vertices(f)));
            }
        }
        let light_proj = perspective(FIELD_OF_VIEW, ASPECT, SHADOW_NEAR, SHADOW_FAR);
        let view_proj = proj * view(frame.eye);
        let light_view_proj = light_proj * view(frame.light);
        // FUN_00408aac: the key light points along the shadow camera's +z.
        let light = frame.light.0 * Vec3::Z;
        gpu.queue.write_buffer(
            &self.globals,
            0,
            bytemuck::bytes_of(&Globals {
                light_dir: light.extend(1.0).to_array(),
                eye: frame.eye.1.extend(1.0).to_array(),
            }),
        );
        for d in &self.draws {
            let s = &self.model.shapes[d.shape];
            // Matrices by `TransformParam`: 9 is viewProj · model, 10
            // window · the shadow camera's viewProj · model, 7 the model
            // alone. The body's 1, 6 and 42 hand eye-space vertices to the
            // same programs; the port keeps its vertices in object space,
            // where they come to the same [V].
            let of = |param: &str| {
                let p = s.matrices.get(param);
                let t = p.map_or(s.transform.as_str(), |p| match p.property {
                    1 | 6 | 42 => s.transform.as_str(),
                    _ => p.transform.as_str(),
                });
                self.model.matrix(&sample, t)
            };
            let model = of("model");
            let shadow_param = if s.matrices.contains_key("shadowMatrix") {
                "shadowMatrix"
            } else {
                "modelViewProjWin_shadowPass"
            };
            let get = |name: &str, default: [f32; 4]| {
                if let Some(&p) = s.lights.get(name) {
                    // LightParam property 0: the light's diffuse colour.
                    if p == 0 {
                        return self.model.light_diffuse;
                    }
                }
                s.constants.get(name).copied().unwrap_or(default)
            };
            let boss = s.name == "boss_shape";
            let bump = if boss {
                frame.bump
            } else {
                let b = get("bumpScale", [1.0; 4]);
                [b[0], b[1]]
            };
            let specular = if boss {
                [frame.specular, frame.specular, frame.specular, 1.0]
            } else {
                get("specularColor", [0.5, 0.5, 0.5, 1.0])
            };
            let shadow_ambient = get("shadowAmbient", [0.0; 4]);
            let u = DrawUniforms {
                model_view_proj: mat(GL_DEPTH * view_proj * of("modelViewProj")),
                model: mat(model),
                shadow: mat(window() * light_view_proj * of(shadow_param)),
                light_mvp: mat(GL_DEPTH * light_view_proj * of("modelViewProj")),
                diffuse: get("diffuseColor", [1.0; 4]),
                specular,
                ambient: get(
                    "ambientColor",
                    [0.099_609_375, 0.099_609_375, 0.099_609_375, 1.0],
                ),
                shadow_ambient: [shadow_ambient[0], shadow_ambient[1]],
                bump_scale: bump,
                displace: get("displace", [0.0; 4])[0],
                flags: s.alpha_kill as u32,
                _pad: [0.0; 2],
            };
            gpu.queue.write_buffer(
                &self.uniforms,
                u64::from(d.slot) * SLOT,
                bytemuck::bytes_of(&u),
            );
        }
    }

    pub fn draw(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        frame: &Frame,
        target: &wgpu::TextureView,
        size: (u32, u32),
    ) {
        let (proj, viewport) = fitted(frame.fit, size);
        self.update(gpu, frame, proj);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadowPass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            for &i in &self.casters {
                let d = &self.draws[i];
                let s = &self.model.shapes[d.shape];
                if !Self::shown(&s.name, &frame.cast) {
                    continue;
                }
                let m = &self.meshes[d.mesh];
                pass.set_pipeline(&self.shadow_pipelines[&s.cull]);
                pass.set_bind_group(1, &self.draw_group, &[d.slot * SLOT as u32]);
                pass.set_vertex_buffer(0, m.vertices.slice(..));
                pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..m.count, 0, 0..1);
            }
        }
        if self.depth.as_ref().is_none_or(|(w, h, _)| (*w, *h) != size) {
            let depth = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("depth"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            self.depth = Some((size.0, size.1, depth.create_view(&Default::default())));
        }
        let depth = &self.depth.as_ref().expect("depth").2;
        let quads = self.ui_vertices(frame);
        let vertices: Vec<_> = quads.iter().flat_map(|q| q.1).collect();
        let bytes: &[u8] = bytemuck::cast_slice(&vertices);
        if self.ui_buffer.as_ref().is_none_or(|b| b.size() < bytes.len() as u64) {
            if let Some(old) = self.ui_buffer.take() {
                old.destroy();
            }
            self.ui_buffer = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("menu"),
                size: (bytes.len() as u64).next_power_of_two().max(1024),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let ui_buffer = self.ui_buffer.clone().expect("menu buffer");
        gpu.queue.write_buffer(&ui_buffer, 0, bytes);
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("screen_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(if frame.fit == Fit::Box {
                        wgpu::Color::BLACK
                    } else {
                        CLEAR
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let style = match frame.style {
            Style::Shaded => 0,
            Style::Wireframe => 1,
            Style::Points => 2,
        };
        let [x, y, w, h] = viewport;
        pass.set_viewport(x, y, w, h, 0.0, 1.0);
        if frame.fit == Fit::Box {
            pass.set_pipeline(&self.fill_pipeline);
            pass.draw(0..3, 0..1);
        }
        pass.set_bind_group(0, &self.global_group, &[]);
        for d in &self.draws {
            let s = &self.model.shapes[d.shape];
            if !Self::shown(&s.name, &frame.cast) {
                continue;
            }
            let m = &self.meshes[d.mesh];
            pass.set_pipeline(&d.pipelines[style]);
            pass.set_bind_group(1, &self.draw_group, &[d.slot * SLOT as u32]);
            pass.set_bind_group(2, &d.group, &[]);
            pass.set_vertex_buffer(0, m.vertices.slice(..));
            match style {
                0 => {
                    pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..m.count, 0, 0..1);
                }
                1 => {
                    pass.set_index_buffer(m.lines.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..m.line_count, 0, 0..1);
                }
                _ => pass.draw(0..m.vertex_count, 0..1),
            }
        }
        // The menu keeps the whole window.
        let (sw, sh) = (size.0.max(1) as f32, size.1.max(1) as f32);
        pass.set_viewport(0.0, 0.0, sw, sh, 0.0, 1.0);
        pass.set_pipeline(&self.ui_pipeline);
        pass.set_vertex_buffer(0, ui_buffer.slice(..));
        for (i, (texture, _)) in quads.iter().enumerate() {
            if let Some(group) = self.ui_groups.get(texture) {
                pass.set_bind_group(0, group, &[]);
                let first = i as u32 * 6;
                pass.draw(first..first + 6, 0..1);
            }
        }
    }

    fn ui_vertices(&self, frame: &Frame) -> Vec<(String, [UiVertex; 6])> {
        frame
            .menu
            .quads()
            .into_iter()
            .map(|q| {
                let v = |x: f32, y: f32, u: f32, w: f32| UiVertex {
                    at: [x, y],
                    uv: [u, w],
                    color: q.tint,
                };
                let (a, b) = (q.low, q.high);
                (
                    q.texture,
                    [
                        v(a.x, a.y, 0.0, 0.0),
                        v(b.x, a.y, 1.0, 0.0),
                        v(b.x, b.y, 1.0, 1.0),
                        v(a.x, a.y, 0.0, 0.0),
                        v(b.x, b.y, 1.0, 1.0),
                        v(a.x, b.y, 0.0, 1.0),
                    ],
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// x and y scales of a projection.
    fn scales(fit: Fit, size: (u32, u32)) -> (f32, f32, [f32; 4]) {
        let (p, v) = fitted(fit, size);
        (p.x_axis.x, p.y_axis.y, v)
    }

    #[test]
    fn fits() {
        let f = 1.0 / (FIELD_OF_VIEW * 0.5).tan();
        // The original: square view, stretched over the whole window.
        let (x, y, v) = scales(Fit::Stretch, (1024, 768));
        assert_eq!((x, y, v), (f, f, [0.0, 0.0, 1024.0, 768.0]));
        // Wide: the program's height kept, the width follows the window.
        let (x, y, _) = scales(Fit::Fill, (1280, 720));
        assert!((y - f).abs() < 1e-6 && (x - f * 720.0 / 1280.0).abs() < 1e-6);
        // Tall: the program's width kept.
        let (x, y, _) = scales(Fit::Fill, (480, 800));
        assert!((x - f).abs() < 1e-5 && (y - f * 480.0 / 800.0).abs() < 1e-5);
        // Boxed: a centred square.
        let (_, _, v) = scales(Fit::Box, (1280, 720));
        assert_eq!(v, [280.0, 0.0, 720.0, 720.0]);
        assert_eq!(Fit::Fill.next().next().next(), Fit::Fill);
    }
}
