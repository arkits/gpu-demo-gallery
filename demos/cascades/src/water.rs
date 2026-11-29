//! The waterfalls on the GPU (particleWater.nma's passes): particles ping-pong
//! between two buffers through a compute update that keeps the original's
//! stream-out order; emitters are added by clicks, by the autopilot and by
//! presets; particles wet the rock; the falling-water sprite texture is drawn
//! each frame; and the sprites are drawn into the scene and the rainbow map.
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::Error;
use crate::gpu::{Gpu, Samplers};
use crate::image;
use crate::nma::Node;
use crate::preset::Emitter;
use crate::rock::{COLOR_FORMAT, DEPTH_FORMAT, Rock, nma_constants};

/// SOParticleBufferA/B: maxVertexCount 20000.
pub const CAPACITY: u32 = 20000;
const MAX_EMITTED: u64 = 11;
const MAX_NEW: u64 = 46;
const PARTICLE: u64 = 48;
pub const RAINBOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct WaterCB {
    pub emitter: [f32; 4],
    pub life: [f32; 4],
    pub life2: [f32; 4],
    pub move0: [f32; 4],
    pub move1: [f32; 4],
    pub move2: [f32; 4],
    pub draw: [[f32; 4]; 6],
    pub time: [f32; 4],
    pub frame: [f32; 4],
    pub click_dir: [f32; 4],
    pub click_origin: [f32; 4],
    pub start_xz: [f32; 4],
    pub view_proj: [f32; 16],
    pub view: [f32; 16],
    pub eye: [f32; 4],
}

/// What the demo asks of the water this frame.
pub struct WaterIn {
    pub time: [f32; 4],
    pub random_seed: f32,
    pub click: Option<(Vec3, Vec3)>,
    pub auto: bool,
    pub start_xz: [f32; 2],
    pub emit_scale: f32,
    pub view_proj: Mat4,
    pub view: Mat4,
    pub eye: Vec3,
    pub clear: bool,
    pub clear_wetness: bool,
    pub load: Option<Vec<[f32; 12]>>,
    pub wet: bool,
}

pub struct Water {
    cb: wgpu::Buffer,
    base: WaterCB,
    parts: [wgpu::Buffer; 2],
    counts_buf: [wgpu::Buffer; 2],
    pub wet: wgpu::Buffer,
    wet_len: u64,
    cur: usize,
    update: wgpu::ComputePipeline,
    emit: wgpu::ComputePipeline,
    scan: wgpu::ComputePipeline,
    scatter: wgpu::ComputePipeline,
    age: wgpu::ComputePipeline,
    wetp: wgpu::ComputePipeline,
    bgs: Vec<[wgpu::BindGroup; 6]>,
    sprite: wgpu::RenderPipeline,
    sprite_bg: [wgpu::BindGroup; 2],
    wiggle: wgpu::RenderPipeline,
    wiggle_bg: wgpu::BindGroup,
    wiggle_cb: wgpu::Buffer,
    wiggle_data: Vec<f32>,
    pub wiggle_tex: wgpu::Texture,
}

fn module(gpu: &Gpu, name: &str, parts: &[&str]) -> wgpu::ShaderModule {
    let src: String = parts.concat();
    gpu.device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(name),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        })
}

