//! GPU side: the translated OptiX programs as compute pipelines and the RTRenderAreaGLHDR post
//! chain (0x426750): launch -> deposition (running average) -> bloom X -> tone map
//! (-> FXAA when the Whitted entry point rendered, 0x424f30 / 0x4254d0).


use crate::Error;
use crate::model::GpuModel;
use crate::ptx;
use crate::shader;

pub const ACCUM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
pub const LDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entry {
    /// Entry point 0: path tracing ("photorealistic", HQ at rest).
    MonteCarlo,
    /// Entry point 1: recursive ray tracing with sun light (interactive).
    Whitted,
}

/// The OptiX context variables (`ptx::CTX`).
#[derive(Clone)]
pub struct Context(pub Vec<u32>);

impl Default for Context {
    fn default() -> Self {
        let n: usize = ptx::CTX.iter().map(|(_, w)| w).sum();
        Context(vec![0; n.max(64)])
    }
}

impl Context {
    pub fn set_f(&mut self, name: &str, v: &[f32]) {
        let o = ptx::slot(ptx::CTX, name).unwrap_or_else(|| panic!("context {name}"));
        for (k, x) in v.iter().enumerate() {
            self.0[o + k] = x.to_bits();
        }
    }
    pub fn set_u(&mut self, name: &str, v: u32) {
        let o = ptx::slot(ptx::CTX, name).unwrap_or_else(|| panic!("context {name}"));
        self.0[o] = v;
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable, Default)]
pub struct PostParams {
    pub exposure: f32,
    pub bloom: f32,
    pub vignetting: f32,
    pub inv_gamma: f32,
    pub tonemap: u32,
    pub iteration: f32,
    pub src_w: u32,
    pub src_h: u32,
    pub dst_w: u32,
    pub dst_h: u32,
    pub flip: u32,
    pub pad: u32,
}

pub struct Scene {
    buffers: Vec<wgpu::Buffer>,
    pub radius: f32,
    pub lo: [f32; 3],
    pub hi: [f32; 3],
}

pub struct Tracer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    mc: wgpu::ComputePipeline,
    wh: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    ctx: wgpu::Buffer,
    matp: wgpu::Buffer,
    consts: wgpu::Buffer,
    deposit: wgpu::Buffer,
    deposit_size: (u32, u32),
    scene: Option<Scene>,
    group: Option<wgpu::BindGroup>,
    // post
    post_layout: wgpu::BindGroupLayout,
    p_deposit: wgpu::RenderPipeline,
    p_bloom: wgpu::RenderPipeline,
    p_tonemap_ldr: wgpu::RenderPipeline,
    p_tonemap_out: wgpu::RenderPipeline,
    p_fxaa_out: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    accum: [wgpu::Texture; 2],
    blur: wgpu::Texture,
    ldr: wgpu::Texture,
    ping: usize,
    pub out_format: wgpu::TextureFormat,
    dummy: wgpu::Texture,
    /// One uniform buffer per post pass, reused every frame (see `uniform`).
    uniforms: std::cell::RefCell<(Vec<wgpu::Buffer>, usize)>,
    /// Point sampler of the post passes.
    nearest: wgpu::Sampler,
    /// FXAA layout and pipeline, built on first use.
    fxaa: std::cell::OnceCell<(wgpu::BindGroupLayout, wgpu::RenderPipeline)>,
    /// Post bind groups by (FXAA?, uniform slot, texture a, texture b). Safari frees
    /// WebGPU objects only on garbage collection, and a new bind group per pass per frame
    /// ran it out ("createBindGroup: Unable to make bind group" on iPad after ~17 s).
    /// Cleared whenever the deposit buffer or a target texture is replaced.
    groups: std::cell::RefCell<
        std::collections::HashMap<(bool, usize, wgpu::Texture, wgpu::Texture), wgpu::BindGroup>,
    >,
}

/// A storage buffer filled through the queue. Chrome refuses large buffers mapped at
/// creation where shared memory is short ("createBuffer failed, size (25276128) is too
/// large for the implementation when mappedAtCreation == true", ChromeOS); the BVH
/// nodes alone are ~25 MB.
fn storage(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, data: &[u8]) -> wgpu::Buffer {
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (data.len().max(16) as u64).div_ceil(4) * 4,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    if !data.is_empty() {
        queue.write_buffer(&buf, 0, data);
    }
    buf
}

fn target(device: &wgpu::Device, w: u32, h: u32, format: wgpu::TextureFormat) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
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
}

