//! Draws the scene's render passes in order (NVDemoView's pass loop) with wgpu.
//!
//! Per pass: the viewport is the size of the depth target, else of the first color target,
//! else the window (`0x4579e0`); cameras with `useScreenAspectRatio` take its aspect; the
//! targets are cleared as the pass says; scene backgrounds draw first when it uses them, then
//! its shapes in order (every sort set and type here is 0, insertion order). Inactive passes
//! (`active 0`) are skipped. Programs are the demo's Cg compiled for gp4vp/gp4fp and
//! translated by `gp4`; their parameters are set by name each draw from the shader's and
//! then the shape's parameter lists.
use std::collections::HashMap;

use bytemuck::cast_slice;
use gp4::Target;

use crate::image::{self, Image, Texels};
use crate::math::Mat4;
use crate::scene::{Param, SAMPLER_DEFAULT, Scene, ShapeNode, TextureSource};

pub type Error = Box<dyn std::error::Error>;

pub const WINDOW: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub struct Program {
    pub listing: gp4::Program,
    iface: gp4::Interface,
    /// Translated for drawing to the window and (y flipped) to textures.
    modules: [wgpu::ShaderModule; 2],
    layout: wgpu::BindGroupLayout,
    /// (buffer, member) -> first register, count.
    consts: HashMap<(String, String), (u32, u32)>,
    /// Sampler name -> unit.
    units: HashMap<String, u32>,
    /// Input name (`a2v.objCoord`) -> location.
    inputs: HashMap<String, u32>,
}

pub struct Tex {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// The multisampled surface drawn to, resolved into `texture`.
    pub ms: Option<wgpu::TextureView>,
    pub format: wgpu::TextureFormat,
    pub size: (u32, u32),
    pub cube: bool,
}

struct Mesh {
    buffers: Vec<(String, u32, wgpu::Buffer)>,
    index: wgpu::Buffer,
    count: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PipeKey {
    vs: usize,
    fs: usize,
    geometry: usize,
    blend: u8,
    depth: u8,
    color: Option<wgpu::TextureFormat>,
    depth_format: Option<wgpu::TextureFormat>,
    samples: u32,
    flip: bool,
    lines: bool,
}

/// What a draw call needs besides the scene: the frame's matrices.
#[derive(Clone, Copy)]
pub struct View {
    pub v: Mat4,
    pub p: Mat4,
    pub eye: [f32; 3],
}

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub programs: Vec<Program>,
    pub textures: Vec<Option<Tex>>,
    meshes: Vec<Mesh>,
    bkg_mesh: usize,
    pipelines: HashMap<PipeKey, (wgpu::RenderPipeline, Vec<usize>)>,
    samplers: HashMap<(u32, u32, u32, u32, bool), wgpu::Sampler>,
    uniforms: wgpu::Buffer,
    uniform_at: u64,
    align: u64,
    pub window: (u32, u32),
    /// The size bigRender targets get (displayArgs.txt's rendered resolution).
    pub render_size: (u32, u32),
    pub wireframe: bool,
    line_meshes: HashMap<usize, (wgpu::Buffer, u32)>,
    blit: Option<(
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
        wgpu::BindGroupLayout,
    )>,
    dummy2d: wgpu::TextureView,
    dummy_cube: wgpu::TextureView,
    dummy_depth: wgpu::TextureView,
    /// Menu quads' corner buffers, rewritten each frame: wgpu on the web frees
    /// nothing when a buffer is dropped, and making three a quad every frame
    /// ran Chrome out of buffer memory (Sentry, 2026-12-07). `quad_at` counts
    /// those used this frame; texture coordinates and indices never change.
    quads: Vec<wgpu::Buffer>,
    quad_at: usize,
    quad_uv: wgpu::Buffer,
    quad_index: wgpu::Buffer,
}

const UNIFORM_SIZE: u64 = 4 << 20;

/// The background cube (`0x486370`): 8 corners at ±1 with directions ±1/√3, 36 indices from
/// the table at 0x50e2e0.
const BKG_POS: [f32; 24] = [
    -1., -1., 1., -1., 1., 1., 1., -1., 1., 1., 1., 1., -1., 1., -1., 1., 1., -1., -1., -1., -1.,
    1., -1., -1.,
];
const BKG_TEX: [f32; 24] = [
    -0.57735, -0.57735, 0.57735, -0.57735, 0.57735, 0.57735, 0.57735, -0.57735, 0.57735, 0.57735,
    0.57735, 0.57735, -0.57735, 0.57735, -0.57735, 0.57735, 0.57735, -0.57735, -0.57735, -0.57735,
    -0.57735, 0.57735, -0.57735, -0.57735,
];
const BKG_IDX: [u32; 36] = [
    0, 1, 2, 2, 1, 3, 1, 4, 3, 3, 4, 5, 4, 6, 5, 5, 6, 7, 6, 0, 7, 7, 0, 2, 2, 3, 7, 7, 3, 5, 6, 4,
    0, 0, 4, 1,
];

fn texture_format(f: u32) -> Result<wgpu::TextureFormat, Error> {
    use wgpu::TextureFormat as F;
    Ok(match f {
        2 | 3 => F::Rgba8Unorm,
        // GL_DEPTH_COMPONENT32 was stored as 24 bits on the GeForce 8800.
        23 | 24 => F::Depth24Plus,
        25..=28 => F::Rgba16Float,
        29..=32 => F::Rgba32Float,
        _ => return Err(format!("render target format {f} not supported").into()),
    })
}

