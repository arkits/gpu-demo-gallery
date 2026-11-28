//! Plays the renderer's record on wgpu: D3D5 transformed-and-lit triangles
//! with MODULATE texturing, blend factors, z, culling, flat/Gouraud shading
//! and table or vertex fog. The picture is 4:3 inside the target, as the
//! demo's 640x480 screen.

use std::collections::HashMap;

use crate::Error;
use crate::image::Textures;
use crate::render::{Cmd, Fog, State, TlVert};

pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The renderer's screen (the original's 640x480 mode).
pub const SCREEN: (f32, f32) = (640.0, 480.0);

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    pub async fn from_adapter(adapter: &wgpu::Adapter) -> Result<Self, Error> {
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("demo"),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await?;
        Ok(Self { device, queue })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn headless() -> Result<Self, Error> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
        pollster::block_on(Self::from_adapter(&adapter))
    }

    pub fn target(&self, (w, h): (u32, u32), format: wgpu::TextureFormat, _samples: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent(w, h),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// Texel rows of a texture, tightly packed. Native only: it waits.
    pub fn read(&self, t: &wgpu::Texture) -> Vec<u8> {
        let (w, h) = (t.width(), t.height());
        let padded = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(h) },
            },
            t.size(),
        );
        self.queue.submit([enc.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.expect("map readback"));
        self.device.poll(wgpu::PollType::wait_indefinitely()).expect("poll device");
        let data = buffer.slice(..).get_mapped_range().expect("mapped range");
        data.chunks(padded as usize).flat_map(|r| r[..w as usize * 4].to_vec()).collect()
    }
}

