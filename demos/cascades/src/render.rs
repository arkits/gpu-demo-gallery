//! A frame in the order of sceneBS.nma's render passes: light cubes, rock
//! building, sky (half size) copied into the multisampled scene, rock depth
//! prepass and shading, glow (downsample + four line blurs), composite with
//! rainbows and the overlays.
use bytemuck::{Pod, Zeroable};
use glam::Mat4;

use crate::Error;
use crate::gpu::{Gpu, Samplers};
use crate::rock::{COLOR_FORMAT, DEPTH_FORMAT, Rock, VERTEX};

pub const SAMPLES: u32 = 4;
const GLOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
use crate::water::RAINBOW_FORMAT;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default, Debug)]
pub struct Sliders {
    pub bump_scale: f32,
    pub parallax_depth: f32,
    pub parallax_distance: f32,
    pub fog_density: f32,
    pub vine_thickness: f32,
    pub diffuse_light: f32,
    pub spec_light: f32,
    pub light_wrap: f32,
    pub color_saturation: f32,
    pub texture_scale: f32,
    pub rainbow_degrees: f32,
    pub rainbow_strength: f32,
    pub ambient_occlusion_exp: f32,
    pub pad: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default, Debug)]
pub struct Lights {
    pub col: [[f32; 4]; 3],
    pub avg: [f32; 4],
    pub dir: [[f32; 4]; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct RockDraw {
    pub view_proj: [f32; 16],
    pub noise_xform1: [f32; 16],
    pub eye: [f32; 4],
    pub time: [f32; 4],
    pub planar_scales: [f32; 4],
    pub bump_scales: [f32; 4],
    pub disp_scales: [f32; 4],
    pub misc: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Sky {
    pub view: [f32; 16],
    pub proj: [f32; 16],
    pub xform: [[f32; 16]; 3],
    pub time: [f32; 4],
    pub face: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Post {
    pub axis: [f32; 4],
    pub src: [f32; 4],
    pub glow: [f32; 4],
    pub rainbow_color: [f32; 4],
    pub rainbow_dir: [f32; 4],
    pub inv_view_proj: [f32; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Overlay {
    pub rect: [f32; 4],
    pub misc: [f32; 4],
}

/// Everything a frame needs from the demo's state.
pub struct FrameIn<'a> {
    pub sliders: Sliders,
    pub lights: Lights,
    pub lights_changed: bool,
    pub view: Mat4,
    pub proj: Mat4,
    pub eye: [f32; 3],
    pub blob_xform1: Mat4,
    pub bkg_xform: [Mat4; 3],
    pub anim_time: f32,
    pub real_time: f32,
    pub planar: [f32; 3],
    pub bump: [f32; 3],
    pub disp: [f32; 3],
    pub mip_bias: f32,
    pub brightness: f32,
    pub glow_str: f32,
    pub draw_rock: bool,
    /// 'w' (0x40f630).
    pub wireframe: bool,
    pub rainbow_color: [f32; 4],
    pub rainbow_dir: [f32; 3],
    pub overlays: &'a [(OverlayKind, Overlay)],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    Logo,
    PressF1,
    Help,
    About,
}

struct Targets {
    size: (u32, u32),
    bkg: wgpu::Texture,
    color_ms: wgpu::Texture,
    color: wgpu::Texture,
    depth_ms: wgpu::Texture,
    rainbow_ms: wgpu::Texture,
    rainbow: wgpu::Texture,
    glow: [wgpu::Texture; 2],
}

impl Targets {
    fn new(gpu: &Gpu, (w, h): (u32, u32)) -> Self {
        let hw = (w / 2).max(1);
        let hh = (h / 2).max(1);
        Self {
            size: (w, h),
            bkg: gpu.target("bkgProcTex", [hw, hh, 1], COLOR_FORMAT, 1),
            color_ms: gpu.target("sceneColorTarget", [w, h, 1], COLOR_FORMAT, SAMPLES),
            color: gpu.target("sceneColor resolved", [w, h, 1], COLOR_FORMAT, 1),
            depth_ms: gpu.target("sceneDepthTarget", [w, h, 1], DEPTH_FORMAT, SAMPLES),
            rainbow_ms: gpu.target("sceneRainbowTarget", [w, h, 1], RAINBOW_FORMAT, SAMPLES),
            rainbow: gpu.target("sceneRainbow resolved", [w, h, 1], RAINBOW_FORMAT, 1),
            glow: [
                gpu.target("sceneColorTargetFP2A", [hw, hh, 1], GLOW_FORMAT, 1),
                gpu.target("sceneColorTargetFP2B", [hw, hh, 1], GLOW_FORMAT, 1),
            ],
        }
    }
}

pub struct Lichens {
    pub views: [wgpu::TextureView; 9],
}

pub struct Renderer {
    pub sliders_buf: wgpu::Buffer,
    pub lights_buf: wgpu::Buffer,
    rock_draw_buf: wgpu::Buffer,
    sky_buf: wgpu::Buffer,
    cube_bufs: Vec<wgpu::Buffer>,
    post_bufs: Vec<wgpu::Buffer>,
    overlay_bufs: Vec<wgpu::Buffer>,
    pub diffuse_cube: wgpu::Texture,
    pub spec_cube: wgpu::Texture,
    pub spec_view: wgpu::TextureView,
    pub diffuse_view: wgpu::TextureView,
    sky_pipe: wgpu::RenderPipeline,
    sky_bg: wgpu::BindGroup,
    cube_pipes: [wgpu::RenderPipeline; 2],
    cube_bgs: Vec<wgpu::BindGroup>,
    box_vb: wgpu::Buffer,
    box_ib: wgpu::Buffer,
    zfirst_pipe: wgpu::RenderPipeline,
    rock_pipe: wgpu::RenderPipeline,
    rock_bg: wgpu::BindGroup,
    rock_bg1: Option<wgpu::BindGroup>,
    copy_pipe: wgpu::RenderPipeline,
    down_pipe: wgpu::RenderPipeline,
    blur_pipe: wgpu::RenderPipeline,
    comp_pipe: wgpu::RenderPipeline,
    pic_pipe: wgpu::RenderPipeline,
    logo_pipe: wgpu::RenderPipeline,
    post_mod: wgpu::ShaderModule,
    targets: Option<Targets>,
    post_bgs: Vec<wgpu::BindGroup>,
    overlay_bgs: Vec<(OverlayKind, wgpu::BindGroup)>,
    ov_bg0: [wgpu::BindGroup; 2],
    zfirst_bg: wgpu::BindGroup,
    overlay_tex: Vec<(OverlayKind, wgpu::TextureView, (u32, u32))>,
    detail: [wgpu::TextureView; 2],
    spectrum: wgpu::TextureView,
    surface_format: wgpu::TextureFormat,
    clear_bkg: [f64; 4],
}

fn module(gpu: &Gpu, name: &str, parts: &[&str]) -> wgpu::ShaderModule {
    let src: String = parts.concat();
    gpu.device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(name),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        })
}

#[allow(clippy::too_many_arguments)]
fn pipe(
    gpu: &Gpu,
    m: &wgpu::ShaderModule,
    vs: &str,
    fs: &str,
    buffers: &[Option<wgpu::VertexBufferLayout>],
    targets: &[Option<wgpu::ColorTargetState>],
    depth: Option<wgpu::DepthStencilState>,
    samples: u32,
    topology: wgpu::PrimitiveTopology,
) -> wgpu::RenderPipeline {
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fs),
            layout: None,
            vertex: wgpu::VertexState {
                module: m,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology,
                ..Default::default()
            },
            depth_stencil: depth,
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: m,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets,
            }),
            multiview_mask: None,
            cache: None,
        })
}