impl Renderer {
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        window: (u32, u32),
        render_size: (u32, u32),
    ) -> Renderer {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("constants"),
            size: UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let align = device.limits().min_uniform_buffer_offset_alignment as u64;
        let mk = |dim: wgpu::TextureViewDimension, layers: u32, format: wgpu::TextureFormat| {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("dummy"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: layers,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            t.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(dim),
                ..Default::default()
            })
        };
        let dummy2d = mk(
            wgpu::TextureViewDimension::D2,
            1,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let dummy_cube = mk(
            wgpu::TextureViewDimension::Cube,
            6,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let dummy_depth = mk(
            wgpu::TextureViewDimension::D2,
            1,
            wgpu::TextureFormat::Depth24Plus,
        );
        let fixed = |label, d: &[u8], usage| {
            wgpu::util::DeviceExt::create_buffer_init(&device, &wgpu::util::BufferInitDescriptor { label: Some(label), contents: d, usage })
        };
        let quad_uv = fixed("menu uv", cast_slice(&[0.0f32, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]), wgpu::BufferUsages::VERTEX);
        let quad_index = fixed("menu indices", cast_slice(&[0u32, 1, 2, 0, 2, 3]), wgpu::BufferUsages::INDEX);
        Renderer {
            quads: vec![],
            quad_at: 0,
            quad_uv,
            quad_index,
            device,
            queue,
            programs: vec![],
            textures: vec![],
            meshes: vec![],
            bkg_mesh: 0,
            pipelines: HashMap::new(),
            samplers: HashMap::new(),
            uniforms,
            uniform_at: 0,
            align,
            window,
            render_size,
            wireframe: false,
            line_meshes: HashMap::new(),
            blit: None,
            dummy2d,
            dummy_cube,
            dummy_depth,
        }
    }

    pub fn add_program(&mut self, text: &str, name: &str) -> Result<usize, Error> {
        let listing = gp4::parse(text).map_err(|e| format!("{name}: {e}"))?;
        let mut modules = Vec::new();
        let mut iface = None;
        for flip in [false, true] {
            let (src, i) = gp4::wgsl(&listing, &gp4::Options { flip_y: flip })
                .map_err(|e| format!("{name}: {e}"))?;
            modules.push(
                self.device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some(name),
                        source: wgpu::ShaderSource::Wgsl(src.into()),
                    }),
            );
            iface = Some(i);
        }
        let iface = iface.unwrap();
        let vis = if listing.stage == gp4::Stage::Vertex {
            wgpu::ShaderStages::VERTEX
        } else {
            wgpu::ShaderStages::FRAGMENT
        };
        let mut entries = vec![wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: vis,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }];
        for (k, (_, t)) in iface.textures.iter().enumerate() {
            let (sample_type, dim, st) = match t {
                Target::T2D => (
                    wgpu::TextureSampleType::Float { filterable: true },
                    wgpu::TextureViewDimension::D2,
                    wgpu::SamplerBindingType::Filtering,
                ),
                Target::Cube => (
                    wgpu::TextureSampleType::Float { filterable: true },
                    wgpu::TextureViewDimension::Cube,
                    wgpu::SamplerBindingType::Filtering,
                ),
                Target::Shadow2D => (
                    wgpu::TextureSampleType::Depth,
                    wgpu::TextureViewDimension::D2,
                    wgpu::SamplerBindingType::Comparison,
                ),
            };
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: 1 + 2 * k as u32,
                visibility: vis,
                ty: wgpu::BindingType::Texture {
                    sample_type,
                    view_dimension: dim,
                    multisampled: false,
                },
                count: None,
            });
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: 2 + 2 * k as u32,
                visibility: vis,
                ty: wgpu::BindingType::Sampler(st),
                count: None,
            });
        }
        let layout = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(name),
                entries: &entries,
            });
        let mut consts = HashMap::new();
        let mut units = HashMap::new();
        let mut inputs = HashMap::new();
        for v in &listing.vars {
            if let Some(a) = v.attribute() {
                inputs.insert(v.name.clone(), a);
                continue;
            }
            if let Some(u) = v.texunit() {
                units.insert(v.name.rsplit('.').next().unwrap_or(&v.name).to_owned(), u);
                continue;
            }
            if let Some(c) = v.constants() {
                // 0x49ae60: struct uniforms are buffers by their name; loose ones go to
                // s_shaderParams (s_*) or _shapeParams.
                let key = match v.name.split_once('.') {
                    Some((b, m)) => (b.to_owned(), m.to_owned()),
                    None => (
                        (if v.name.starts_with("s_") {
                            "s_shaderParams"
                        } else {
                            "_shapeParams"
                        })
                        .to_owned(),
                        v.name.clone(),
                    ),
                };
                consts.insert(key, c);
            }
        }
        self.programs.push(Program {
            listing,
            iface,
            modules: [modules.remove(0), modules.remove(0)],
            layout,
            consts,
            units,
            inputs,
        });
        Ok(self.programs.len() - 1)
    }

    fn upload(&mut self, imgs: &[Image], cube: bool, label: &str) -> Tex {
        let f = imgs[0].texels;
        let format = match f {
            Texels::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
            Texels::Rgba16F => wgpu::TextureFormat::Rgba16Float,
        };
        let (w, h) = (imgs[0].width, imgs[0].height);
        let levels = 32 - w.max(h).leading_zeros();
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: imgs.len() as u32,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let bpp = if f == Texels::Rgba8 { 4 } else { 8 };
        let write = |img: &Image, level: u32, layer: usize| {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &img.data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(img.width * bpp),
                    rows_per_image: Some(img.height),
                },
                wgpu::Extent3d {
                    width: img.width,
                    height: img.height,
                    depth_or_array_layers: 1,
                },
            );
        };
        for (layer, img) in imgs.iter().enumerate() {
            write(img, 0, layer);
        }
        // GL_GENERATE_MIPMAP: each level a box filter of the one above (0x4a3c60 sets it when
        // the image brings fewer levels than the texture has).
        if cube {
            // Here, not on the GPU: WebGL2 cannot sample one face of a cube as a 2D texture,
            // and the levels came out black there.
            for (layer, img) in imgs.iter().enumerate() {
                let mut level = img.halved();
                for l in 1..levels {
                    write(&level, l, layer);
                    level = level.halved();
                }
            }
        } else {
            self.mips(&texture, format, levels, imgs.len() as u32);
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(if cube {
                wgpu::TextureViewDimension::Cube
            } else {
                wgpu::TextureViewDimension::D2
            }),
            ..Default::default()
        });
        Tex {
            texture,
            view,
            ms: None,
            format,
            size: (w, h),
            cube,
        }
    }

    fn mips(
        &mut self,
        texture: &wgpu::Texture,
        format: wgpu::TextureFormat,
        levels: u32,
        layers: u32,
    ) {
        if self.blit.is_none() {
            let src = "
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
struct O { @builtin(position) p: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> O {
  let x = f32((i << 1u) & 2u); let y = f32(i & 2u);
  var o: O; o.p = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0); o.uv = vec2<f32>(x, y); return o;
}
@fragment fn fs(i: O) -> @location(0) vec4<f32> { return textureSampleLevel(t, s, i.uv, 0.0); }";
            let m = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("mips"),
                    source: wgpu::ShaderSource::Wgsl(src.into()),
                });
            let bgl = self
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("mips"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });
            let pl = self
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&bgl)],
                    immediate_size: 0,
                });
            let mk = |f: wgpu::TextureFormat| {
                self.device
                    .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                        label: Some("mips"),
                        layout: Some(&pl),
                        vertex: wgpu::VertexState {
                            module: &m,
                            entry_point: Some("vs"),
                            compilation_options: Default::default(),
                            buffers: &[],
                        },
                        fragment: Some(wgpu::FragmentState {
                            module: &m,
                            entry_point: Some("fs"),
                            compilation_options: Default::default(),
                            targets: &[Some(f.into())],
                        }),
                        primitive: Default::default(),
                        depth_stencil: None,
                        multisample: Default::default(),
                        multiview_mask: None,
                        cache: None,
                    })
            };
            self.blit = Some((
                mk(wgpu::TextureFormat::Rgba8Unorm),
                mk(wgpu::TextureFormat::Rgba16Float),
                bgl,
            ));
        }
        let (p8, p16, bgl) = self.blit.as_ref().unwrap();
        let pipe = if format == wgpu::TextureFormat::Rgba8Unorm {
            p8
        } else {
            p16
        };
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            min_filter: wgpu::FilterMode::Linear,
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        for layer in 0..layers {
            for l in 1..levels {
                let v = |level: u32| {
                    texture.create_view(&wgpu::TextureViewDescriptor {
                        dimension: Some(wgpu::TextureViewDimension::D2),
                        base_mip_level: level,
                        mip_level_count: Some(1),
                        base_array_layer: layer,
                        array_layer_count: Some(1),
                        ..Default::default()
                    })
                };
                let (src, dst) = (v(l - 1), v(l));
                let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&src),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                    ],
                });
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mip"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &dst,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                rp.set_pipeline(pipe);
                rp.set_bind_group(0, &bg, &[]);
                rp.draw(0..3, 0..1);
            }
        }
        self.queue.submit([enc.finish()]);
    }

    fn target(
        &self,
        w: u32,
        h: u32,
        format: wgpu::TextureFormat,
        samples: u32,
        label: &str,
    ) -> Tex {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let mk = |s: u32| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: s,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: if s > 1 {
                    wgpu::TextureUsages::RENDER_ATTACHMENT
                } else {
                    usage
                },
                view_formats: &[],
            })
        };
        let texture = mk(1);
        let view = texture.create_view(&Default::default());
        let ms = (samples > 1).then(|| mk(samples).create_view(&Default::default()));
        Tex {
            texture,
            view,
            ms,
            format,
            size: (w, h),
            cube: false,
        }
    }

    /// Makes every texture of the scene (files through `read`) and every geometry.
    pub fn load(
        &mut self,
        scene: &Scene,
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<(), Error> {
        for t in &scene.textures {
            progress(&t.name);
            let tex = match &t.source {
                TextureSource::File(f) => {
                    let d = read(f).ok_or(format!("missing {f}"))?;
                    let img = image::load(f, &d).map_err(|e| format!("{f}: {e}"))?;
                    Some(self.upload(&[img], false, &t.name))
                }
                TextureSource::Cross(f) => {
                    let d = read(f).ok_or(format!("missing {f}"))?;
                    let img = image::load(f, &d).map_err(|e| format!("{f}: {e}"))?;
                    let faces = image::cross(img).map_err(|e| format!("{f}: {e}"))?;
                    Some(self.upload(&faces, true, &t.name))
                }
                TextureSource::Target(w, h, f, s) => {
                    // bigRender targets take the rendered resolution (0x411ce0).
                    let (w, h) = if t.name.starts_with("bigRender") {
                        self.render_size
                    } else {
                        (*w, *h)
                    };
                    Some(self.target(w, h, texture_format(*f)?, (*s).max(1), &t.name))
                }
            };
            self.textures.push(tex);
        }
        for g in &scene.geometries {
            let buffers = g
                .arrays
                .iter()
                .map(|a| {
                    let b = wgpu::util::DeviceExt::create_buffer_init(
                        &self.device,
                        &wgpu::util::BufferInitDescriptor {
                            label: Some(&a.channel),
                            contents: cast_slice(&a.data),
                            usage: wgpu::BufferUsages::VERTEX,
                        },
                    );
                    (a.channel.clone(), a.components, b)
                })
                .collect();
            let index = wgpu::util::DeviceExt::create_buffer_init(
                &self.device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some(&g.name),
                    contents: cast_slice(&g.indices),
                    usage: wgpu::BufferUsages::INDEX,
                },
            );
            self.meshes.push(Mesh {
                buffers,
                index,
                count: g.indices.len() as u32,
            });
        }
        let mk = |d: &[f32]| {
            wgpu::util::DeviceExt::create_buffer_init(
                &self.device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("bkg"),
                    contents: cast_slice(d),
                    usage: wgpu::BufferUsages::VERTEX,
                },
            )
        };
        let bkg = Mesh {
            buffers: vec![
                ("a2v.objCoord".into(), 3, mk(&BKG_POS)),
                ("a2v.tex".into(), 3, mk(&BKG_TEX)),
            ],
            index: wgpu::util::DeviceExt::create_buffer_init(
                &self.device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("bkg"),
                    contents: cast_slice(&BKG_IDX),
                    usage: wgpu::BufferUsages::INDEX,
                },
            ),
            count: 36,
        };
        self.meshes.push(bkg);
        self.bkg_mesh = self.meshes.len() - 1;
        Ok(())
    }

    /// Remakes the bigRender targets at a new rendered resolution.
    pub fn resize(
        &mut self,
        scene: &Scene,
        window: (u32, u32),
        render: (u32, u32),
    ) -> Result<(), Error> {
        self.window = window;
        if render != self.render_size {
            self.render_size = render;
            for (i, t) in scene.textures.iter().enumerate() {
                if let TextureSource::Target(_, _, f, s) = &t.source
                    && t.name.starts_with("bigRender")
                {
                    self.textures[i] = Some(self.target(
                        render.0,
                        render.1,
                        texture_format(*f)?,
                        (*s).max(1),
                        &t.name,
                    ));
                }
            }
        }
        Ok(())
    }

    fn sampler(&mut self, s: crate::scene::Sampler) -> wgpu::Sampler {
        let key = (
            s.min,
            s.mag,
            s.mip,
            s.wrap[0] | s.wrap[1] << 4 | s.wrap[2] << 8,
            s.compare,
        );
        self.samplers
            .entry(key)
            .or_insert_with(|| {
                let f = |m: u32| {
                    if m == 1 {
                        wgpu::FilterMode::Nearest
                    } else {
                        wgpu::FilterMode::Linear
                    }
                };
                let mip = match s.mip {
                    1 => wgpu::MipmapFilterMode::Nearest,
                    _ => wgpu::MipmapFilterMode::Linear,
                };
                let w = |m: u32| match m {
                    1 => wgpu::AddressMode::Repeat,
                    2 => wgpu::AddressMode::ClampToBorder,
                    3 => wgpu::AddressMode::MirrorRepeat,
                    _ => wgpu::AddressMode::ClampToEdge,
                };
                self.device.create_sampler(&wgpu::SamplerDescriptor {
                    label: None,
                    address_mode_u: w(s.wrap[0]),
                    address_mode_v: w(s.wrap[1]),
                    address_mode_w: w(s.wrap[2]),
                    mag_filter: f(s.mag),
                    min_filter: f(s.min),
                    // A mip filter of 0 is none: one level.
                    mipmap_filter: mip,
                    lod_max_clamp: if s.mip == 0 { 0.0 } else { 32.0 },
                    compare: s.compare.then_some(wgpu::CompareFunction::LessEqual),
                    ..Default::default()
                })
            })
            .clone()
    }

    fn alloc(&mut self, data: &[[f32; 4]]) -> Result<u64, Error> {
        let at = self.uniform_at;
        let size = (data.len().max(1) * 16) as u64;
        if at + size > UNIFORM_SIZE {
            return Err("constant buffer full".into());
        }
        if !data.is_empty() {
            self.queue
                .write_buffer(&self.uniforms, at, cast_slice(data));
        }
        self.uniform_at = (at + size).div_ceil(self.align) * self.align;
        Ok(at)
    }

    /// The pipeline of a draw and the mesh arrays it reads, in vertex buffer slot order.
    fn pipeline(
        &mut self,
        k: PipeKey,
        mesh: usize,
    ) -> Result<(wgpu::RenderPipeline, Vec<usize>), Error> {
        if let Some(p) = self.pipelines.get(&k) {
            return Ok(p.clone());
        }
        let vp = &self.programs[k.vs];
        let fp = &self.programs[k.fs];
        let m = &self.meshes[mesh];
        let mut attrs = Vec::new();
        for (name, &loc) in &vp.inputs {
            if !vp.iface.attributes.contains(&loc) {
                continue;
            }
            let Some((i, (_, comps, _))) = m.buffers.iter().enumerate().find(|(_, b)| &b.0 == name)
            else {
                return Err(format!("geometry has no {name}").into());
            };
            let format = match comps {
                1 => wgpu::VertexFormat::Float32,
                2 => wgpu::VertexFormat::Float32x2,
                3 => wgpu::VertexFormat::Float32x3,
                _ => wgpu::VertexFormat::Float32x4,
            };
            attrs.push((
                i,
                [wgpu::VertexAttribute {
                    format,
                    offset: 0,
                    shader_location: loc,
                }],
                *comps as u64 * 4,
            ));
        }
        for &a in &vp.iface.attributes {
            if !vp.inputs.values().any(|&l| l == a) {
                return Err(format!("attribute {a} has no input").into());
            }
        }
        attrs.sort_by_key(|a| a.0);
        let layouts: Vec<Option<wgpu::VertexBufferLayout>> = attrs
            .iter()
            .map(|(_, a, stride)| {
                Some(wgpu::VertexBufferLayout {
                    array_stride: *stride,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: a,
                })
            })
            .collect();
        let pl = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&vp.layout), Some(&fp.layout)],
                immediate_size: 0,
            });
        let blend = match k.blend {
            1 => Some(wgpu::BlendState::ALPHA_BLENDING),
            _ => None,
        };
        let write = if k.blend == 2 {
            wgpu::ColorWrites::empty()
        } else {
            wgpu::ColorWrites::ALL
        };
        let targets = [k.color.map(|f| wgpu::ColorTargetState {
            format: f,
            blend,
            write_mask: write,
        })];
        let p = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &vp.modules[k.flip as usize],
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    buffers: &layouts,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &fp.modules[0],
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    targets: if k.color.is_some() { &targets } else { &[] },
                }),
                primitive: wgpu::PrimitiveState {
                    topology: if k.lines {
                        wgpu::PrimitiveTopology::LineList
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    // The background is drawn without near/far clipping [I]: its ±1 cube sits
                    // inside the near plane; only its directions matter.
                    unclipped_depth: false,
                    ..Default::default()
                },
                depth_stencil: k.depth_format.map(|f| wgpu::DepthStencilState {
                    format: f,
                    depth_write_enabled: Some(k.depth == 1),
                    depth_compare: Some(if k.depth == 1 {
                        wgpu::CompareFunction::Less
                    } else {
                        wgpu::CompareFunction::Always
                    }),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: k.samples,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: None,
            });
        let slots: Vec<usize> = attrs.iter().map(|a| a.0).collect();
        self.pipelines.insert(k, (p.clone(), slots.clone()));
        Ok((p, slots))
    }

    fn line_mesh(&mut self, geometry: usize, scene: &Scene) -> (wgpu::Buffer, u32) {
        self.line_meshes
            .entry(geometry)
            .or_insert_with(|| {
                let idx = &scene.geometries[geometry].indices;
                let mut l = Vec::with_capacity(idx.len() * 2);
                for t in idx.chunks_exact(3) {
                    l.extend([t[0], t[1], t[1], t[2], t[2], t[0]]);
                }
                let b = wgpu::util::DeviceExt::create_buffer_init(
                    &self.device,
                    &wgpu::util::BufferInitDescriptor {
                        label: Some("lines"),
                        contents: cast_slice(&l),
                        usage: wgpu::BufferUsages::INDEX,
                    },
                );
                (b, l.len() as u32)
            })
            .clone()
    }
}

