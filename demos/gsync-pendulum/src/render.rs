use bytemuck::{Pod, Zeroable};
use glam::{Vec3, camera::rh};
use wgpu::*;

use crate::{
    Error,
    assets::{self, Meshes},
    sim::{Sample, Simulation},
};

const HDR: TextureFormat = TextureFormat::Rgba16Float;
const DEPTH: TextureFormat = TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
const VERTEX: [VertexAttribute; 3] =
    vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Camera {
    view: [[f32; 4]; 4],
    shadow: [[f32; 4]; 4],
    eye: [f32; 4],
    sun: [f32; 4],
    swing: [f32; 4],
}

pub struct Renderer {
    pub device: Device,
    pub queue: Queue,
    pub sim: Simulation,
    meshes: Meshes,
    shadow: TextureView,
    camera: Buffer,
    camera_group: BindGroup,
    material_group: BindGroup,
    opaque: RenderPipeline,
    reflected: RenderPipeline,
    blend: RenderPipeline,
    sky: RenderPipeline,
    shadow_pipeline: RenderPipeline,
    post: Post,
    targets: Targets,
    output_format: TextureFormat,
    size: (u32, u32),
    current: usize,
    drawn: Option<f64>,
    tear: f32,
}

fn entry(binding: u32, resource: BindingResource<'_>) -> BindGroupEntry<'_> {
    BindGroupEntry { binding, resource }
}

fn image(binding: u32, view: &TextureView) -> BindGroupEntry<'_> {
    entry(binding, BindingResource::TextureView(view))
}

fn layout_entry(binding: u32, visibility: ShaderStages, ty: BindingType) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    }
}

fn texture_type(dimension: TextureViewDimension, sample_type: TextureSampleType) -> BindingType {
    BindingType::Texture {
        sample_type,
        view_dimension: dimension,
        multisampled: false,
    }
}

fn uniform(device: &Device, size: u64) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: None,
        size,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn uniform_type() -> BindingType {
    BindingType::Buffer {
        ty: BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

fn target(
    device: &Device,
    label: &str,
    size: (u32, u32),
    format: TextureFormat,
    samples: u32,
    usage: TextureUsages,
) -> TextureView {
    device
        .create_texture(&TextureDescriptor {
            label: Some(label),
            size: Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn color_target(device: &Device, label: &str, size: (u32, u32)) -> TextureView {
    target(
        device,
        label,
        size,
        HDR,
        1,
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
    )
}

struct Targets {
    resolved: TextureView,
    msaa: TextureView,
    depth: TextureView,
    bloom: [TextureView; 6],
    frames: [TextureView; 2],
    supersample: bool,
}

impl Targets {
    fn new(device: &Device, size: (u32, u32), supersample: bool) -> Self {
        let factor = if supersample { 2 } else { 1 };
        let render_size = ((size.0 * factor).min(3840), (size.1 * factor).min(2400));
        let bloom = std::array::from_fn(|i| {
            let scale = if i < 3 { 2 } else { 8 };
            color_target(
                device,
                "Bloom",
                (
                    (render_size.0 / scale).max(1),
                    (render_size.1 / scale).max(1),
                ),
            )
        });
        Self {
            resolved: color_target(device, "Resolved linear scene", render_size),
            msaa: target(
                device,
                "Multisampled scene",
                render_size,
                HDR,
                SAMPLES,
                TextureUsages::RENDER_ATTACHMENT,
            ),
            depth: target(
                device,
                "Scene depth",
                render_size,
                DEPTH,
                SAMPLES,
                TextureUsages::RENDER_ATTACHMENT,
            ),
            bloom,
            frames: std::array::from_fn(|_| color_target(device, "Scanout frame", size)),
            supersample,
        }
    }
}

struct Post {
    layout: BindGroupLayout,
    sampler: Sampler,
    vignette: TextureView,
    dummy: TextureView,
    compose_params: Buffer,
    display_params: Buffer,
    passes: [RenderPipeline; 6],
    compose: RenderPipeline,
    display: RenderPipeline,
}

impl Post {
    fn new(device: &Device, output: TextureFormat, vignette: TextureView) -> Self {
        let fragment = ShaderStages::FRAGMENT;
        let mut entries = vec![layout_entry(
            0,
            fragment,
            BindingType::Sampler(SamplerBindingType::Filtering),
        )];
        entries.extend((1..=5).map(|i| {
            layout_entry(
                i,
                fragment,
                texture_type(
                    TextureViewDimension::D2,
                    TextureSampleType::Float { filterable: true },
                ),
            )
        }));
        entries.push(layout_entry(6, fragment, uniform_type()));
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Postprocess textures"),
            entries: &entries,
        });
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = pipeline_layout(device, &[Some(&layout)]);
        let shader = device.create_shader_module(include_wgsl!("../shaders/post.wgsl"));
        let pipeline = |fragment, format| {
            render_pipeline(
                device,
                &pipeline_layout,
                &shader,
                "vs",
                Some((fragment, format, None)),
                false,
                None,
                1,
                None,
            )
        };
        Self {
            sampler,
            passes: [
                "bright",
                "vertical",
                "horizontal",
                "downsample",
                "broad_vertical",
                "broad_horizontal",
            ]
            .map(|entry| pipeline(entry, HDR)),
            compose: pipeline("compose", HDR),
            display: pipeline("display", output),
            layout,
            vignette,
            dummy: color_target(device, "Unused postprocess binding", (1, 1)),
            compose_params: uniform(device, 16),
            display_params: uniform(device, 16),
        }
    }

    fn draw(
        &self,
        device: &Device,
        encoder: &mut CommandEncoder,
        pipeline: &RenderPipeline,
        output: &TextureView,
        sources: [&TextureView; 5],
        params: &Buffer,
    ) {
        let group = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                entry(0, BindingResource::Sampler(&self.sampler)),
                image(1, sources[0]),
                image(2, sources[1]),
                image(3, sources[2]),
                image(4, sources[3]),
                image(5, sources[4]),
                entry(6, params.as_entire_binding()),
            ],
        });
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(color_attachment(
                output,
                None,
                LoadOp::Clear(Color::BLACK),
                StoreOp::Store,
            ))],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn color_attachment<'a>(
    view: &'a TextureView,
    resolve_target: Option<&'a TextureView>,
    load: LoadOp<Color>,
    store: StoreOp,
) -> RenderPassColorAttachment<'a> {
    RenderPassColorAttachment {
        view,
        resolve_target,
        depth_slice: None,
        ops: Operations { load, store },
    }
}

