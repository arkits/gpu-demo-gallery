//! The dragonflies on the GPU: the flock (FlockUpdatePass, as compute), its
//! read-back for 0x417e30, and drawBugsPass's seventeen shapes of fly.nma.
use bytemuck::{Pod, Zeroable};
use glam::Mat4;

use crate::Error;
use crate::fly::{COUNT, Frame, STRIDE};
use crate::gpu::{Gpu, Samplers};
use crate::nma::{Node, Value};
use crate::render::SAMPLES;
use crate::rock::{COLOR_FORMAT, DEPTH_FORMAT};

/// Room for this many particles per level of detail and per wing table.
const SLOTS: u64 = 64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct FlockCB {
    pub particle_speed_multiplier: f32,
    pub long_term_goal_strength: f32,
    pub flocking_look_ahead_distance: f32,
    pub flocking_awareness: f32,
    pub long_term_goal1: [f32; 4],
    pub long_term_goal2: [f32; 4],
    pub look: [f32; 4],
    pub min_flocking_velocity: f32,
    pub max_flocking_velocity: f32,
    pub emitter_spray_randomness: f32,
    pub random_seed: f32,
    pub time: [f32; 4],
    pub count: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    view_proj: [f32; 16],
    eye: [f32; 4],
    misc: [f32; 4],
}

struct Mesh {
    vb: wgpu::Buffer,
    count: u32,
}

/// One shape of fly_group.
struct Shape {
    lod: usize,
    pipe: usize,
    mesh: usize,
    /// Body (0) or limb (1) textures, or wing k + 2.
    group: usize,
    /// For back-to-front sorting of the wings.
    center: glam::Vec3,
}

pub struct Bugs {
    pub cb: FlockCB,
    flock: wgpu::Buffer,
    readback: wgpu::Buffer,
    flock_cb: wgpu::Buffer,
    emit_pipe: wgpu::ComputePipeline,
    update_pipe: wgpu::ComputePipeline,
    flock_bg: wgpu::BindGroup,
    /// Particles as 0x417e30 last read them.
    pub particles: Vec<f32>,
    /// The read-back copy was made and not yet mapped; mapping; mapped.
    copied: bool,
    pending: bool,
    ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Particles the next update moves; 50 once emitted.
    pub count: u32,
    /// 2: cleared this frame; 1: emit on this update; 0: fly.
    emit: u8,
    globals: wgpu::Buffer,
    model: wgpu::Buffer,
    remap: wgpu::Buffer,
    skin: [wgpu::Buffer; 2],
    wings: wgpu::Buffer,
    pipes: Vec<wgpu::RenderPipeline>,
    plane_pipe: wgpu::RenderPipeline,
    plane_bg: wgpu::BindGroup,
    bg0: wgpu::BindGroup,
    bg1: Vec<wgpu::BindGroup>,
    meshes: Vec<Mesh>,
    shapes: Vec<Shape>,
    lod_counts: [u32; 3],
    eye: glam::Vec3,
    pub drawn: u32,
}

fn mat(m: &Mat4) -> [f32; 16] {
    m.to_cols_array()
}