/// Matrices of a camera for a viewport (`0x439ec0`, `0x41ab80`).
pub fn camera_view(scene: &Scene, cam: usize, vp: (u32, u32)) -> View {
    let c = &scene.cameras[cam];
    let world = c.transform.map_or(Mat4::IDENTITY, |t| scene.world(t));
    let aspect = if c.screen_aspect {
        vp.0 as f32 / vp.1 as f32
    } else {
        c.aspect
    };
    View {
        v: world.inverse(),
        p: Mat4::perspective(c.fov, aspect, c.near, c.far),
        eye: [world.at(0, 3), world.at(1, 3), world.at(2, 3)],
    }
}

/// The window matrix (`0x496710`): x, y, z times ½ plus ½.
fn window_matrix() -> Mat4 {
    Mat4([
        0.5, 0., 0., 0.5, 0., 0.5, 0., 0.5, 0., 0., 0.5, 0.5, 0., 0., 0., 1.,
    ])
}

/// A TransformParam's matrix (`0x429390`).
fn transform_param(map: u32, view: &View, m: Mat4) -> Result<Mat4, Error> {
    let (v, p) = (view.v, view.p);
    let vp = p * v;
    let w = window_matrix();
    Ok(match map {
        0 => v,
        1 => p,
        2 => w,
        3 => w * p,
        4 => vp,
        5 => w * vp,
        6 => v.inverse(),
        7 => m,
        8 => v * m,
        9 => vp * m,
        10 => w * vp * m,
        11 => m.inverse(),
        12 => v * m.inverse(),
        13 => p * m.inverse(),
        14 => vp * m.inverse(),
        15 => m.transpose(),
        16 => v * m.transpose(),
        17 => p * m.transpose(),
        18 => vp * m.transpose(),
        _ => return Err(format!("TransformParam map {map} not supported").into()),
    })
}