fn depth_attachment(view: &TextureView, store: StoreOp) -> RenderPassDepthStencilAttachment<'_> {
    RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(Operations {
            load: LoadOp::Clear(1.0),
            store,
        }),
        stencil_ops: None,
    }
}

fn pipeline_layout(device: &Device, groups: &[Option<&BindGroupLayout>]) -> PipelineLayout {
    device.create_pipeline_layout(&PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: groups,
        immediate_size: 0,
    })
}

fn render_pipeline(
    device: &Device,
    layout: &PipelineLayout,
    shader: &ShaderModule,
    vertex: &str,
    fragment: Option<(&str, TextureFormat, Option<BlendState>)>,
    mesh: bool,
    depth: Option<(CompareFunction, bool)>,
    samples: u32,
    cull_mode: Option<Face>,
) -> RenderPipeline {
    let targets = fragment.map(|(_, format, blend)| ColorTargetState {
        format,
        blend,
        write_mask: ColorWrites::ALL,
    });
    let targets = [targets];
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(vertex),
        layout: Some(layout),
        vertex: VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers: if mesh {
                &[Some(VertexBufferLayout {
                    array_stride: 32,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &VERTEX,
                })]
            } else {
                &[]
            },
        },
        fragment: fragment.map(|(entry, _, _)| FragmentState {
            module: shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        primitive: PrimitiveState {
            cull_mode,
            ..Default::default()
        },
        depth_stencil: depth.map(|(test, write)| DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(write),
            depth_compare: Some(test),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: MultisampleState {
            count: samples,
            ..Default::default()
        },
        multiview_mask: None,
        cache: None,
    })
}