/// A mesh of geo_fly.nma as a triangle list; strips keep D3D's winding.
fn mesh(gpu: &Gpu, n: &Node, body: bool) -> Result<Mesh, Error> {
    let mut chans: Vec<(&str, &[f64])> = Vec::new();
    for c in n.nodes("data") {
        chans.push((c.text("channelName"), c.nums("value")));
    }
    let ch = |name: &str| -> Result<&[f64], Error> {
        chans
            .iter()
            .find(|c| c.0 == name)
            .map(|c| c.1)
            .ok_or_else(|| format!("{}: no {name}", n.name).into())
    };
    let pos = ch("a2v.objCoord")?;
    let nrm = ch("a2v.objNormal")?;
    let tan = ch("a2v.objTangent")?;
    let tex = ch("a2v.tex")?;
    let verts = pos.len() / 3;
    let mut v: Vec<f32> = Vec::new();
    let (w, b) = if body {
        (ch("a2v.boneWeights0")?, ch("a2v.boneIndices0")?)
    } else {
        (&[][..], &[][..])
    };
    for i in 0..verts {
        if body {
            v.extend(w[i * 4..i * 4 + 4].iter().map(|&x| x as f32));
            v.extend(b[i * 4..i * 4 + 4].iter().map(|&x| x as f32));
        }
        v.extend(pos[i * 3..i * 3 + 3].iter().map(|&x| x as f32));
        v.extend(nrm[i * 3..i * 3 + 3].iter().map(|&x| x as f32));
        v.extend(tan[i * 3..i * 3 + 3].iter().map(|&x| x as f32));
        v.extend(tex[i * 2..i * 2 + 2].iter().map(|&x| x as f32));
    }
    let mut idx: Vec<u32> = Vec::new();
    for list in n.nodes("indices") {
        let ix: Vec<u32> = list.nums("indices").iter().map(|&x| x as u32).collect();
        match list.ident("primType") {
            "tri_list" => idx.extend(&ix),
            "tri_strip" => {
                for k in 0..ix.len().saturating_sub(2) {
                    let (a, b, c) = (ix[k], ix[k + 1], ix[k + 2]);
                    if a == b || b == c || a == c {
                        continue;
                    }
                    if k % 2 == 0 {
                        idx.extend([a, b, c]);
                    } else {
                        idx.extend([b, a, c]);
                    }
                }
            }
            p => return Err(format!("{}: primType {p}", n.name).into()),
        }
    }
    if idx.iter().any(|&i| i as usize >= verts) {
        return Err(format!("{}: index out of range", n.name).into());
    }
    // Unindexed, so each triangle knows its corners for the wireframe.
    let stride = if body { 19 } else { 11 };
    let flat: Vec<f32> = idx
        .iter()
        .flat_map(|&i| v[i as usize * stride..(i as usize + 1) * stride].to_vec())
        .collect();
    Ok(Mesh {
        vb: gpu.buffer_init(
            &n.name,
            bytemuck::cast_slice(&flat),
            wgpu::BufferUsages::VERTEX,
        ),
        count: idx.len() as u32,
    })
}

fn find<'a>(n: &'a Node, kind: &str, name: &str) -> Option<&'a Node> {
    if n.kind == kind && n.name == name {
        return Some(n);
    }
    n.fields.iter().find_map(|(_, v)| match v {
        Value::Nodes(ns) => ns.iter().find_map(|c| find(c, kind, name)),
        _ => None,
    })
}

fn float_param(cb: &Node, name: &str) -> Result<f32, Error> {
    cb.nodes("constants")
        .iter()
        .find(|p| p.text("paramName") == name)
        .map(|p| p.num("value", 0) as f32)
        .ok_or_else(|| format!("flockingCB: no {name}").into())
}