/// Everything a draw needs to resolve its parameters.
pub struct Ctx<'a> {
    pub scene: &'a Scene,
    pub view: View,
    /// Matrices of each pass's camera, for parameters naming a pass.
    pub pass_views: &'a HashMap<String, View>,
    pub model: Mat4,
}

impl Renderer {
    /// Resolves the parameter lists into the programs' registers and texture units.
    fn resolve(
        &self,
        prog: usize,
        lists: &[&[Param]],
        ctx: &Ctx,
        regs: &mut Vec<[f32; 4]>,
        units: &mut HashMap<u32, (String, String)>,
    ) -> Result<(), Error> {
        let pr = &self.programs[prog];
        regs.clear();
        regs.resize(pr.iface.constants as usize, [0.0; 4]);
        fn put(pr: &Program, regs: &mut [[f32; 4]], buf: &str, name: &str, rows: &[[f32; 4]]) {
            if let Some(&(first, count)) = pr.consts.get(&(buf.to_owned(), name.to_owned())) {
                for (i, r) in rows.iter().take(count as usize).enumerate() {
                    if let Some(c) = regs.get_mut(first as usize + i) {
                        *c = *r;
                    }
                }
            }
        }
        fn walk(
            rd: &Renderer,
            pr: &Program,
            p: &Param,
            buf: &str,
            ctx: &Ctx,
            regs: &mut [[f32; 4]],
            units: &mut HashMap<u32, (String, String)>,
        ) -> Result<(), Error> {
            match p {
                Param::Buffer { name, members } => {
                    for m in members {
                        walk(rd, pr, m, name, ctx, regs, units)?;
                    }
                }
                Param::Float { name, value } => put(pr, regs, buf, name, &[*value]),
                Param::Transform {
                    name,
                    transform,
                    pass,
                    map,
                } => {
                    let view = match pass {
                        Some(ps) => *ctx.pass_views.get(ps).ok_or(format!("no pass {ps}"))?,
                        None => ctx.view,
                    };
                    let m = transform.map_or(ctx.model, |t| ctx.scene.world(t));
                    let mat = transform_param(*map, &view, m)?;
                    put(
                        pr,
                        regs,
                        buf,
                        name,
                        &[mat.row(0), mat.row(1), mat.row(2), mat.row(3)],
                    );
                }
                Param::Light {
                    name,
                    light,
                    property,
                    space,
                } => {
                    let l = &ctx.scene.lights[*light];
                    let v = match (property, space) {
                        (0, _) => [
                            l.color[0] * l.intensity,
                            l.color[1] * l.intensity,
                            l.color[2] * l.intensity,
                            0.0,
                        ],
                        (1, 1) => {
                            let w = l.transform.map_or(Mat4::IDENTITY, |t| ctx.scene.world(t));
                            let p = w.point(l.position);
                            [p[0], p[1], p[2], 1.0]
                        }
                        _ => {
                            return Err(format!(
                                "LightParam property {property} space {space} not supported"
                            )
                            .into());
                        }
                    };
                    put(pr, regs, buf, name, &[v]);
                }
                Param::Misc { name, param } => {
                    let v = match param {
                        4 => [ctx.view.eye[0], ctx.view.eye[1], ctx.view.eye[2], 1.0],
                        _ => return Err(format!("MiscParam {param} not supported").into()),
                    };
                    put(pr, regs, buf, name, &[v]);
                }
                Param::Texture {
                    name,
                    texture,
                    sampler,
                } => {
                    if let Some(&u) = pr.units.get(name) {
                        units.insert(u, (texture.clone(), sampler.clone()));
                    }
                    let _ = rd;
                }
            }
            Ok(())
        }
        for list in lists {
            for p in *list {
                walk(self, pr, p, "_shapeParams", ctx, regs, units)?;
            }
        }
        Ok(())
    }