impl Renderer {
    pub fn new(
        device: Device,
        queue: Queue,
        format: TextureFormat,
        size: (u32, u32),
        mesh_data: &[u8],
        texture_data: &[u8],
    ) -> Result<Self, Error> {
        let meshes = Meshes::load(&device, mesh_data)?;
        let textures = assets::textures(&device, &queue, texture_data)?;
        let shadow = target(
            &device,
            "Sun shadow",
            (2048, 2048),
            DEPTH,
            1,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        );
        let camera = uniform(&device, size_of::<Camera>() as u64);
        let camera_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Scene camera"),
            entries: &[layout_entry(
                0,
                ShaderStages::VERTEX_FRAGMENT,
                uniform_type(),
            )],
        });
        let camera_group = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &camera_layout,
            entries: &[entry(0, camera.as_entire_binding())],
        });
        let fragment = ShaderStages::FRAGMENT;
        let sampler = |address_mode| {
            device.create_sampler(&SamplerDescriptor {
                address_mode_u: address_mode,
                address_mode_v: address_mode,
                address_mode_w: address_mode,
                min_filter: FilterMode::Linear,
                mag_filter: FilterMode::Linear,
                mipmap_filter: MipmapFilterMode::Linear,
                anisotropy_clamp: 8,
                ..Default::default()
            })
        };
        let repeat = sampler(AddressMode::Repeat);
        let clamp = sampler(AddressMode::ClampToEdge);
        let compare = device.create_sampler(&SamplerDescriptor {
            compare: Some(CompareFunction::LessEqual),
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let mut entries = vec![
            layout_entry(
                0,
                fragment,
                BindingType::Sampler(SamplerBindingType::Filtering),
            ),
            layout_entry(
                1,
                fragment,
                BindingType::Sampler(SamplerBindingType::Filtering),
            ),
        ];
        let float = TextureSampleType::Float { filterable: true };
        entries.extend(
            (2..=6)
                .map(|i| layout_entry(i, fragment, texture_type(TextureViewDimension::D2, float))),
        );
        entries.extend([
            layout_entry(7, fragment, texture_type(TextureViewDimension::Cube, float)),
            layout_entry(
                8,
                fragment,
                texture_type(TextureViewDimension::D2, TextureSampleType::Depth),
            ),
            layout_entry(
                9,
                fragment,
                BindingType::Sampler(SamplerBindingType::Comparison),
            ),
        ]);
        let material_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Scene materials"),
            entries: &entries,
        });
        let material_group = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &material_layout,
            entries: &[
                entry(0, BindingResource::Sampler(&repeat)),
                entry(1, BindingResource::Sampler(&clamp)),
                image(2, &textures[0]),
                image(3, &textures[1]),
                image(4, &textures[2]),
                image(5, &textures[3]),
                image(6, &textures[4]),
                image(7, &textures[6]),
                image(8, &shadow),
                entry(9, BindingResource::Sampler(&compare)),
            ],
        });
        let shadow_layout = pipeline_layout(&device, &[Some(&camera_layout)]);
        let scene_layout =
            pipeline_layout(&device, &[Some(&camera_layout), Some(&material_layout)]);
        let shader = device.create_shader_module(include_wgsl!("../shaders/scene.wgsl"));
        let scene_pipeline = |blend, cull| {
            render_pipeline(
                &device,
                &scene_layout,
                &shader,
                "vs_scene",
                Some(("fs_scene", HDR, blend)),
                true,
                Some((CompareFunction::LessEqual, true)),
                SAMPLES,
                cull,
            )
        };
        let opaque = scene_pipeline(None, Some(Face::Back));
        let reflected = scene_pipeline(None, Some(Face::Front));
        let blend = scene_pipeline(Some(BlendState::ALPHA_BLENDING), Some(Face::Back));
        let sky = render_pipeline(
            &device,
            &shadow_layout,
            &shader,
            "vs_sky",
            Some(("fs_sky", HDR, None)),
            false,
            Some((CompareFunction::Always, false)),
            SAMPLES,
            None,
        );
        let shadow_pipeline = render_pipeline(
            &device,
            &shadow_layout,
            &shader,
            "vs_shadow",
            None,
            true,
            Some((CompareFunction::LessEqual, true)),
            1,
            Some(Face::Back),
        );
        let sim = Simulation::default();
        let targets = Targets::new(&device, size, sim.supersample);
        let post = Post::new(&device, format, textures[5].clone());
        Ok(Self {
            device,
            queue,
            sim,
            meshes,
            shadow,
            camera,
            camera_group,
            material_group,
            opaque,
            reflected,
            blend,
            sky,
            shadow_pipeline,
            post,
            targets,
            output_format: format,
            size,
            current: 0,
            drawn: None,
            tear: 0.0,
        })
    }

    pub fn invalidate(&mut self) {
        self.drawn = None;
    }

    fn resize(&mut self, size: (u32, u32)) {
        self.size = size;
        self.targets = Targets::new(&self.device, size, self.sim.supersample);
        self.invalidate();
    }

    fn draw_part(&self, pass: &mut RenderPass<'_>, part: usize, reflected: bool) {
        let mesh = &self.meshes.parts[part];
        let instance = part as u32 + if reflected { 8 } else { 0 };
        pass.set_vertex_buffer(0, self.meshes.vertices[mesh.slot].slice(..));
        pass.draw_indexed(mesh.indices.clone(), 0, instance..instance + 1);
    }

    fn scene(&self, encoder: &mut CommandEncoder, sample: Sample) {
        use assets::{COLUMNS, FACE, FLOOR, GROUND, HINGE, ROOF, SWING};
        let (view, eye) = self.sim.pose(self.size.0 as f32 / self.size.1 as f32);
        let pitch = 53.6632_f32.to_radians();
        let sun = Vec3::new(0.0, pitch.sin(), pitch.cos()) * 252.921;
        let shadow = rh::proj::directx::orthographic(-15., 15., -10., 20., 230., 275.)
            * rh::view::look_at_mat4(sun, Vec3::ZERO, Vec3::Y);
        let (s, c) = self.sim.angle(sample.time).sin_cos();
        self.queue.write_buffer(
            &self.camera,
            0,
            bytemuck::bytes_of(&Camera {
                view: view.to_cols_array_2d(),
                shadow: shadow.to_cols_array_2d(),
                eye: eye.extend(1.0).to_array(),
                sun: sun.extend(1.0).to_array(),
                swing: [s, c, f32::from(self.sim.signs), 0.0],
            }),
        );
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("Sun shadow"),
            depth_stencil_attachment: Some(depth_attachment(&self.shadow, StoreOp::Store)),
            ..Default::default()
        });
        pass.set_pipeline(&self.shadow_pipeline);
        pass.set_bind_group(0, &self.camera_group, &[]);
        pass.set_index_buffer(self.meshes.indices.slice(..), IndexFormat::Uint32);
        for part in [GROUND, ROOF, COLUMNS, FLOOR, SWING, FACE] {
            self.draw_part(&mut pass, part, false);
        }
        drop(pass);
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("Gazebo and reflected geometry"),
            color_attachments: &[Some(color_attachment(
                &self.targets.msaa,
                Some(&self.targets.resolved),
                LoadOp::Clear(Color::BLACK),
                StoreOp::Discard,
            ))],
            depth_stencil_attachment: Some(depth_attachment(&self.targets.depth, StoreOp::Discard)),
            ..Default::default()
        });
        pass.set_pipeline(&self.sky);
        pass.set_bind_group(0, &self.camera_group, &[]);
        pass.draw(0..3, 0..1);
        pass.set_pipeline(&self.opaque);
        pass.set_bind_group(1, &self.material_group, &[]);
        pass.set_index_buffer(self.meshes.indices.slice(..), IndexFormat::Uint32);
        for part in [COLUMNS, HINGE, SWING, FACE, ROOF] {
            self.draw_part(&mut pass, part, false);
        }
        pass.set_pipeline(&self.reflected);
        for part in [ROOF, COLUMNS, HINGE, SWING, FACE] {
            self.draw_part(&mut pass, part, true);
        }
        pass.set_pipeline(&self.blend);
        self.draw_part(&mut pass, FLOOR, false);
        pass.set_pipeline(&self.opaque);
        self.draw_part(&mut pass, GROUND, false);
    }

    pub fn draw(&mut self, output: &TextureView, sample: Sample, force: bool) {
        if self.sim.supersample != self.targets.supersample {
            self.resize(self.size);
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        if force || self.drawn != Some(sample.time) {
            let valid_previous = self.drawn.is_some() && !force;
            self.current ^= 1;
            let post = &self.post;
            let targets = &self.targets;
            if !self.sim.pattern {
                self.scene(&mut encoder, sample);
                for i in 0..6 {
                    let input = if i == 0 {
                        &targets.resolved
                    } else {
                        &targets.bloom[i - 1]
                    };
                    post.draw(
                        &self.device,
                        &mut encoder,
                        &post.passes[i],
                        &targets.bloom[i],
                        [input, &post.dummy, &post.dummy, &post.dummy, &post.dummy],
                        &post.compose_params,
                    );
                }
            }
            self.queue.write_buffer(
                &post.compose_params,
                0,
                bytemuck::cast_slice(&[
                    0.0,
                    self.sim.bar(sample.time),
                    f32::from(self.sim.pattern),
                    0.0,
                ]),
            );
            let (resolved, bloom_small, bloom_large) = if self.sim.pattern {
                (&post.dummy, &post.dummy, &post.dummy)
            } else {
                (&targets.resolved, &targets.bloom[2], &targets.bloom[5])
            };
            post.draw(
                &self.device,
                &mut encoder,
                &post.compose,
                &targets.frames[self.current],
                [
                    resolved,
                    bloom_small,
                    bloom_large,
                    &post.vignette,
                    &post.dummy,
                ],
                &post.compose_params,
            );
            self.tear = if valid_previous { sample.tear } else { 0.0 };
            self.drawn = Some(sample.time);
        } else {
            self.tear = 0.0;
        }
        let post = &self.post;
        let frames = &self.targets.frames;
        self.queue.write_buffer(
            &post.display_params,
            0,
            bytemuck::cast_slice(&[self.tear, 0.0, 0.0, f32::from(self.output_format.is_srgb())]),
        );
        post.draw(
            &self.device,
            &mut encoder,
            &post.display,
            output,
            [
                &frames[self.current],
                &post.dummy,
                &post.dummy,
                &post.dummy,
                &frames[self.current ^ 1],
            ],
            &post.display_params,
        );
        self.queue.submit([encoder.finish()]);
    }
}