fn extent(w: u32, h: u32) -> wgpu::Extent3d {
    wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uni {
    /// Viewport size, fog mode (0 none, 1 EXP table, 2 vertex), density.
    view: [f32; 4],
    fog: [f32; 4],
    _pad: [f32; 56],
}

struct GpuTex {
    view: wgpu::TextureView,
    w: u32,
    h: u32,
    levels: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PipeKey {
    src: u32,
    dst: u32,
    zwrite: bool,
    cull: bool,
    flat: bool,
}

pub struct Device {
    format: wgpu::TextureFormat,
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    bgl: wgpu::BindGroupLayout,
    pipes: HashMap<PipeKey, wgpu::RenderPipeline>,
    samplers: HashMap<(u32, u32), wgpu::Sampler>,
    textures: Vec<Option<GpuTex>>,
    white: GpuTex,
    depth: Option<(wgpu::Texture, (u32, u32))>,
    /// The picture, kept between frames: the original clears only depth in
    /// parts of the demo, so what it does not draw keeps older pixels.
    pic: Option<(wgpu::Texture, (u32, u32))>,
    blit: Option<wgpu::RenderPipeline>,
    size: (u32, u32),
    cmds: Vec<Cmd>,
}

impl Device {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let d = &gpu.device;
        let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/tl.wgsl").into()),
        });
        let bgl = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let white = make_tex(gpu, 1, 1, &[vec![255u8; 4]]);
        Device {
            format,
            shader,
            layout,
            bgl,
            pipes: HashMap::new(),
            samplers: HashMap::new(),
            textures: vec![],
            white,
            depth: None,
            pic: None,
            blit: None,
            size: (1, 1),
            cmds: vec![],
        }
    }

    pub fn begin(&mut self, size: (u32, u32)) {
        self.size = size;
        self.cmds.clear();
    }

    pub fn push(&mut self, cmds: Vec<Cmd>) {
        self.cmds.extend(cmds);
    }

    /// The 4:3 picture inside the target.
    pub fn viewport(&self) -> (f32, f32, f32, f32) {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        if w * 3.0 > h * 4.0 {
            let vw = (h * 4.0 / 3.0).round();
            (((w - vw) / 2.0).floor(), 0.0, vw, h)
        } else {
            let vh = (w * 3.0 / 4.0).round();
            (0.0, ((h - vh) / 2.0).floor(), w, vh)
        }
    }

    fn sync_textures(&mut self, gpu: &Gpu, tex: &mut Textures) {
        if self.textures.len() < tex.list.len() {
            self.textures.resize_with(tex.list.len(), || None);
        }
        for (i, t) in tex.list.iter_mut().enumerate() {
            if !t.dirty {
                continue;
            }
            t.dirty = false;
            if t.levels.is_empty() {
                continue;
            }
            let fits = self.textures[i].as_ref().is_some_and(|g| g.w == t.w && g.h == t.h && g.levels == t.levels.len() as u32);
            if fits {
                let g = self.textures[i].as_ref().expect("texture");
                write_levels(gpu, g, &t.levels);
            } else {
                self.textures[i] = Some(make_tex(gpu, t.w, t.h, &t.levels));
            }
        }
    }

    fn pipe(&mut self, gpu: &Gpu, k: PipeKey) -> &wgpu::RenderPipeline {
        let (shader, layout, format) = (&self.shader, &self.layout, self.format);
        self.pipes.entry(k).or_insert_with(|| {
            let blend = if k.src == 2 && k.dst == 1 {
                None
            } else {
                let c = wgpu::BlendComponent {
                    src_factor: factor(k.src),
                    dst_factor: factor(k.dst),
                    operation: wgpu::BlendOperation::Add,
                };
                Some(wgpu::BlendState { color: c, alpha: c })
            };
            let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Unorm8x4, 2 => Unorm8x4, 3 => Float32x2];
            gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("tl"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some(if k.flat { "vs_flat" } else { "vs" }),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<TlVert>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attrs,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(if k.flat { "fs_flat" } else { "fs" }),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    // WebGPU judges winding in framebuffer space (y down), as D3D does.
                    front_face: wgpu::FrontFace::Cw,
                    cull_mode: if k.cull { Some(wgpu::Face::Back) } else { None },
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(k.zwrite),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        })
    }

    fn sampler(&mut self, gpu: &Gpu, mag: u32, min: u32) -> wgpu::Sampler {
        self.samplers
            .entry((mag, min))
            .or_insert_with(|| {
                let f = |lin: bool| if lin { wgpu::FilterMode::Linear } else { wgpu::FilterMode::Nearest };
                // D3DFILTER: 1 NEAREST, 2 LINEAR, 3 MIPNEAREST, 4 MIPLINEAR,
                // 5 LINEARMIPNEAREST, 6 LINEARMIPLINEAR.
                let (minf, mip, has_mip) = match min {
                    1 => (false, false, false),
                    2 => (true, false, false),
                    3 => (false, false, true),
                    4 => (true, false, true),
                    5 => (false, true, true),
                    _ => (true, true, true),
                };
                gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                    address_mode_u: wgpu::AddressMode::Repeat,
                    address_mode_v: wgpu::AddressMode::Repeat,
                    mag_filter: f(mag == 2),
                    min_filter: f(minf),
                    mipmap_filter: if mip { wgpu::MipmapFilterMode::Linear } else { wgpu::MipmapFilterMode::Nearest },
                    lod_max_clamp: if has_mip { 32.0 } else { 0.0 },
                    ..Default::default()
                })
            })
            .clone()
    }

    pub fn finish(&mut self, gpu: &Gpu, tex: &mut Textures, enc: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        self.sync_textures(gpu, tex);
        let (vx, vy, vw, vh) = self.viewport();
        let size = (vw.max(1.0) as u32, vh.max(1.0) as u32);
        if self.depth.as_ref().is_none_or(|(_, s)| *s != size) {
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("depth"),
                size: extent(size.0, size.1),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            self.depth = Some((t, size));
        }
        let fresh = self.pic.as_ref().is_none_or(|(_, s)| *s != size);
        if fresh {
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("picture"),
                size: extent(size.0, size.1),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            self.pic = Some((t, size));
        }
        let pic_view = self.pic.as_ref().expect("picture").0.create_view(&Default::default());
        let depth_view = self.depth.as_ref().expect("depth").0.create_view(&Default::default());
        let cmds = std::mem::take(&mut self.cmds);
        // Uniforms and vertices for every draw.
        let mut unis: Vec<Uni> = vec![];
        let mut verts: Vec<TlVert> = vec![];
        struct Draw {
            key: PipeKey,
            tex: Option<usize>,
            mag: u32,
            min: u32,
            uni: u32,
            first: u32,
            count: u32,
        }
        enum Op {
            /// Uniform offset (colour in `fog`), colour too.
            Clear(u32, bool),
            Draw(Draw),
        }
        let mut ops = vec![];
        for c in &cmds {
            match c {
                Cmd::Clear { rgb, target } => {
                    unis.push(Uni { view: [vw, vh, 0.0, 0.0], fog: [rgb[0], rgb[1], rgb[2], 1.0], _pad: [0.0; 56] });
                    ops.push(Op::Clear((unis.len() - 1) as u32 * 256, *target));
                }
                Cmd::Upload(_) => {}
                Cmd::Tris { state, fog, verts: v } => {
                    // Vertices are in the 640x480 screen the renderer scaled them to.
                    let u = uni(state, fog, (SCREEN.0, SCREEN.1));
                    unis.push(u);
                    let first = verts.len() as u32;
                    verts.extend_from_slice(v);
                    ops.push(Op::Draw(Draw {
                        key: key(state),
                        tex: state.tex,
                        mag: state.mag,
                        min: state.min,
                        uni: (unis.len() - 1) as u32 * 256,
                        first,
                        count: v.len() as u32,
                    }));
                }
            }
        }
        if unis.is_empty() {
            unis.push(Uni { view: [vw, vh, 0.0, 0.0], fog: [0.0; 4], _pad: [0.0; 56] });
        }
        let ubuf = make_buffer(gpu, bytemuck::cast_slice(&unis), wgpu::BufferUsages::UNIFORM);
        let vbuf = make_buffer(gpu, if verts.is_empty() { &[0u8; 32] } else { bytemuck::cast_slice(&verts) }, wgpu::BufferUsages::VERTEX);
        // Bind groups per (texture, sampler).
        let mut groups: HashMap<(Option<usize>, u32, u32), wgpu::BindGroup> = HashMap::new();
        for op in &ops {
            if let Op::Draw(d) = op {
                let k = (d.tex, d.mag, d.min);
                if groups.contains_key(&k) {
                    continue;
                }
                let s = self.sampler(gpu, d.mag, d.min);
                let tv = d.tex.and_then(|t| self.textures.get(t).and_then(|g| g.as_ref())).map_or(&self.white.view, |g| &g.view);
                let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &ubuf,
                                offset: 0,
                                size: wgpu::BufferSize::new(256),
                            }),
                        },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(tv) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&s) },
                    ],
                });
                groups.insert(k, bg);
            }
        }
        for op in &ops {
            if let Op::Draw(d) = op {
                self.pipe(gpu, d.key);
            }
        }
        let clear_pipes = [self.clear_pipe(gpu, true), self.clear_pipe(gpu, false)];
        let s1 = self.sampler(gpu, 1, 1);
        let white_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &ubuf, offset: 0, size: wgpu::BufferSize::new(256) }),
                },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&self.white.view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&s1) },
            ],
        });
        let load = if fresh { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tl"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &pic_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(0.0, 0.0, size.0 as f32, size.1 as f32, 0.0, 1.0);
        pass.set_vertex_buffer(0, vbuf.slice(..));
        for op in &ops {
            match op {
                Op::Clear(i, target) => {
                    pass.set_pipeline(&clear_pipes[if *target { 0 } else { 1 }]);
                    pass.set_bind_group(0, &white_bg, &[*i]);
                    pass.draw(0..3, 0..1);
                }
                Op::Draw(d) => {
                    let p = self.pipes.get(&d.key).expect("pipeline");
                    pass.set_pipeline(p);
                    pass.set_bind_group(0, &groups[&(d.tex, d.mag, d.min)], &[d.uni]);
                    pass.draw(d.first..d.first + d.count, 0..1);
                }
            }
        }
        drop(pass);
        // The picture onto the target; the area outside it is black.
        if self.blit.is_none() {
            self.blit = Some(gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("blit"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState { module: &self.shader, entry_point: Some("vs_blit"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &self.shader,
                    entry_point: Some("fs_blit"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: self.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            }));
        }
        let pic_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &ubuf, offset: 0, size: wgpu::BufferSize::new(256) }),
                },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&pic_view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&s1) },
            ],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("blit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
        pass.set_pipeline(self.blit.as_ref().expect("blit"));
        pass.set_bind_group(0, &pic_bg, &[0]);
        pass.draw(0..3, 0..1);
    }

    fn clear_pipe(&mut self, gpu: &Gpu, color: bool) -> wgpu::RenderPipeline {
        gpu.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("clear"),
            layout: Some(&self.layout),
            vertex: wgpu::VertexState {
                module: &self.shader,
                entry_point: Some("vs_clear"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &self.shader,
                entry_point: Some("fs_clear"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: self.format,
                    blend: None,
                    write_mask: if color { wgpu::ColorWrites::ALL } else { wgpu::ColorWrites::empty() },
                })],
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        })
    }
}