    fn bind_group(
        &mut self,
        prog: usize,
        regs: &[[f32; 4]],
        units: &HashMap<u32, (String, String)>,
        scene: &Scene,
    ) -> Result<wgpu::BindGroup, Error> {
        let at = self.alloc(regs)?;
        let size = (regs.len().max(1) * 16) as u64;
        let tex_units: Vec<(u32, Target)> = self.programs[prog].iface.textures.clone();
        let mut views = Vec::new();
        let mut samps = Vec::new();
        for (u, t) in &tex_units {
            let (view, sampler) = match units.get(u) {
                Some((tn, sn)) => {
                    let ti = scene.texture(tn).ok_or(format!("no texture {tn}"))?;
                    let tex = self.textures[ti]
                        .as_ref()
                        .ok_or(format!("texture {tn} not made"))?;
                    let mut s = scene.samplers.get(sn).copied().unwrap_or(SAMPLER_DEFAULT);
                    if *t == Target::Shadow2D {
                        s.compare = true;
                    }
                    (tex.view.clone(), s)
                }
                None => (
                    match t {
                        Target::T2D => self.dummy2d.clone(),
                        Target::Cube => self.dummy_cube.clone(),
                        Target::Shadow2D => self.dummy_depth.clone(),
                    },
                    crate::scene::Sampler {
                        compare: *t == Target::Shadow2D,
                        ..SAMPLER_DEFAULT
                    },
                ),
            };
            views.push(view);
            samps.push(self.sampler(sampler));
        }
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &self.uniforms,
                offset: at,
                size: wgpu::BufferSize::new(size),
            }),
        }];
        for k in 0..tex_units.len() {
            entries.push(wgpu::BindGroupEntry {
                binding: 1 + 2 * k as u32,
                resource: wgpu::BindingResource::TextureView(&views[k]),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 2 + 2 * k as u32,
                resource: wgpu::BindingResource::Sampler(&samps[k]),
            });
        }
        Ok(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.programs[prog].layout,
            entries: &entries,
        }))
    }
}