pub fn cols(m: Mat4) -> [f32; 16] {
    m.to_cols_array()
}

impl Renderer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gpu: &Gpu,
        s: &Samplers,
        rock: &Rock,
        surface_format: wgpu::TextureFormat,
        noise_uncomp: &[wgpu::TextureView; 3],
        sky_cube: &wgpu::TextureView,
        wetness: &wgpu::Buffer,
        detail: [wgpu::TextureView; 2],
        spectrum: wgpu::TextureView,
        overlays: Vec<(OverlayKind, wgpu::TextureView, (u32, u32))>,
    ) -> Result<Self, Error> {
        let sliders_buf = gpu.uniform("SliderCB", 64);
        let lights_buf = gpu.uniform("LightCB", std::mem::size_of::<Lights>() as u64);
        let rock_draw_buf = gpu.uniform("rock ShaderCB", std::mem::size_of::<RockDraw>() as u64);
        let sky_buf = gpu.uniform("bkg ShaderCB", std::mem::size_of::<Sky>() as u64);
        let cube_bufs: Vec<_> = (0..12)
            .map(|_| gpu.uniform("cube face", std::mem::size_of::<Sky>() as u64))
            .collect();
        let post_bufs: Vec<_> = (0..6)
            .map(|_| gpu.uniform("post", std::mem::size_of::<Post>() as u64))
            .collect();
        let overlay_bufs: Vec<_> = (0..4).map(|_| gpu.uniform("overlay", 32)).collect();
        let cube = |label, size| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 6,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let diffuse_cube = cube("DiffuseLightCube", 16);
        let spec_cube = cube("SpecLightCube", 32);
        let cube_view = |t: &wgpu::Texture| {
            t.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            })
        };

        let sky_mod = module(gpu, "sky", &[include_str!("../shaders/sky.wgsl")]);
        let box_layout = wgpu::VertexBufferLayout {
            array_stride: 12,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3],
        };
        let sky_pipe = pipe(
            gpu,
            &sky_mod,
            "vs_bkg",
            "fs_bkg",
            &[Some(box_layout)],
            &[Some(COLOR_FORMAT.into())],
            None,
            1,
            wgpu::PrimitiveTopology::TriangleList,
        );
        let cube_pipes = ["fs_diffuse_cube", "fs_spec_cube"].map(|fs| {
            pipe(
                gpu,
                &sky_mod,
                "vs_full",
                fs,
                &[],
                &[Some(wgpu::TextureFormat::Rgba16Float.into())],
                None,
                1,
                wgpu::PrimitiveTopology::TriangleList,
            )
        });
        use wgpu::BindingResource as R;
        fn sky_entries<'a>(
            sl: &'a wgpu::Buffer,
            li: &'a wgpu::Buffer,
            buf: &'a wgpu::Buffer,
        ) -> Vec<wgpu::BindGroupEntry<'a>> {
            vec![
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: sl.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: li.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buf.as_entire_binding(),
                },
            ]
        }
        let mut e = sky_entries(&sliders_buf, &lights_buf, &sky_buf);
        e.extend([
            wgpu::BindGroupEntry {
                binding: 3,
                resource: R::TextureView(&noise_uncomp[0]),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: R::TextureView(&noise_uncomp[1]),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: R::TextureView(&noise_uncomp[2]),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: R::TextureView(sky_cube),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: R::Sampler(&s.linear_repeat),
            },
        ]);
        let sky_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sky"),
            layout: &sky_pipe.get_bind_group_layout(0),
            entries: &e,
        });
        let cube_bgs = (0..12)
            .map(|i| {
                gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("cube"),
                    layout: &cube_pipes[i / 6].get_bind_group_layout(0),
                    entries: &sky_entries(&sliders_buf, &lights_buf, &cube_bufs[i]),
                })
            })
            .collect();
        // QuadGeomBlurBox from background.nma.
        let corners: [[f32; 3]; 24] = [
            [1.0, -1.0, -1.0],
            [1.0, 1.0, -1.0],
            [1.0, -1.0, 1.0],
            [1.0, 1.0, 1.0],
            [-1.0, -1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [-1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [1.0, 1.0, 1.0],
            [1.0, 1.0, -1.0],
            [-1.0, 1.0, 1.0],
            [-1.0, 1.0, -1.0],
            [1.0, -1.0, -1.0],
            [1.0, -1.0, 1.0],
            [-1.0, -1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [1.0, 1.0, 1.0],
            [-1.0, -1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [-1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [1.0, -1.0, -1.0],
            [1.0, 1.0, -1.0],
        ];
        let idx: Vec<u16> = (0..6u16)
            .flat_map(|f| [0, 2, 1, 2, 1, 3].map(|k| f * 4 + k))
            .collect();
        let box_vb = gpu.buffer_init(
            "QuadGeomBlurBox",
            bytemuck::cast_slice(&corners),
            wgpu::BufferUsages::VERTEX,
        );
        let box_ib = gpu.buffer_init(
            "QuadGeomBlurBox idx",
            bytemuck::cast_slice(&idx),
            wgpu::BufferUsages::INDEX,
        );

        let rock_mod = module(
            gpu,
            "rock",
            &[crate::rock::COMMON, include_str!("../shaders/rock.wgsl")],
        );
        let rock_layout = wgpu::VertexBufferLayout {
            array_stride: VERTEX,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
        };
        let depth = |write: bool, cmp| {
            Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(write),
                depth_compare: Some(cmp),
                stencil: Default::default(),
                bias: Default::default(),
            })
        };
        let rgb_only = wgpu::ColorTargetState {
            format: COLOR_FORMAT,
            blend: None,
            write_mask: wgpu::ColorWrites::COLOR,
        };
        // _CullDefault: back faces (counter-clockwise front) culled.
        let zfirst_pipe_desc = |vs: &str, fs: &str, dep| {
            gpu.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(fs),
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: &rock_mod,
                        entry_point: Some(vs),
                        compilation_options: Default::default(),
                        buffers: &[Some(rock_layout.clone())],
                    },
                    primitive: wgpu::PrimitiveState {
                        cull_mode: Some(wgpu::Face::Back),
                        front_face: wgpu::FrontFace::Ccw,
                        ..Default::default()
                    },
                    depth_stencil: dep,
                    multisample: wgpu::MultisampleState {
                        count: SAMPLES,
                        ..Default::default()
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &rock_mod,
                        entry_point: Some(fs),
                        compilation_options: Default::default(),
                        targets: &[Some(rgb_only.clone())],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
        };
        let zfirst_pipe = zfirst_pipe_desc(
            "vs_zfirst",
            "fs_zfirst",
            depth(true, wgpu::CompareFunction::Less),
        );
        let rock_pipe = zfirst_pipe_desc(
            "vs_rock",
            "fs_rock",
            depth(true, wgpu::CompareFunction::LessEqual),
        );
        let rock_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rock"),
            layout: &rock_pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: rock.cb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: sliders_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: lights_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: rock_draw_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: R::TextureView(&noise_uncomp[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: R::TextureView(&noise_uncomp[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: R::TextureView(&noise_uncomp[2]),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wetness.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 9,
                    resource: R::TextureView(&cube_view(&diffuse_cube)),
                },
                wgpu::BindGroupEntry {
                    binding: 10,
                    resource: R::TextureView(&cube_view(&spec_cube)),
                },
                wgpu::BindGroupEntry {
                    binding: 11,
                    resource: R::Sampler(&s.linear_repeat),
                },
                wgpu::BindGroupEntry {
                    binding: 12,
                    resource: R::Sampler(&s.aniso),
                },
            ],
        });

        let post_mod = module(gpu, "post", &[include_str!("../shaders/post.wgsl")]);
        let tri = wgpu::PrimitiveTopology::TriangleList;
        // blitBkgPass shares the scene's render pass here: no depth test or write.
        let no_depth = Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        });
        let copy_pipe = pipe(
            gpu,
            &post_mod,
            "vs_full",
            "fs_copy",
            &[],
            &[Some(COLOR_FORMAT.into())],
            no_depth,
            SAMPLES,
            tri,
        );
        let down_pipe = pipe(
            gpu,
            &post_mod,
            "vs_full",
            "fs_downsample",
            &[],
            &[Some(GLOW_FORMAT.into())],
            None,
            1,
            tri,
        );
        let blur_pipe = pipe(
            gpu,
            &post_mod,
            "vs_full",
            "fs_lineblur",
            &[],
            &[Some(GLOW_FORMAT.into())],
            None,
            1,
            tri,
        );
        let comp_pipe = pipe(
            gpu,
            &post_mod,
            "vs_full",
            "fs_composite",
            &[],
            &[Some(surface_format.into())],
            None,
            1,
            tri,
        );
        let alpha = wgpu::ColorTargetState {
            format: surface_format,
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
            write_mask: wgpu::ColorWrites::ALL,
        };
        let strip = wgpu::PrimitiveTopology::TriangleStrip;
        let pic_pipe = pipe(
            gpu,
            &post_mod,
            "vs_overlay",
            "fs_picture",
            &[],
            &[Some(alpha.clone())],
            None,
            1,
            strip,
        );
        let logo_pipe = pipe(
            gpu,
            &post_mod,
            "vs_overlay",
            "fs_logo",
            &[],
            &[Some(alpha)],
            None,
            1,
            strip,
        );
        let overlay_bgs = overlays
            .iter()
            .enumerate()
            .map(|(i, (k, view, _))| {
                let p = if *k == OverlayKind::Logo {
                    &logo_pipe
                } else {
                    &pic_pipe
                };
                let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("overlay"),
                    layout: &p.get_bind_group_layout(1),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: overlay_bufs[i].as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: R::TextureView(view),
                        },
                    ],
                });
                (*k, bg)
            })
            .collect();
        let ov_bg0 = [&pic_pipe, &logo_pipe].map(|p| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("overlay sampler"),
                layout: &p.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 4,
                    resource: R::Sampler(&s.linear_clamp),
                }],
            })
        });
        let zfirst_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("zfirst"),
            layout: &zfirst_pipe.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 3,
                resource: rock_draw_buf.as_entire_binding(),
            }],
        });
        let spec_view = cube_view(&spec_cube);
        let diffuse_view = cube_view(&diffuse_cube);
        Ok(Self {
            spec_view,
            diffuse_view,
            ov_bg0,
            zfirst_bg,
            sliders_buf,
            lights_buf,
            rock_draw_buf,
            sky_buf,
            cube_bufs,
            post_bufs,
            overlay_bufs,
            diffuse_cube,
            spec_cube,
            sky_pipe,
            sky_bg,
            cube_pipes,
            cube_bgs,
            box_vb,
            box_ib,
            zfirst_pipe,
            rock_pipe,
            rock_bg,
            rock_bg1: None,
            copy_pipe,
            down_pipe,
            blur_pipe,
            comp_pipe,
            pic_pipe,
            logo_pipe,
            post_mod,
            targets: None,
            post_bgs: Vec::new(),
            overlay_bgs,
            overlay_tex: overlays,
            detail,
            spectrum,
            surface_format,
            clear_bkg: [0.4, 0.43, 0.49, 1.0],
        })
    }

    /// The three chosen lichens: colour, bump, displacement.
    pub fn set_lichens(&mut self, gpu: &Gpu, l: &Lichens) {
        use wgpu::BindingResource as R;
        let mut entries: Vec<wgpu::BindGroupEntry> = l
            .views
            .iter()
            .enumerate()
            .map(|(i, v)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: R::TextureView(v),
            })
            .collect();
        entries.push(wgpu::BindGroupEntry {
            binding: 9,
            resource: R::TextureView(&self.detail[0]),
        });
        entries.push(wgpu::BindGroupEntry {
            binding: 10,
            resource: R::TextureView(&self.detail[1]),
        });
        self.rock_bg1 = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lichens"),
            layout: &self.rock_pipe.get_bind_group_layout(1),
            entries: &entries,
        }));
    }

    fn ensure_targets(&mut self, gpu: &Gpu, s: &Samplers, size: (u32, u32)) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let t = Targets::new(gpu, size);
        use wgpu::BindingResource as R;
        let v = |t: &wgpu::Texture| t.create_view(&Default::default());
        let (bkg, color, rainbow, g0, g1) = (
            v(&t.bkg),
            v(&t.color),
            v(&t.rainbow),
            v(&t.glow[0]),
            v(&t.glow[1]),
        );
        let spectrum = &self.spectrum;
        // copy, downsample, blur x4, composite.
        // Auto layouts hold only the bindings an entry point uses.
        let make = |i: usize,
                    p: &wgpu::RenderPipeline,
                    a: &wgpu::TextureView,
                    b: &wgpu::TextureView,
                    used: &[u32]| {
            let all = [
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.sliders_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.post_bufs[i].as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: R::TextureView(a),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: R::TextureView(b),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: R::Sampler(&s.linear_clamp),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: R::TextureView(spectrum),
                },
            ];
            let entries: Vec<_> = all
                .into_iter()
                .filter(|e| used.contains(&e.binding))
                .collect();
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post"),
                layout: &p.get_bind_group_layout(0),
                entries: &entries,
            })
        };
        self.post_bgs = vec![
            make(0, &self.copy_pipe, &bkg, &bkg, &[2, 4]),
            make(1, &self.down_pipe, &color, &rainbow, &[1, 2, 3, 4]),
            make(2, &self.blur_pipe, &g0, &g0, &[1, 2, 4]),
            make(3, &self.blur_pipe, &g1, &g1, &[1, 2, 4]),
            make(4, &self.blur_pipe, &g0, &g0, &[1, 2, 4]),
            make(5, &self.blur_pipe, &g1, &g1, &[1, 2, 4]),
        ];
        self.post_bgs
            .push(make(0, &self.comp_pipe, &g0, &color, &[0, 1, 2, 3, 4, 5]));
        self.targets = Some(t);
    }

    pub fn render_cubes(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder) {
        for (c, (tex, size)) in [(&self.diffuse_cube, 16.0f32), (&self.spec_cube, 32.0)]
            .iter()
            .enumerate()
        {
            for f in 0..6 {
                let i = c * 6 + f;
                let mut sky = Sky::zeroed();
                sky.face = [f as f32, *size, 0.0, 0.0];
                gpu.queue
                    .write_buffer(&self.cube_bufs[i], 0, bytemuck::bytes_of(&sky));
                let view = tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: f as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("light cube"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                p.set_pipeline(&self.cube_pipes[c]);
                p.set_bind_group(0, &self.cube_bgs[i], &[]);
                p.draw(0..3, 0..1);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn frame(
        &mut self,
        gpu: &Gpu,
        s: &Samplers,
        rock: &Rock,
        water: Option<&crate::water::Water>,
        bugs: Option<&crate::bugs::Bugs>,
        planes: Option<&crate::bugs::Bugs>,
        panel: Option<&mut crate::panel::Panel>,
        enc: &mut wgpu::CommandEncoder,
        out: &wgpu::TextureView,
        size: (u32, u32),
        f: &FrameIn,
    ) {
        self.ensure_targets(gpu, s, size);
        gpu.queue
            .write_buffer(&self.sliders_buf, 0, bytemuck::bytes_of(&f.sliders));
        gpu.queue
            .write_buffer(&self.lights_buf, 0, bytemuck::bytes_of(&f.lights));
        if f.lights_changed {
            self.render_cubes(gpu, enc);
        }
        let vp = f.proj * f.view;
        let rd = RockDraw {
            view_proj: cols(vp),
            noise_xform1: cols(f.blob_xform1),
            eye: [f.eye[0], f.eye[1], f.eye[2], 0.0],
            time: [f.anim_time, f.real_time, 0.0, 0.0],
            planar_scales: [f.planar[0], f.planar[1], f.planar[2], 1.0],
            bump_scales: [f.bump[0], f.bump[1], f.bump[2], 1.0],
            disp_scales: [f.disp[0], f.disp[1], f.disp[2], 1.0],
            // Wireframe: rock.vsh's zbias of -1e-5 (0x40f630).
            misc: [
                f.mip_bias,
                if f.wireframe { -1.0e-5 } else { 0.0 },
                f32::from(u8::from(f.wireframe)),
                0.0,
            ],
        };
        gpu.queue
            .write_buffer(&self.rock_draw_buf, 0, bytemuck::bytes_of(&rd));
        let sky = Sky {
            view: cols(f.view),
            proj: cols(f.proj),
            xform: f.bkg_xform.map(cols),
            time: [f.anim_time, f.real_time, 0.0, 0.0],
            face: [0.0; 4],
        };
        gpu.queue
            .write_buffer(&self.sky_buf, 0, bytemuck::bytes_of(&sky));
        let t = self.targets.as_ref().expect("targets");
        let (w, h) = size;
        let (hw, hh) = ((w / 2).max(1) as f32, (h / 2).max(1) as f32);
        let mut post = Post {
            axis: [0.0; 4],
            src: [w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32],
            glow: [f.glow_str, f.brightness, 0.0, 0.0],
            rainbow_color: f.rainbow_color,
            rainbow_dir: [f.rainbow_dir[0], f.rainbow_dir[1], f.rainbow_dir[2], 0.0],
            inv_view_proj: cols(vp.inverse()),
        };
        gpu.queue
            .write_buffer(&self.post_bufs[1], 0, bytemuck::bytes_of(&post));
        gpu.queue
            .write_buffer(&self.post_bufs[0], 0, bytemuck::bytes_of(&post));
        let axes = [
            [1.2, 0.2, 0.5, 0.5],
            [-0.2, 1.2, -0.5, -0.5],
            [0.6, 0.0, 0.5, 0.5],
            [0.0, 0.6, -0.5, -0.5],
        ];
        for (k, a) in axes.iter().enumerate() {
            post.axis = *a;
            post.src = [hw, hh, 1.0 / hw, 1.0 / hh];
            gpu.queue
                .write_buffer(&self.post_bufs[2 + k], 0, bytemuck::bytes_of(&post));
        }
        let view = |t: &wgpu::Texture| t.create_view(&Default::default());
        // drawBkgPass
        {
            let v = view(&t.bkg);
            let c = self.clear_bkg;
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("drawBkgPass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &v,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: c[0],
                            g: c[1],
                            b: c[2],
                            a: c[3],
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            p.set_pipeline(&self.sky_pipe);
            p.set_bind_group(0, &self.sky_bg, &[]);
            p.set_vertex_buffer(0, self.box_vb.slice(..));
            p.set_index_buffer(self.box_ib.slice(..), wgpu::IndexFormat::Uint16);
            p.draw_indexed(0..36, 0, 0..1);
        }
        // blitBkgPass, drawRockPass_zfirst, drawRockPass.
        {
            let cv = view(&t.color_ms);
            let dv = view(&t.depth_ms);
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &cv,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dv,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            p.set_pipeline(&self.copy_pipe);
            p.set_bind_group(0, &self.post_bgs[0], &[]);
            p.draw(0..3, 0..1);
            if f.draw_rock && self.rock_bg1.is_some() {
                p.set_pipeline(&self.zfirst_pipe);
                p.set_bind_group(0, &self.zfirst_bg, &[]);
                for (vb, args) in rock.vbs.iter().zip(&rock.args) {
                    p.set_vertex_buffer(0, vb.slice(..));
                    p.draw_indirect(args, 0);
                }
                p.set_pipeline(&self.rock_pipe);
                p.set_bind_group(0, &self.rock_bg, &[]);
                p.set_bind_group(1, self.rock_bg1.as_ref(), &[]);
                for (vb, args) in rock.vbs.iter().zip(&rock.args) {
                    p.set_vertex_buffer(0, vb.slice(..));
                    p.draw_indirect(args, 0);
                }
            }
            // drawBugsPass, after the rock (FlockUpdatePass ran before).
            if let Some(b) = bugs {
                b.draw(&mut p);
            }
        }
        // ClearRainbowPass and ParticleWaterDrawPass (colour and rainbow map),
        // resolving both: the original's samplers read the multisampled targets
        // through a resolve.
        {
            let cv = view(&t.color_ms);
            let rv = view(&t.color);
            let dv = view(&t.depth_ms);
            let rmv = view(&t.rainbow_ms);
            let rrv = view(&t.rainbow);
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ParticleWaterDrawPass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &cv,
                        depth_slice: None,
                        resolve_target: Some(&rv),
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &rmv,
                        depth_slice: None,
                        resolve_target: Some(&rrv),
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dv,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            if let Some(w) = water {
                w.draw(&mut p);
            }
            if let Some(b) = planes {
                b.draw_planes(&mut p);
            }
        }
        let pass = |enc: &mut wgpu::CommandEncoder,
                    target: &wgpu::TextureView,
                    p: &wgpu::RenderPipeline,
                    bg: &wgpu::BindGroup| {
            let mut r = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            r.set_pipeline(p);
            r.set_bind_group(0, bg, &[]);
            r.draw(0..3, 0..1);
        };
        let g = [view(&t.glow[0]), view(&t.glow[1])];
        pass(enc, &g[0], &self.down_pipe, &self.post_bgs[1]);
        pass(enc, &g[1], &self.blur_pipe, &self.post_bgs[2]);
        pass(enc, &g[0], &self.blur_pipe, &self.post_bgs[3]);
        pass(enc, &g[1], &self.blur_pipe, &self.post_bgs[4]);
        pass(enc, &g[0], &self.blur_pipe, &self.post_bgs[5]);
        // nvPrimaryRenderPass: composite, then the overlays.
        {
            let mut r = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nvPrimaryRenderPass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            r.set_pipeline(&self.comp_pipe);
            r.set_bind_group(0, &self.post_bgs[6], &[]);
            r.draw(0..3, 0..1);
            for (i, (kind, o)) in f.overlays.iter().enumerate() {
                let Some(bg) = self.overlay_bgs.iter().find(|b| b.0 == *kind) else {
                    continue;
                };
                let k = self
                    .overlay_bgs
                    .iter()
                    .position(|b| b.0 == *kind)
                    .unwrap_or(i);
                gpu.queue
                    .write_buffer(&self.overlay_bufs[k], 0, bytemuck::bytes_of(o));
                let p = if *kind == OverlayKind::Logo {
                    &self.logo_pipe
                } else {
                    &self.pic_pipe
                };
                r.set_pipeline(p);
                let g0 = if *kind == OverlayKind::Logo {
                    &self.ov_bg0[1]
                } else {
                    &self.ov_bg0[0]
                };
                r.set_bind_group(0, g0, &[]);
                r.set_bind_group(1, &bg.1, &[]);
                r.draw(0..4, 0..1);
            }
            if let Some(pn) = panel {
                pn.draw(gpu, &f.sliders, size, &mut r);
            }
        }
        let _ = (&self.post_mod, self.surface_format, &self.overlay_tex);
    }

    pub fn overlay_size(&self, k: OverlayKind) -> Option<(u32, u32)> {
        self.overlay_tex.iter().find(|o| o.0 == k).map(|o| o.2)
    }
}