fn key(s: &State) -> PipeKey {
    PipeKey { src: s.src, dst: s.dst, zwrite: s.zwrite, cull: s.cull == 3, flat: s.shade == 1 }
}

fn uni(s: &State, f: &Fog, (vw, vh): (f32, f32)) -> Uni {
    let mode = match s.fog {
        1 => 1.0,
        2 => 2.0,
        _ => 0.0,
    };
    Uni { view: [vw, vh, mode, f.density], fog: [f.color[0], f.color[1], f.color[2], 0.0], _pad: [0.0; 56] }
}

fn factor(b: u32) -> wgpu::BlendFactor {
    use wgpu::BlendFactor as F;
    match b {
        1 => F::Zero,
        2 => F::One,
        3 => F::Src,
        4 => F::OneMinusSrc,
        5 => F::SrcAlpha,
        6 => F::OneMinusSrcAlpha,
        // A 16-bit screen has no alpha: it reads as one.
        7 => F::One,
        8 => F::Zero,
        9 => F::Dst,
        10 => F::OneMinusDst,
        _ => F::One,
    }
}

fn make_buffer(gpu: &Gpu, data: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: data.len().next_multiple_of(4) as u64,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&b, 0, data);
    b
}

fn make_tex(gpu: &Gpu, w: u32, h: u32, levels: &[Vec<u8>]) -> GpuTex {
    let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: extent(w, h),
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let g = GpuTex { view: t.create_view(&Default::default()), w, h, levels: levels.len() as u32 };
    write_tex(gpu, &t, levels);
    g
}

fn write_levels(gpu: &Gpu, g: &GpuTex, levels: &[Vec<u8>]) {
    let t = g.view.texture();
    write_tex(gpu, t, levels);
}

fn write_tex(gpu: &Gpu, t: &wgpu::Texture, levels: &[Vec<u8>]) {
    let (mut w, mut h) = (t.width(), t.height());
    for (i, l) in levels.iter().enumerate() {
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: t, mip_level: i as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            l,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            extent(w, h),
        );
        w = (w / 2).max(1);
        h = (h / 2).max(1);
    }
}