/// A draw ready to record: pipeline, bind groups, vertex buffers in slot order, indices.
pub struct Prepared {
    pub pipe: wgpu::RenderPipeline,
    pub groups: Vec<wgpu::BindGroup>,
    pub vertex: Vec<wgpu::Buffer>,
    pub index: wgpu::Buffer,
    pub count: u32,
}

fn record(rp: &mut wgpu::RenderPass, d: &Prepared) {
    rp.set_pipeline(&d.pipe);
    for (i, g) in d.groups.iter().enumerate() {
        rp.set_bind_group(i as u32, g, &[]);
    }
    for (i, b) in d.vertex.iter().enumerate() {
        rp.set_vertex_buffer(i as u32, b.slice(..));
    }
    rp.set_index_buffer(d.index.slice(..), wgpu::IndexFormat::Uint32);
    rp.draw_indexed(0..d.count, 0, 0..1);
}

/// Program indices of the scene's shaders, by name.
pub type ProgramMap = HashMap<String, usize>;

fn blend_kind(name: &str) -> Result<u8, Error> {
    Ok(match name {
        "_BlendDefault" | "" => 0,
        "_BlendAlpha" => 1,
        "_BlendNoColor" => 2,
        n => return Err(format!("blend {n} not supported").into()),
    })
}