pub struct Player {
    pub renderer: Renderer,
    surface: Surface<'static>,
    config: SurfaceConfiguration,
    refresh: f64,
}

impl Player {
    pub async fn new(
        instance: &Instance,
        target: impl Into<SurfaceTarget<'static>>,
        size: (u32, u32),
        meshes: &[u8],
        textures: &[u8],
        refresh: f64,
    ) -> Result<Self, Error> {
        let surface = instance.create_surface(target)?;
        let adapter = instance
            .request_adapter(&RequestAdapterOptions {
                compatible_surface: Some(&surface),
                power_preference: PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await?;
        let (device, queue) = adapter.request_device(&DeviceDescriptor::default()).await?;
        let mut config = surface
            .get_default_config(&adapter, size.0, size.1)
            .ok_or("Unsupported display surface")?;
        let caps = surface.get_capabilities(&adapter);
        if let Some(&format) = caps.formats.iter().find(|format| !format.is_srgb()) {
            config.format = format;
        }
        surface.configure(&device, &config);
        let validation = device.push_error_scope(ErrorFilter::Validation);
        let renderer = Renderer::new(device, queue, config.format, size, meshes, textures);
        if let Some(error) = validation.pop().await {
            return Err(format!("Pendulum renderer initialization failed: {error}").into());
        }
        let renderer = renderer?;
        Ok(Self {
            renderer,
            surface,
            config,
            refresh,
        })
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        let size = (w.clamp(1, 3840), h.clamp(1, 2400));
        if size == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = size.0;
        self.config.height = size.1;
        self.surface.configure(&self.renderer.device, &self.config);
        self.renderer.resize(size);
    }

    pub fn frame(&mut self, now: f64) {
        let Some(frame) = (match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                Some(frame)
            }
            CurrentSurfaceTexture::Lost | CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.renderer.device, &self.config);
                None
            }
            _ => None,
        }) else {
            return;
        };
        let sim = &mut self.renderer.sim;
        let sample = sim
            .advance(now, self.refresh)
            .unwrap_or_else(|| sim.current_sample());
        self.renderer.draw(
            &frame.texture.create_view(&Default::default()),
            sample,
            false,
        );
        self.renderer.queue.present(frame);
    }
}