impl Tracer {
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        src: &shader::Sources,
        out_format: wgpu::TextureFormat,
    ) -> Result<Tracer, Error> {
        let wgsl = shader::build(src)?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("trace"),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
        let ro = |b: u32| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let mut entries: Vec<_> = (0..9).map(ro).collect();
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 9,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("trace"),
            entries: &entries,
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let compute = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let mc = compute("main_montecarlo");
        let wh = compute("main_whitted");
        let (_, consts_words) = src.constants();
        let consts = storage(&device, &queue, "consts", bytemuck::cast_slice(&consts_words));
        let ctx = storage(&device, &queue, "ctx", bytemuck::cast_slice(&Context::default().0));
        let matp = storage(&device, &queue, "matp", &[0u8; 256]);
        let deposit = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("deposit"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });

        // Post.
        let post = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/post.wgsl").into()),
        });
        let tex_entry = |b: u32, filterable: bool| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(2, false),
                tex_entry(3, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
            ],
        });
        let ppl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&post_layout)],
            immediate_size: 0,
        });
        let pipe = |fs: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&ppl),
                vertex: wgpu::VertexState {
                    module: &post,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &post,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let p_deposit = pipe("deposit", ACCUM);
        let p_bloom = pipe("bloom_x", ACCUM);
        let p_tonemap_ldr = pipe("tonemap", LDR);
        let p_tonemap_out = pipe("tonemap", out_format);
        let p_fxaa_out = pipe("fxaa", out_format);
        // FXAA samples the RGBA8 image with GL_LINEAR, which a non-filtering sampler cannot do;
        // the FXAA pass gets its own layout with a filtering sampler (`fxaa_pass`).
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let nearest = device.create_sampler(&wgpu::SamplerDescriptor::default());
        let accum = [target(&device, 1, 1, ACCUM), target(&device, 1, 1, ACCUM)];
        let blur = target(&device, 1, 1, ACCUM);
        let ldr = target(&device, 1, 1, LDR);
        let dummy = target(&device, 1, 1, ACCUM);
        Ok(Tracer {
            device,
            queue,
            mc,
            wh,
            layout,
            ctx,
            matp,
            consts,
            deposit,
            deposit_size: (0, 0),
            scene: None,
            group: None,
            post_layout,
            p_deposit,
            p_bloom,
            p_tonemap_ldr,
            p_tonemap_out,
            p_fxaa_out,
            sampler,
            accum,
            blur,
            ldr,
            ping: 0,
            out_format,
            dummy,
            uniforms: Default::default(),
            nearest,
            fxaa: Default::default(),
            groups: Default::default(),
        })
    }

    /// Call after each submit: the next frame reuses the same uniform buffers.
    pub fn submitted(&self) {
        self.uniforms.borrow_mut().1 = 0;
    }

    /// The next free uniform buffer of this frame, holding `p`. Buffers are made once
    /// and rewritten with `write_buffer`; a new mapped-at-creation buffer per pass
    /// failed on iOS Safari ("Length out of range of buffer" from getMappedRange), and
    /// on the web wgpu never frees a dropped buffer. Writes land before the submit
    /// that follows, so each pass of a frame needs its own buffer.
    fn uniform(&self, p: &PostParams) -> (usize, wgpu::Buffer) {
        let mut u = self.uniforms.borrow_mut();
        let (pool, next) = &mut *u;
        if *next == pool.len() {
            pool.push(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("post"),
                size: std::mem::size_of::<PostParams>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let slot = *next;
        let buf = pool[slot].clone();
        *next += 1;
        self.queue.write_buffer(&buf, 0, bytemuck::bytes_of(p));
        (slot, buf)
    }

    /// Upload environment + vehicle as one structure (root -> [environment, vehicle]), writing
    /// each model's arrays straight into the shared buffers.
    pub fn set_scene(&mut self, env: &GpuModel, veh: &GpuModel) {
        let d = &self.device;
        let q = &self.queue;
        let two = |label: &str, a: &[u8], b: &[u8]| -> wgpu::Buffer {
            let size = ((a.len() + b.len()).max(16) as u64).div_ceil(4) * 4;
            let buf = d.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            if !a.is_empty() {
                q.write_buffer(&buf, 0, a);
            }
            if !b.is_empty() {
                q.write_buffer(&buf, a.len() as u64, b);
            }
            buf
        };
        let nodes = crate::bvh::join(&env.nodes, &veh.nodes, env.tris.len() as u32);
        let ev = (env.pos.len() / 3) as u32;
        let em = env.materials.len() as u32;
        let vtris: Vec<[u32; 4]> = veh
            .tris
            .iter()
            .map(|t| [t[0] + ev, t[1] + ev, t[2] + ev, t[3] + em])
            .collect();
        let mut texinfo: Vec<[u32; 4]> = Vec::new();
        let mut words = 0u32;
        for t in env.textures.iter().chain(veh.textures.iter()) {
            texinfo.push([
                words,
                t.width,
                t.height,
                (t.wrap[0] != 0) as u32 | (((t.wrap[1] != 0) as u32) << 1),
            ]);
            words += t.width * t.height;
        }
        let texels = d.create_buffer(&wgpu::BufferDescriptor {
            label: Some("texels"),
            size: (words as u64 * 4).max(16),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for (t, info) in env.textures.iter().chain(veh.textures.iter()).zip(&texinfo) {
            q.write_buffer(&texels, info[0] as u64 * 4, &t.rgba);
        }
        let mut lo = [0f32; 3];
        let mut hi = [0f32; 3];
        for k in 0..3 {
            lo[k] = env.lo[k].min(veh.lo[k]);
            hi[k] = env.hi[k].max(veh.hi[k]);
        }
        let r = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2))
            .sqrt()
            * 0.5;
        let buffers = vec![
            storage(d, q, "nodes", bytemuck::cast_slice(&nodes)),
            two(
                "tris",
                bytemuck::cast_slice(&env.tris),
                bytemuck::cast_slice(&vtris),
            ),
            two(
                "pos",
                bytemuck::cast_slice(&env.pos),
                bytemuck::cast_slice(&veh.pos),
            ),
            two(
                "vattr",
                bytemuck::cast_slice(&env.vattr),
                bytemuck::cast_slice(&veh.vattr),
            ),
            storage(d, q, "texinfo", bytemuck::cast_slice(&texinfo)),
            texels,
        ];
        // On the web wgpu frees nothing on drop: without destroy() every car or
        // environment switch kept the old scene (about 200 MB of BVH, geometry and texels), and an iPad
        // refused the next pass after four switches ("Unable to begin render pass").
        // Earlier frames are already submitted; destroy waits for them.
        if let Some(old) = self.scene.take() {
            old.buffers.iter().for_each(wgpu::Buffer::destroy);
        }
        self.scene = Some(Scene {
            buffers,
            radius: r,
            lo,
            hi,
        });
        self.group = None;
    }

    pub fn scene(&self) -> Option<&Scene> {
        self.scene.as_ref()
    }

    pub fn set_materials(&mut self, words: &[u32]) {
        if words.len() * 4 > self.matp.size() as usize {
            self.matp.destroy();
            self.matp = storage(&self.device, &self.queue, "matp", bytemuck::cast_slice(words));
            self.group = None;
        } else {
            self.queue
                .write_buffer(&self.matp, 0, bytemuck::cast_slice(words));
        }
    }

    fn ensure_size(&mut self, w: u32, h: u32) {
        if self.deposit_size == (w, h) {
            return;
        }
        self.deposit_size = (w, h);
        // Called before this frame's first pass, so only submitted work used these.
        self.deposit.destroy();
        self.accum.iter().chain([&self.blur]).for_each(wgpu::Texture::destroy);
        self.deposit = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("deposit"),
            size: (w as u64 * h as u64 * 16).max(16),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        self.accum = [
            target(&self.device, w, h, ACCUM),
            target(&self.device, w, h, ACCUM),
        ];
        self.blur = target(&self.device, w, h, ACCUM);
        self.group = None;
        self.groups.borrow_mut().clear();
    }

    fn ensure_ldr(&mut self, w: u32, h: u32) {
        if self.ldr.width() != w || self.ldr.height() != h {
            // No earlier pass of this frame used it.
            self.ldr.destroy();
            self.ldr = target(&self.device, w, h, LDR);
            self.groups.borrow_mut().clear();
        }
    }

    /// One OptiX launch plus deposition into the accumulation buffer (`iteration` 0 restarts).
    pub fn launch(
        &mut self,
        entry: Entry,
        ctx: &Context,
        w: u32,
        h: u32,
        iteration: u32,
        enc: &mut wgpu::CommandEncoder,
    ) {
        self.ensure_size(w, h);
        let Some(scene) = &self.scene else { return };
        let mut ctx = ctx.clone();
        ctx.set_u("__launch_w", w);
        ctx.set_u("__launch_h", h);
        ctx.set_u("iterationIndex", iteration);
        self.queue
            .write_buffer(&self.ctx, 0, bytemuck::cast_slice(&ctx.0));
        if self.group.is_none() {
            fn b(i: u32, buf: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
                wgpu::BindGroupEntry {
                    binding: i,
                    resource: buf.as_entire_binding(),
                }
            }
            let s = &scene.buffers;
            self.group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("trace"),
                layout: &self.layout,
                entries: &[
                    b(0, &self.ctx),
                    b(1, &self.matp),
                    b(2, &self.consts),
                    b(3, &s[0]),
                    b(4, &s[1]),
                    b(5, &s[2]),
                    b(6, &s[3]),
                    b(7, &s[4]),
                    b(8, &s[5]),
                    b(9, &self.deposit),
                ],
            }));
        }
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("launch"),
                timestamp_writes: None,
            });
            pass.set_pipeline(if entry == Entry::MonteCarlo {
                &self.mc
            } else {
                &self.wh
            });
            pass.set_bind_group(0, self.group.as_ref().unwrap(), &[]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }
        // Deposition: accum[next] = mix(accum[prev], deposit, 1/(i+1)).
        let prev = self.ping;
        let next = 1 - self.ping;
        let p = PostParams {
            iteration: iteration as f32,
            src_w: w,
            src_h: h,
            ..Default::default()
        };
        self.post_pass(
            enc,
            &self.p_deposit,
            &p,
            &self.accum[prev],
            &self.dummy,
            &self.accum[next].create_view(&Default::default()),
        );
        self.ping = next;
    }

    fn post_pass(
        &self,
        enc: &mut wgpu::CommandEncoder,
        pipe: &wgpu::RenderPipeline,
        p: &PostParams,
        a: &wgpu::Texture,
        b: &wgpu::Texture,
        view: &wgpu::TextureView,
    ) {
        let (slot, ubuf) = self.uniform(p);
        let mut groups = self.groups.borrow_mut();
        let group = groups
            .entry((false, slot, a.clone(), b.clone()))
            .or_insert_with(|| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &self.post_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: ubuf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.deposit.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(
                                &a.create_view(&Default::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(
                                &b.create_view(&Default::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&self.nearest),
                        },
                    ],
                })
            });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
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
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &*group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Bloom + tone mapping (+ FXAA after a Whitted launch) of the accumulated image into `out`.
    pub fn present(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        entry: Entry,
        tone: &PostParams,
        out: &wgpu::TextureView,
        out_w: u32,
        out_h: u32,
    ) {
        let (w, h) = self.deposit_size;
        if w == 0 {
            return;
        }
        let cur = &self.accum[self.ping];
        let p = PostParams {
            src_w: w,
            src_h: h,
            dst_w: w,
            dst_h: h,
            ..*tone
        };
        self.post_pass(
            enc,
            &self.p_bloom,
            &p,
            cur,
            &self.dummy,
            &self.blur.create_view(&Default::default()),
        );
        if entry == Entry::Whitted {
            self.ensure_ldr(out_w, out_h);
            let cur = &self.accum[self.ping];
            let p = PostParams {
                src_w: w,
                src_h: h,
                dst_w: out_w,
                dst_h: out_h,
                flip: 0,
                ..*tone
            };
            self.post_pass(
                enc,
                &self.p_tonemap_ldr,
                &p,
                cur,
                &self.blur,
                &self.ldr.create_view(&Default::default()),
            );
            let p = PostParams {
                dst_w: out_w,
                dst_h: out_h,
                flip: 1,
                ..*tone
            };
            self.fxaa_pass(enc, &p, out);
        } else {
            let p = PostParams {
                src_w: w,
                src_h: h,
                dst_w: out_w,
                dst_h: out_h,
                flip: 1,
                ..*tone
            };
            self.post_pass(enc, &self.p_tonemap_out, &p, cur, &self.blur, out);
        }
    }

    fn fxaa_pass(&self, enc: &mut wgpu::CommandEncoder, p: &PostParams, out: &wgpu::TextureView) {
        // FXAA needs GL_LINEAR on the RGBA8 image: filterable layout.
        let (layout, pipe) = self.fxaa.get_or_init(|| {
            let layout = self
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("fxaa"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: true },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 3,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 4,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });
            let _ = &self.p_fxaa_out;
            let post = self
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("post"),
                    source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/post.wgsl").into()),
                });
            let ppl = self
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&layout)],
                    immediate_size: 0,
                });
            let pipe = self
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("fxaa"),
                    layout: Some(&ppl),
                    vertex: wgpu::VertexState {
                        module: &post,
                        entry_point: Some("vs"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &post,
                        entry_point: Some("fxaa"),
                        compilation_options: Default::default(),
                        targets: &[Some(self.out_format.into())],
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                });
            (layout, pipe)
        });
        let (slot, ubuf) = self.uniform(p);
        let mut groups = self.groups.borrow_mut();
        let group = groups
            .entry((true, slot, self.ldr.clone(), self.dummy.clone()))
            .or_insert_with(|| {
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: ubuf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: self.deposit.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(
                                &self.ldr.create_view(&Default::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(
                                &self.dummy.create_view(&Default::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                })
            });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: out,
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
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &*group, &[]);
        pass.draw(0..3, 0..1);
    }
}