impl Water {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        gpu: &Gpu,
        s: &Samplers,
        rock: &Rock,
        water_nma: &Node,
        lights: &wgpu::Buffer,
        spec_cube: &wgpu::TextureView,
        files: &crate::data::Files,
        samples: u32,
        wet: wgpu::Buffer,
    ) -> Result<Self, Error> {
        let v = |cb: &str, p: &str| -> Result<f32, Error> {
            Ok(nma_constants(water_nma, cb, p)?
                .first()
                .copied()
                .unwrap_or(0.0) as f32)
        };
        let base = WaterCB {
            emitter: [
                v("emitterCB", "emitterStreamRandomness")?,
                v("emitterCB", "emitterSprayRandomness")?,
                v("emitterCB", "emitRate")?,
                v("emitterCB", "emitScale")?,
            ],
            life: [
                v("waterLifetimesCB", "EmitterLifetime")?,
                v("waterLifetimesCB", "avgWaterLifetime")?,
                v("waterLifetimesCB", "avgBigMistLifetime")?,
                v("waterLifetimesCB", "avgSmallMistLifetime")?,
            ],
            life2: [
                v("waterLifetimesCB", "lifetimeRandomSpread")?,
                0.0,
                0.0,
                0.0,
            ],
            move0: [
                v("waterMovementCB", "particleSpeedMultiplier")?,
                v("waterMovementCB", "gravityForce")?,
                v("waterMovementCB", "airResistanceAmt")?,
                v("waterMovementCB", "particleMass")?,
            ],
            move1: [
                v("waterMovementCB", "particleSlidingRandomness")?,
                v("waterMovementCB", "particleFallingRandomness")?,
                v("waterMovementCB", "mistDriftMultiplier")?,
                v("waterMovementCB", "particleBounceRandomness")?,
            ],
            move2: [
                v("waterMovementCB", "particleBounceDampening")?,
                v("waterMovementCB", "collisionMistVelocityThreshold")?,
                v("waterMovementCB", "collisionMistChance")?,
                v("waterMovementCB", "fallingMistChance")?,
            ],
            draw: [
                [
                    v("waterDrawingCB", "particleStreakWidth")?,
                    v("waterDrawingCB", "particleStreakLength")?,
                    v("waterDrawingCB", "particleSlidingWidth")?,
                    v("waterDrawingCB", "particleSlidingLength")?,
                ],
                [
                    v("waterDrawingCB", "fallingWaterOpacity")?,
                    v("waterDrawingCB", "slidingWaterOpacity")?,
                    v("waterDrawingCB", "waterFadeOutSpeed")?,
                    v("waterDrawingCB", "slidingFallingTransitionTime")?,
                ],
                [
                    v("waterDrawingCB", "smallMistOpacity")?,
                    v("waterDrawingCB", "bigMistOpacity")?,
                    v("waterDrawingCB", "bigMistSize")?,
                    v("waterDrawingCB", "smallMistSize")?,
                ],
                [
                    v("waterDrawingCB", "mistGrowthRate")?,
                    v("waterDrawingCB", "smallMistFadeInSpeed")?,
                    v("waterDrawingCB", "bigMistFadeInSpeed")?,
                    v("waterDrawingCB", "smallMistFadeOutSpeed")?,
                ],
                [
                    v("waterDrawingCB", "bigMistFadeOutSpeed")?,
                    v("waterDrawingCB", "slidingBumpAmt")?,
                    v("waterDrawingCB", "slidingBumpExp")?,
                    v("waterDrawingCB", "fallingBumpAmt")?,
                ],
                [v("waterDrawingCB", "fallingBumpExp")?, 0.0, 0.0, 0.0],
            ],
            time: [0.0; 4],
            frame: [0.0; 4],
            click_dir: [0.0; 4],
            click_origin: [0.0; 4],
            start_xz: [1.0, 1.0, CAPACITY as f32, 0.0],
            view_proj: [0.0; 16],
            view: [0.0; 16],
            eye: [0.0; 4],
        };
        let cb = gpu.uniform("water CBs", std::mem::size_of::<WaterCB>() as u64);
        let st = wgpu::BufferUsages::STORAGE;
        let parts = [
            gpu.buffer("SOParticleBufferA", u64::from(CAPACITY) * PARTICLE, st),
            gpu.buffer("SOParticleBufferB", u64::from(CAPACITY) * PARTICLE, st),
        ];
        let counts_buf = [
            gpu.buffer_init(
                "A count",
                bytemuck::cast_slice(&[0u32, 1, 0, 0, 0, 1, 0, 0]),
                st | wgpu::BufferUsages::INDIRECT,
            ),
            gpu.buffer_init(
                "B count",
                bytemuck::cast_slice(&[0u32, 1, 0, 0, 0, 1, 0, 0]),
                st | wgpu::BufferUsages::INDIRECT,
            ),
        ];
        let temp_len = u64::from(CAPACITY) * MAX_EMITTED + 2 * MAX_NEW;
        let temp = gpu.buffer("water temp", temp_len * PARTICLE, st);
        let counts = gpu.buffer("water counts", (u64::from(CAPACITY) + 2) * 4, st);
        let offsets = gpu.buffer("water offsets", (u64::from(CAPACITY) + 3) * 4, st);
        let (g, d) = (u64::from(rock.grid), u64::from(rock.depth));
        let wet_len = (g / 2) * (g / 2) * (d / 2);

        let m = module(
            gpu,
            "water",
            &[crate::rock::COMMON, include_str!("../shaders/water.wgsl")],
        );
        let cp = |entry: &str| {
            gpu.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: None,
                    module: &m,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
        };
        let update = cp("cs_update");
        let emit = cp("cs_emit");
        let scan = cp("cs_scan");
        let scatter = cp("cs_scatter");
        let age = cp("cs_age");
        let wetp = cp("cs_wet");
        let fv = rock.floaters[2].create_view(&Default::default());
        use wgpu::BindingResource as R;
        // For each direction (A->B, B->A): one bind group per pipeline, each with
        // the bindings that pipeline's auto layout holds.
        let bgs = (0..2)
            .map(|dir| {
                let (src, dst) = (&parts[dir], &parts[1 - dir]);
                let (sc, dc) = (&counts_buf[dir], &counts_buf[1 - dir]);
                let all = |pipe: &wgpu::ComputePipeline, used: &[u32]| {
                    let e = [
                        (0, cb.as_entire_binding()),
                        (1, cb.as_entire_binding()),
                        (2, src.as_entire_binding()),
                        (3, temp.as_entire_binding()),
                        (4, counts.as_entire_binding()),
                        (5, R::TextureView(&rock.field_view)),
                        (6, R::TextureView(&rock.ambo_view)),
                        (7, R::Sampler(&s.linear_repeat)),
                        (8, R::TextureView(&fv)),
                        (9, R::Sampler(&s.near_cxy_wz)),
                        (10, offsets.as_entire_binding()),
                        (11, dst.as_entire_binding()),
                        (12, dc.as_entire_binding()),
                        (13, wet.as_entire_binding()),
                        (14, sc.as_entire_binding()),
                    ];
                    let entries: Vec<_> = e
                        .into_iter()
                        .filter(|(b, _)| used.contains(b))
                        .map(|(binding, resource)| {
                            let resource = if binding == 0 {
                                rock.cb.as_entire_binding()
                            } else {
                                resource
                            };
                            wgpu::BindGroupEntry { binding, resource }
                        })
                        .collect();
                    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("water"),
                        layout: &pipe.get_bind_group_layout(0),
                        entries: &entries,
                    })
                };
                [
                    all(&update, &[0, 1, 2, 3, 4, 5, 6, 7, 14]),
                    all(&emit, &[0, 1, 3, 4, 5, 6, 7, 8, 9, 14]),
                    all(&scan, &[4, 10, 14]),
                    all(&scatter, &[1, 3, 4, 10, 11, 12, 14]),
                    all(&age, &[0, 1, 13]),
                    all(&wetp, &[0, 1, 11, 12, 13]),
                ]
            })
            .collect();

        // Sprites.
        let img = |n: &str| -> Result<wgpu::TextureView, Error> {
            let i = image::read(n, files.get(n)?)?;
            Ok(gpu.image(n, &i).create_view(&Default::default()))
        };
        let sliding = img("textures/sliding_normal2.tga")?;
        let mist = img("textures/misttex.tga")?;
        let falling = img("textures/falling_normal.tga")?;
        let single = img("textures/singlewiggleparticle_normal.tga")?;
        let wiggle_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wigglyParticlesTex"),
            size: wgpu::Extent3d {
                width: 512,
                height: 512,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let wv = wiggle_tex.create_view(&Default::default());
        let dm = module(
            gpu,
            "water sprites",
            &[
                crate::rock::COMMON,
                include_str!("../shaders/water_draw.wgsl"),
            ],
        );
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let sprite = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("ParticleWaterDrawPass"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &dm,
                    entry_point: Some("vs_sprite"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &dm,
                    entry_point: Some("fs_sprite"),
                    compilation_options: Default::default(),
                    targets: &[
                        Some(wgpu::ColorTargetState {
                            format: COLOR_FORMAT,
                            blend: Some(blend),
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                        Some(wgpu::ColorTargetState {
                            format: RAINBOW_FORMAT,
                            blend: Some(blend),
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                    ],
                }),
                multiview_mask: None,
                cache: None,
            });
        let sprite_bg = std::array::from_fn(|k| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sprites"),
                layout: &sprite.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: rock.cb.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: cb.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: parts[k].as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wet.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: R::TextureView(&rock.ambo_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: R::TextureView(&rock.field_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: R::Sampler(&s.linear_repeat),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: lights.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: R::TextureView(spec_cube),
                    },
                    wgpu::BindGroupEntry {
                        binding: 9,
                        resource: R::TextureView(&wv),
                    },
                    wgpu::BindGroupEntry {
                        binding: 10,
                        resource: R::TextureView(&sliding),
                    },
                    wgpu::BindGroupEntry {
                        binding: 11,
                        resource: R::TextureView(&mist),
                    },
                    wgpu::BindGroupEntry {
                        binding: 12,
                        resource: R::TextureView(&falling),
                    },
                ],
            })
        });
        // Wiggly particles.
        let mut wiggle_data = Vec::new();
        for (name, n) in [("wigglePositions", 256usize), ("wiggleFrequencies", 256)] {
            let vals = nma_constants(water_nma, "g_WigglyParticlesCB", name)?;
            if vals.len() < n * 4 {
                return Err(format!("{name}: {} values", vals.len()).into());
            }
            wiggle_data.extend(vals[..n * 4].iter().map(|x| *x as f32));
        }
        wiggle_data.extend([0.0f32; 4]);
        let wiggle_cb = gpu.uniform("g_WigglyParticlesCB", (wiggle_data.len() * 4) as u64);
        gpu.queue
            .write_buffer(&wiggle_cb, 0, bytemuck::cast_slice(&wiggle_data));
        let wm = module(gpu, "wiggle", &[include_str!("../shaders/wiggle.wgsl")]);
        let add = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let wiggle = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("renderToWigglyParticlesTexPass"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &wm,
                    entry_point: Some("vs_wiggle"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &wm,
                    entry_point: Some("fs_wiggle"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: Some(add),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        let wiggle_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wiggle"),
            layout: &wiggle.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wiggle_cb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: R::TextureView(&single),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: R::Sampler(&s.linear_clamp),
                },
            ],
        });
        Ok(Self {
            cb,
            base,
            parts,
            counts_buf,
            wet,
            wet_len,
            cur: 0,
            update,
            emit,
            scan,
            scatter,
            age,
            wetp,
            bgs,
            sprite,
            sprite_bg,
            wiggle,
            wiggle_bg,
            wiggle_cb,
            wiggle_data,
            wiggle_tex,
        })
    }

    pub fn lifetime(&self) -> f32 {
        self.base.life[0]
    }

    pub fn emit_rate(&self) -> f32 {
        self.base.emitter[2]
    }

    /// One frame: update (or load), wetness, the wiggly texture.
    pub fn step(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, i: &WaterIn) {
        let mut cb = self.base;
        cb.time = i.time;
        cb.emitter[3] = i.emit_scale;
        cb.frame = [
            i.random_seed,
            0.0,
            f32::from(u8::from(i.click.is_some())),
            f32::from(u8::from(i.auto)),
        ];
        if let Some((o, d)) = i.click {
            cb.click_origin = [o.x, o.y, o.z, 0.0];
            cb.click_dir = [d.x, d.y, d.z, 0.0];
        }
        cb.start_xz = [i.start_xz[0], i.start_xz[1], CAPACITY as f32, 0.0];
        cb.view_proj = i.view_proj.to_cols_array();
        cb.view = i.view.to_cols_array();
        cb.eye = [i.eye.x, i.eye.y, i.eye.z, 0.0];
        gpu.queue.write_buffer(&self.cb, 0, bytemuck::bytes_of(&cb));
        if i.clear {
            for c in &self.counts_buf {
                gpu.queue
                    .write_buffer(c, 0, bytemuck::cast_slice(&[0u32, 1, 0, 0, 0, 1, 0, 0]));
            }
        }
        if i.clear_wetness {
            enc.clear_buffer(&self.wet, 0, None);
        }
        if let Some(list) = &i.load {
            // ParticleWaterLoadEmitters replaces the update for this frame.
            let n = list.len().min(CAPACITY as usize) as u32;
            let flat: Vec<f32> = list
                .iter()
                .take(n as usize)
                .flat_map(|p| p.iter().copied())
                .collect();
            if !flat.is_empty() {
                gpu.queue
                    .write_buffer(&self.parts[self.cur], 0, bytemuck::cast_slice(&flat));
            }
            gpu.queue.write_buffer(
                &self.counts_buf[self.cur],
                0,
                bytemuck::cast_slice(&[n, 1, 0, 0, n * 6, 1, 0, 0]),
            );
        } else {
            let bg = &self.bgs[self.cur];
            let mut p = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("ParticleWaterUpdatePass"),
                ..Default::default()
            });
            p.set_pipeline(&self.update);
            p.set_bind_group(0, &bg[0], &[]);
            p.dispatch_workgroups(CAPACITY.div_ceil(64), 1, 1);
            p.set_pipeline(&self.emit);
            p.set_bind_group(0, &bg[1], &[]);
            p.dispatch_workgroups(1, 1, 1);
            p.set_pipeline(&self.scan);
            p.set_bind_group(0, &bg[2], &[]);
            p.dispatch_workgroups(1, 1, 1);
            p.set_pipeline(&self.scatter);
            p.set_bind_group(0, &bg[3], &[]);
            p.dispatch_workgroups((CAPACITY + 2).div_ceil(64), 1, 1);
            drop(p);
            self.cur = 1 - self.cur;
        }
        if i.wet {
            // ParticleWaterUpdateWetnessPass: age, then wet from the new particles.
            let bg = &self.bgs[1 - self.cur];
            let mut p = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("wetness"),
                ..Default::default()
            });
            p.set_pipeline(&self.age);
            p.set_bind_group(0, &bg[4], &[]);
            p.dispatch_workgroups((self.wet_len as u32).div_ceil(64), 1, 1);
            p.set_pipeline(&self.wetp);
            p.set_bind_group(0, &bg[5], &[]);
            p.dispatch_workgroups(CAPACITY.div_ceil(64), 1, 1);
        }
        // renderToWigglyParticlesTexPass.
        let n = self.wiggle_data.len();
        self.wiggle_data[n - 4] = i.time[0];
        gpu.queue.write_buffer(
            &self.wiggle_cb,
            ((n - 4) * 4) as u64,
            bytemuck::cast_slice(&self.wiggle_data[n - 4..]),
        );
        let view = self.wiggle_tex.create_view(&Default::default());
        let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("renderToWigglyParticlesTexPass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.5,
                        g: 0.5,
                        b: 0.0,
                        a: 0.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        p.set_pipeline(&self.wiggle);
        p.set_bind_group(0, &self.wiggle_bg, &[]);
        p.draw(0..4, 0..256);
    }

    /// ParticleWaterDrawPass, inside the scene's render pass (colour, rainbow).
    /// Both particle buffers with their counts, and which holds the latest.
    pub fn particles(&self) -> [(&wgpu::Buffer, &wgpu::Buffer); 2] {
        [
            (&self.parts[0], &self.counts_buf[0]),
            (&self.parts[1], &self.counts_buf[1]),
        ]
    }

    pub fn cur(&self) -> usize {
        self.cur
    }

    pub fn draw<'a>(&'a self, p: &mut wgpu::RenderPass<'a>) {
        let k = self.cur;
        p.set_pipeline(&self.sprite);
        p.set_bind_group(0, &self.sprite_bg[k], &[]);
        p.draw_indirect(&self.counts_buf[k], 16);
    }
}

/// ParticleWaterVSLoadEmitters: preset emitters as particles.
pub fn load_emitters(
    list: &[Emitter],
    time: f32,
    lifetime: f32,
    random_seed: f32,
) -> Vec<[f32; 12]> {
    let fract = |x: f32| x - x.floor();
    list.iter()
        .enumerate()
        .map(|(id, e)| {
            let mut seed = random_seed;
            let s = 279.3137624 * time * fract(5.3562951413 * (1 + id) as f32);
            seed *= fract(std::f32::consts::PI * s);
            if seed == 0.0 {
                seed = fract(time);
            }
            seed = ((7271.2651132 * (seed + 0.12345678945687)) % 671.0 + 1.0) / 671.0;
            [
                e.pos[0],
                e.pos[1],
                e.pos[2],
                e.pos[3],
                e.vel[0],
                e.vel[1],
                e.vel[2],
                seed,
                time,
                time + lifetime,
                0.0,
                1.0,
            ]
        })
        .collect()
}