fn depth_kind(name: &str) -> Result<u8, Error> {
    Ok(match name {
        "_DepthDefault" | "" => 1,
        "_DepthNoTest" => 0,
        n => return Err(format!("depth {n} not supported").into()),
    })
}

impl Renderer {
    /// Draws every active pass; `window` is the frame's surface view, `ui` draws the menus at
    /// the end of the window pass.
    pub fn frame(
        &mut self,
        scene: &Scene,
        progs: &ProgramMap,
        window: &wgpu::TextureView,
        ui: &mut dyn FnMut(&mut Renderer) -> Result<Vec<Prepared>, Error>,
    ) -> Result<(), Error> {
        self.uniform_at = 0;
        self.quad_at = 0;
        // Each pass's viewport and camera matrices.
        let mut sizes = Vec::new();
        let mut views = HashMap::new();
        for p in &scene.passes {
            let first = if !p.depth.is_empty() {
                Some(&p.depth)
            } else {
                p.color.first()
            };
            let size = match first {
                Some(t) => {
                    self.textures[scene.texture(t).ok_or(format!("no target {t}"))?]
                        .as_ref()
                        .ok_or("target not made")?
                        .size
                }
                None => self.window,
            };
            sizes.push(size);
            let cam = scene
                .camera(&p.camera)
                .ok_or(format!("no camera {}", p.camera))?;
            views.insert(p.name.clone(), camera_view(scene, cam, size));
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        for (pi, p) in scene.passes.iter().enumerate() {
            if !p.active {
                continue;
            }
            let view = views[&p.name];
            let to_window = p.color.is_empty() && p.depth.is_empty();
            let flip = !to_window;
            let color_tex = p.color.first().map(|c| scene.texture(c).unwrap());
            let depth_tex = (!p.depth.is_empty()).then(|| scene.texture(&p.depth).unwrap());
            let color_format = if to_window {
                Some(WINDOW)
            } else {
                color_tex.map(|c| self.textures[c].as_ref().unwrap().format)
            };
            let depth_format = depth_tex.map(|d| self.textures[d].as_ref().unwrap().format);
            let samples = color_tex.or(depth_tex).map_or(1, |t| {
                if self.textures[t].as_ref().unwrap().ms.is_some() {
                    4
                } else {
                    1
                }
            });
            // Collect the draws first: backgrounds, then shapes.
            let mut draws = Vec::new();
            let mut items: Vec<(Option<usize>, usize)> = Vec::new(); // (shape, background)
            if p.backgrounds {
                for b in 0..scene.backgrounds.len() {
                    items.push((None, b));
                }
            }
            fn collect(n: &ShapeNode, out: &mut Vec<(Option<usize>, usize)>) {
                match n {
                    ShapeNode::Shape(i) => out.push((Some(*i), 0)),
                    ShapeNode::Group(_, kids) => {
                        for k in kids {
                            collect(k, out);
                        }
                    }
                }
            }
            for s in &p.shapes {
                collect(
                    scene.groups.get(s).ok_or(format!("no shape {s}"))?,
                    &mut items,
                );
            }
            let mut regs = Vec::new();
            for (shape, bkg) in items {
                let (settings, geometry, model, vlist, flist): (
                    &str,
                    usize,
                    Mat4,
                    &[Param],
                    &[Param],
                ) = match shape {
                    Some(si) => {
                        let s = &scene.shapes[si];
                        let g = scene
                            .geometry(&s.geometry)
                            .ok_or(format!("no geometry {}", s.geometry))?;
                        (
                            &s.settings,
                            g,
                            s.transform.map_or(Mat4::IDENTITY, |t| scene.world(t)),
                            &s.vparams,
                            &s.fparams,
                        )
                    }
                    None => {
                        let b = &scene.backgrounds[bkg];
                        (
                            &b.settings,
                            usize::MAX,
                            Mat4::IDENTITY,
                            &b.vparams,
                            &b.fparams,
                        )
                    }
                };
                let st = &scene.settings[scene
                    .settings_index(settings)
                    .ok_or(format!("no render settings {settings}"))?];
                let vs = *progs.get(&st.vs).ok_or(format!("no program {}", st.vs))?;
                let fs = *progs.get(&st.fs).ok_or(format!("no program {}", st.fs))?;
                let ctx = Ctx {
                    scene,
                    view,
                    pass_views: &views,
                    model,
                };
                let vprog = scene.program(&st.vs).unwrap();
                let fprog = scene.program(&st.fs).unwrap();
                let mut units = HashMap::new();
                self.resolve(
                    vs,
                    &[&scene.programs[vprog].params, vlist],
                    &ctx,
                    &mut regs,
                    &mut units,
                )?;
                let vg = self.bind_group(vs, &regs, &units, scene)?;
                units.clear();
                self.resolve(
                    fs,
                    &[&scene.programs[fprog].params, flist],
                    &ctx,
                    &mut regs,
                    &mut units,
                )?;
                let fg = self.bind_group(fs, &regs, &units, scene)?;
                let mesh = if geometry == usize::MAX {
                    self.bkg_mesh
                } else {
                    geometry
                };
                let lines = self.wireframe && p.name == "highResPass" && geometry != usize::MAX;
                let key = PipeKey {
                    vs,
                    fs,
                    geometry: mesh,
                    blend: blend_kind(&st.blend)?,
                    depth: if lines { 0 } else { depth_kind(&st.depth)? },
                    color: color_format,
                    depth_format,
                    samples,
                    flip,
                    lines,
                };
                let (pipe, slots) = self.pipeline(key, mesh)?;
                let m = &self.meshes[mesh];
                let vertex = slots.iter().map(|&i| m.buffers[i].2.clone()).collect();
                let (index, count) = if lines {
                    self.line_mesh(geometry, scene)
                } else {
                    (m.index.clone(), m.count)
                };
                draws.push(Prepared {
                    pipe,
                    groups: vec![vg, fg],
                    vertex,
                    index,
                    count,
                });
            }
            if to_window {
                draws.extend(ui(self)?);
            }
            let ct = color_tex.map(|c| self.textures[c].as_ref().unwrap());
            let dt = depth_tex.map(|d| self.textures[d].as_ref().unwrap());
            let cc = p.clear_color.map(|c| wgpu::Color {
                r: c[0] as f64,
                g: c[1] as f64,
                b: c[2] as f64,
                a: c[3] as f64,
            });
            let color_att = if to_window {
                Some(wgpu::RenderPassColorAttachment {
                    view: window,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: cc.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    },
                })
            } else {
                ct.map(|t| wgpu::RenderPassColorAttachment {
                    view: t.ms.as_ref().unwrap_or(&t.view),
                    depth_slice: None,
                    resolve_target: t.ms.as_ref().map(|_| &t.view),
                    ops: wgpu::Operations {
                        load: cc.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    },
                })
            };
            let depth_att = dt.map(|t| wgpu::RenderPassDepthStencilAttachment {
                view: t.ms.as_ref().unwrap_or(&t.view),
                depth_ops: Some(wgpu::Operations {
                    load: p
                        .clear_depth
                        .map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            });
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(&p.name),
                color_attachments: &color_att.into_iter().map(Some).collect::<Vec<_>>(),
                depth_stencil_attachment: depth_att,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            for d in &draws {
                record(&mut rp, d);
            }

            drop(rp);
            let _ = pi;
        }
        self.queue.submit([enc.finish()]);
        Ok(())
    }
}

impl Renderer {
    /// A menu quad: clip rectangle [x0, y0, x1, y1], texture, and the colour for
    /// `_tex_mod_color` (none for `_texture`), alpha blended to the window.
    pub fn quad(
        &mut self,
        vs: usize,
        fs: usize,
        r: [f32; 4],
        tex: usize,
        color: Option<[f32; 4]>,
    ) -> Result<Prepared, Error> {
        let key = PipeKey {
            vs,
            fs,
            geometry: usize::MAX,
            blend: 1,
            depth: 0,
            color: Some(WINDOW),
            depth_format: None,
            samples: 1,
            flip: false,
            lines: false,
        };
        if !self.pipelines.contains_key(&key) {
            let vp = &self.programs[vs];
            let fp = &self.programs[fs];
            let pl = self
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&vp.layout), Some(&fp.layout)],
                    immediate_size: 0,
                });
            let a0 = [wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            }];
            let a1 = [wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 1,
            }];
            let layouts = [
                Some(wgpu::VertexBufferLayout {
                    array_stride: 12,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &a0,
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: 8,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &a1,
                }),
            ];
            let p = self
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("menu"),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &vp.modules[0],
                        entry_point: Some("main"),
                        compilation_options: Default::default(),
                        buffers: &layouts,
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &fp.modules[0],
                        entry_point: Some("main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: WINDOW,
                            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                });
            self.pipelines.insert(key, (p, vec![]));
        }
        let pipe = self.pipelines[&key].0.clone();
        // The immediate quad (z 1 as the viewer's 0x41a0c0 has it is outside GL's [-1, 1]
        // only at the far plane; the menus draw without depth).
        let pos: [f32; 12] = [
            r[0], r[1], 0.0, r[2], r[1], 0.0, r[2], r[3], 0.0, r[0], r[3], 0.0,
        ];
        if self.quad_at == self.quads.len() {
            self.quads.push(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("menu"),
                size: std::mem::size_of_val(&pos) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let corners = self.quads[self.quad_at].clone();
        self.quad_at += 1;
        self.queue.write_buffer(&corners, 0, cast_slice(&pos));
        let vertex = vec![corners, self.quad_uv.clone()];
        let index = self.quad_index.clone();
        let vregs = vec![[0.0f32; 4]; self.programs[vs].iface.constants as usize];
        let vg = self.bind_group_tex(vs, &vregs, None)?;
        let mut fregs = vec![[0.0f32; 4]; self.programs[fs].iface.constants as usize];
        if let (Some(c), Some(&(first, _))) = (
            color,
            self.programs[fs]
                .consts
                .get(&("MyCB".to_owned(), "color".to_owned())),
        ) {
            fregs[first as usize] = c;
        }
        let fg = self.bind_group_tex(fs, &fregs, Some(tex))?;
        Ok(Prepared {
            pipe,
            groups: vec![vg, fg],
            vertex,
            index,
            count: 6,
        })
    }

    fn bind_group_tex(
        &mut self,
        prog: usize,
        regs: &[[f32; 4]],
        tex: Option<usize>,
    ) -> Result<wgpu::BindGroup, Error> {
        let at = self.alloc(regs)?;
        let size = (regs.len().max(1) * 16) as u64;
        let n = self.programs[prog].iface.textures.len();
        let mut views = Vec::new();
        for _ in 0..n {
            views.push(match tex.and_then(|t| self.textures[t].as_ref()) {
                Some(t) => t.view.clone(),
                None => self.dummy2d.clone(),
            });
        }
        let samp = self.sampler(SAMPLER_DEFAULT);
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &self.uniforms,
                offset: at,
                size: wgpu::BufferSize::new(size),
            }),
        }];
        for (k, v) in views.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry {
                binding: 1 + 2 * k as u32,
                resource: wgpu::BindingResource::TextureView(v),
            });
            entries.push(wgpu::BindGroupEntry {
                binding: 2 + 2 * k as u32,
                resource: wgpu::BindingResource::Sampler(&samp),
            });
        }
        Ok(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.programs[prog].layout,
            entries: &entries,
        }))
    }
}