impl Bugs {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gpu: &Gpu,
        s: &Samplers,
        flock_nma: &Node,
        fly_nma: &Node,
        geo: &Node,
        rock_cb: &wgpu::Buffer,
        rock_volume: &wgpu::TextureView,
        cubes: [&wgpu::TextureView; 2],
        textures: [wgpu::TextureView; 4],
    ) -> Result<Self, Error> {
        let fcb =
            find(flock_nma, "ConstantBuffer", "flockingCB").ok_or("flock.nma: no flockingCB")?;
        let cb = FlockCB {
            particle_speed_multiplier: float_param(fcb, "particleSpeedMultiplier")?,
            long_term_goal_strength: float_param(fcb, "longTermGoalStrength")?,
            flocking_look_ahead_distance: float_param(fcb, "flockingLookAheadDistance")?,
            flocking_awareness: float_param(fcb, "flockingAwareness")?,
            long_term_goal1: [0.0; 4],
            long_term_goal2: [0.0; 4],
            look: [0.0; 4],
            min_flocking_velocity: float_param(fcb, "minFlockingVelocity")?,
            max_flocking_velocity: float_param(fcb, "maxFlockingVelocity")?,
            emitter_spray_randomness: float_param(fcb, "emitterSprayRandomness")?,
            random_seed: 0.0,
            time: [0.0; 4],
            count: [0; 4],
        };
        // Stream-out room for 256 particles (maxVertexCount).
        let bytes = (256 * STRIDE * 4) as u64;
        let flock = gpu.buffer(
            "SOFlockBuffer",
            bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let readback = gpu.buffer(
            "flock readback",
            ((COUNT * STRIDE * 4) as u64).next_multiple_of(8),
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let flock_cb = gpu.uniform("flockingCB", std::mem::size_of::<FlockCB>() as u64);
        let flock_mod = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("flock"),
                source: wgpu::ShaderSource::Wgsl(
                    [crate::rock::COMMON, include_str!("../shaders/flock.wgsl")]
                        .concat()
                        .into(),
                ),
            });
        let c = wgpu::ShaderStages::COMPUTE;
        let buf = |b, ty| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: c,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let flock_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("flock"),
                entries: &[
                    buf(0, wgpu::BufferBindingType::Uniform),
                    buf(1, wgpu::BufferBindingType::Uniform),
                    buf(2, wgpu::BufferBindingType::Storage { read_only: false }),
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: c,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D3,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: c,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let flock_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("flock"),
                bind_group_layouts: &[Some(&flock_bgl)],
                immediate_size: 0,
            });
        let compute = |entry: &str| {
            gpu.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&flock_layout),
                    module: &flock_mod,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
        };
        let update_pipe = compute("cs_update");
        let emit_pipe = compute("cs_emit");
        let flock_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flock"),
            layout: &flock_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: rock_cb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: flock_cb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: flock.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(rock_volume),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&s.linear_repeat),
                },
            ],
        });

        // Meshes, in this order: wings LO 1-4, HI 1-4, then the bodies.
        let geo_mesh = |name: &str, body: bool| -> Result<Mesh, Error> {
            mesh(
                gpu,
                find(geo, "Mesh", name).ok_or_else(|| format!("geo_fly.nma: no {name}"))?,
                body,
            )
        };
        let mut meshes = Vec::new();
        for k in 1..=4 {
            meshes.push(geo_mesh(&format!("DF_LO_wing_{k}"), false)?);
        }
        for k in 1..=4 {
            meshes.push(geo_mesh(&format!("DF_HI_wing_{k}"), false)?);
        }
        for n in [
            "DF_SUPER_LO_body_mesh",
            "DF_LO_body_mesh",
            "DF_LO_limb_mesh",
            "DF_HI_body_mesh",
            "DF_HI_limb_mesh",
        ] {
            meshes.push(geo_mesh(n, true)?);
        }

        let st = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let mat_bytes = |n: u64| n * 64;
        let globals = gpu.uniform("DragonFly globals", std::mem::size_of::<Globals>() as u64);
        let model = gpu.buffer("DF_model_mats", mat_bytes(SLOTS), st);
        let remap = gpu.buffer("DF_remap_info", 3 * SLOTS * 4, st);
        let skin = [
            gpu.buffer("g_skinCluster1Infuences", mat_bytes(67), st),
            gpu.buffer("g_skinCluster2Infuences", mat_bytes(83), st),
        ];
        let wings = gpu.buffer("DF_wing_mats", mat_bytes(8 * SLOTS), st);

        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("dragonfly"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/dragonfly.wgsl").into()),
            });
        let f4 = |l: u32, o: u64| wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: o,
            shader_location: l,
        };
        let f3 = |l: u32, o: u64| wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: o,
            shader_location: l,
        };
        let f2 = |l: u32, o: u64| wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: o,
            shader_location: l,
        };
        let body_attrs = [
            f4(0, 0),
            f4(1, 16),
            f3(2, 32),
            f3(3, 44),
            f3(4, 56),
            f2(5, 68),
        ];
        let wing_attrs = [f3(2, 0), f3(3, 12), f3(4, 24), f2(5, 36)];
        // The bind group layouts are shared, so the pipelines list them all.
        let bgl0 = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("dragonfly 0"),
                entries: &{
                    let v = wgpu::ShaderStages::VERTEX;
                    let f = wgpu::ShaderStages::FRAGMENT;
                    let vf = v | f;
                    let storage = |b| wgpu::BindGroupLayoutEntry {
                        binding: b,
                        visibility: v,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    };
                    let cube = |b| wgpu::BindGroupLayoutEntry {
                        binding: b,
                        visibility: vf,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::Cube,
                            multisampled: false,
                        },
                        count: None,
                    };
                    let samp = |b| wgpu::BindGroupLayoutEntry {
                        binding: b,
                        visibility: vf,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    };
                    [
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: vf,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        storage(1),
                        storage(2),
                        storage(3),
                        storage(4),
                        storage(5),
                        cube(6),
                        cube(7),
                        samp(8),
                        samp(9),
                        samp(10),
                    ]
                },
            });
        let bgl1 = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("dragonfly 1"),
                entries: &{
                    let f = wgpu::ShaderStages::FRAGMENT;
                    let tex = |b| wgpu::BindGroupLayoutEntry {
                        binding: b,
                        visibility: f,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    };
                    [
                        tex(0),
                        tex(1),
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::VERTEX,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                    ]
                },
            });
        let layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("dragonfly"),
                bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
                immediate_size: 0,
            });
        let pipe = |vs: &str, fs: &str, wing: bool, depth_write: bool| {
            let attrs: &[wgpu::VertexAttribute] = if wing { &wing_attrs } else { &body_attrs };
            let stride = if wing { 44 } else { 76 };
            gpu.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(vs),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some(vs),
                        compilation_options: Default::default(),
                        buffers: &[Some(wgpu::VertexBufferLayout {
                            array_stride: stride,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: attrs,
                        })],
                    },
                    // CullFly: clockwise front faces, back faces culled.
                    primitive: wgpu::PrimitiveState {
                        cull_mode: Some(wgpu::Face::Back),
                        front_face: wgpu::FrontFace::Cw,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: DEPTH_FORMAT,
                        depth_write_enabled: Some(depth_write),
                        depth_compare: Some(wgpu::CompareFunction::Less),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState {
                        count: SAMPLES,
                        ..Default::default()
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &module,
                        entry_point: Some(fs),
                        compilation_options: Default::default(),
                        targets: &[Some(if wing {
                            // BlendWing: alpha blended colour, alpha left alone.
                            wgpu::ColorTargetState {
                                format: COLOR_FORMAT,
                                blend: Some(wgpu::BlendState {
                                    color: wgpu::BlendComponent {
                                        src_factor: wgpu::BlendFactor::SrcAlpha,
                                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                        operation: wgpu::BlendOperation::Add,
                                    },
                                    alpha: wgpu::BlendComponent {
                                        src_factor: wgpu::BlendFactor::Zero,
                                        dst_factor: wgpu::BlendFactor::One,
                                        operation: wgpu::BlendOperation::Add,
                                    },
                                }),
                                write_mask: wgpu::ColorWrites::COLOR,
                            }
                        } else {
                            wgpu::ColorTargetState {
                                format: COLOR_FORMAT,
                                blend: None,
                                write_mask: wgpu::ColorWrites::ALL,
                            }
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
        };
        // 0 SUPER_LO body, 1 LO body, 2 HI body, 3 wings without depth
        // writes (LO and SUPER_LO), 4 HI wings.
        let pipes = vec![
            pipe("vs_super_lo", "fs_body", false, true),
            pipe("vs_lo", "fs_body", false, true),
            pipe("vs_hi", "fs_body", false, true),
            pipe("vs_wing", "fs_wing", true, false),
            pipe("vs_wing", "fs_wing", true, true),
        ];
        let bgl2 = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("flock planes"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
        let plane_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("flock planes"),
                bind_group_layouts: &[Some(&bgl0), Some(&bgl1), Some(&bgl2)],
                immediate_size: 0,
            });
        // FlockDrawPlanesPass draws after the water, into the colour target;
        // here it shares the water's pass, so the rainbow target is masked.
        let plane_pipe = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("flock planes"),
                layout: Some(&plane_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_plane"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_plane"),
                    compilation_options: Default::default(),
                    targets: &[
                        Some(wgpu::ColorTargetState {
                            format: COLOR_FORMAT,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                        Some(wgpu::ColorTargetState {
                            format: crate::water::RAINBOW_FORMAT,
                            blend: None,
                            write_mask: wgpu::ColorWrites::empty(),
                        }),
                    ],
                }),
                multiview_mask: None,
                cache: None,
            });
        let plane_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("flock planes"),
            layout: &bgl2,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: flock.as_entire_binding(),
            }],
        });
        let bg0 = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dragonfly 0"),
            layout: &bgl0,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: model.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: remap.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: skin[0].as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: skin[1].as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wings.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(cubes[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(cubes[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::Sampler(&s.linear_repeat),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: wgpu::BindingResource::Sampler(&s.linear_clamp),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: wgpu::BindingResource::Sampler(&s.aniso),
                },
            ],
        });
        // [body colour, body normals, limb colour, limb normals]; wings use
        // the limb maps.
        let group = |color: &wgpu::TextureView, bump: &wgpu::TextureView, k: u32| {
            let u = gpu.buffer_init(
                "DF shape",
                bytemuck::cast_slice(&[k, 0u32, 0, 0]),
                wgpu::BufferUsages::UNIFORM,
            );
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("dragonfly 1"),
                layout: &bgl1,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(color),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(bump),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: u.as_entire_binding(),
                    },
                ],
            })
        };
        let [bc, bn, lc, ln] = &textures;
        let mut bg1 = vec![group(bc, bn, 0), group(lc, ln, 0)];
        for k in 0..4 {
            bg1.push(group(lc, ln, k));
        }

        // fly_group, in file order. Sphere centres of the wing shapes, for
        // their back-to-front order.
        let centre = |name: &str| -> glam::Vec3 {
            find(fly_nma, "Shape", name).map_or(glam::Vec3::ZERO, |n| {
                glam::Vec3::new(
                    n.num("sphereCenter", 0) as f32,
                    n.num("sphereCenter", 1) as f32,
                    n.num("sphereCenter", 2) as f32,
                )
            })
        };
        let mut shapes = Vec::new();
        for k in 0..4 {
            let n = k + 1;
            shapes.push(Shape {
                lod: 1,
                pipe: 3,
                mesh: k,
                group: 2 + k,
                center: centre(&format!("DF_LO_wing_{n}Shape")),
            });
            shapes.push(Shape {
                lod: 0,
                pipe: 3,
                mesh: k,
                group: 2 + k,
                center: centre(&format!("DF_SUPER_LO_wing_{n}Shape")),
            });
            shapes.push(Shape {
                lod: 2,
                pipe: 4,
                mesh: 4 + k,
                group: 2 + k,
                center: centre(&format!("DF_HI_wing_{n}Shape")),
            });
        }
        let z = glam::Vec3::ZERO;
        shapes.push(Shape {
            lod: 0,
            pipe: 0,
            mesh: 8,
            group: 0,
            center: z,
        });
        shapes.push(Shape {
            lod: 1,
            pipe: 1,
            mesh: 9,
            group: 0,
            center: z,
        });
        shapes.push(Shape {
            lod: 1,
            pipe: 1,
            mesh: 10,
            group: 1,
            center: z,
        });
        shapes.push(Shape {
            lod: 2,
            pipe: 2,
            mesh: 11,
            group: 0,
            center: z,
        });
        shapes.push(Shape {
            lod: 2,
            pipe: 2,
            mesh: 12,
            group: 1,
            center: z,
        });
        let _ = fly_nma;
        Ok(Self {
            cb,
            flock,
            readback,
            flock_cb,
            emit_pipe,
            update_pipe,
            flock_bg,
            particles: vec![0.0; COUNT * STRIDE],
            copied: false,
            pending: false,
            ready: Default::default(),
            count: 0,
            emit: 0,
            globals,
            model,
            remap,
            skin,
            wings,
            pipes,
            plane_pipe,
            plane_bg,
            bg0,
            bg1,
            meshes,
            shapes,
            lod_counts: [0; 3],
            eye: glam::Vec3::ZERO,
            drawn: 0,
        })
    }

    /// The flock is cleared this frame and emitted on the next (the
    /// FlockUpdatePass hooks of 0x41ee90).
    pub fn reset(&mut self) {
        self.count = 0;
        self.emit = 2;
    }

    /// FlockUpdatePass: emits or moves the flock, then copies it for 0x417e30.
    pub fn update(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder) {
        let emit = self.emit == 1;
        if self.emit == 2 {
            self.emit = 1;
        }
        let mut cb = self.cb;
        cb.count = [if emit { 0 } else { self.count }, 0, 0, 0];
        gpu.queue
            .write_buffer(&self.flock_cb, 0, bytemuck::bytes_of(&cb));
        {
            let mut p = enc.begin_compute_pass(&Default::default());
            p.set_bind_group(0, &self.flock_bg, &[]);
            if emit {
                p.set_pipeline(&self.emit_pipe);
            } else {
                p.set_pipeline(&self.update_pipe);
            }
            p.dispatch_workgroups(4, 1, 1);
        }
        if emit {
            self.emit = 0;
            self.count = COUNT as u32;
        }
        if !self.pending {
            enc.copy_buffer_to_buffer(
                &self.flock,
                0,
                &self.readback,
                0,
                (COUNT * STRIDE * 4) as u64,
            );
            self.copied = true;
        }
    }

    /// Reads the flock back after the frame's work is submitted. Natively it
    /// waits, so 0x417e30 sees the last update as in the original; browsers
    /// cannot wait, and take it a frame or two later.
    pub fn read(&mut self, gpu: &Gpu) {
        use std::sync::atomic::Ordering;
        if self.copied {
            self.copied = false;
            self.pending = true;
            let ready = self.ready.clone();
            self.readback
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |_| {
                    ready.store(true, Ordering::Release)
                });
            #[cfg(not(target_arch = "wasm32"))]
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        }
        #[cfg(target_arch = "wasm32")]
        let _ = gpu;
        if self.pending && self.ready.swap(false, Ordering::Acquire) {
            if let Ok(view) = self.readback.slice(..).get_mapped_range() {
                let n = self.particles.len();
                self.particles
                    .copy_from_slice(&bytemuck::cast_slice(&view)[..n]);
            }
            self.readback.unmap();
            self.pending = false;
        }
    }

    /// Uploads one frame of 0x417e30.
    pub fn set(
        &mut self,
        gpu: &Gpu,
        f: &Frame,
        view_proj: Mat4,
        eye: glam::Vec3,
        wing_opacity: f32,
        wireframe: bool,
    ) {
        let q = &gpu.queue;
        let g = Globals {
            view_proj: mat(&view_proj),
            eye: [eye.x, eye.y, eye.z, 0.0],
            misc: [wing_opacity, f32::from(u8::from(wireframe)), 0.0, 0.0],
        };
        q.write_buffer(&self.globals, 0, bytemuck::bytes_of(&g));
        let flat = |ms: &[Mat4]| ms.iter().flat_map(mat).collect::<Vec<f32>>();
        q.write_buffer(&self.model, 0, bytemuck::cast_slice(&flat(&f.model)));
        q.write_buffer(&self.skin[0], 0, bytemuck::cast_slice(&flat(&f.skin[0])));
        q.write_buffer(&self.skin[1], 0, bytemuck::cast_slice(&flat(&f.skin[1])));
        for (k, w) in f.wings.iter().enumerate() {
            q.write_buffer(
                &self.wings,
                k as u64 * SLOTS * 64,
                bytemuck::cast_slice(&flat(w)),
            );
        }
        for (k, l) in f.lod.iter().enumerate() {
            if !l.is_empty() {
                q.write_buffer(&self.remap, k as u64 * SLOTS * 4, bytemuck::cast_slice(l));
            }
            self.lod_counts[k] = l.len() as u32;
        }
        self.eye = eye;
        self.drawn = self.lod_counts.iter().sum();
    }

    /// FlockDrawPlanesPass ('P'): the flock as paper planes.
    pub fn draw_planes<'a>(&'a self, p: &mut wgpu::RenderPass<'a>) {
        if self.count == 0 {
            return;
        }
        p.set_pipeline(&self.plane_pipe);
        p.set_bind_group(0, &self.bg0, &[]);
        p.set_bind_group(1, &self.bg1[0], &[]);
        p.set_bind_group(2, &self.plane_bg, &[]);
        p.draw(0..12 * self.count, 0..1);
    }

    /// drawBugsPass: the bodies (sortSet 0, file order), then the wings
    /// back to front by their shapes' sphere centres.
    pub fn draw<'a>(&'a self, p: &mut wgpu::RenderPass<'a>) {
        let mut wings: Vec<&Shape> = self.shapes.iter().filter(|s| s.pipe >= 3).collect();
        wings.sort_by(|a, b| {
            let da = (a.center - self.eye).length_squared();
            let db = (b.center - self.eye).length_squared();
            db.total_cmp(&da)
        });
        let bodies = self.shapes.iter().filter(|s| s.pipe < 3);
        p.set_bind_group(0, &self.bg0, &[]);
        for s in bodies.chain(wings) {
            let n = self.lod_counts[s.lod];
            if n == 0 {
                continue;
            }
            let m = &self.meshes[s.mesh];
            p.set_pipeline(&self.pipes[s.pipe]);
            p.set_bind_group(1, &self.bg1[s.group], &[]);
            p.set_vertex_buffer(0, m.vb.slice(..));
            let base = s.lod as u32 * SLOTS as u32;
            p.draw(0..m.count, base..base + n);
        }
    }
}
