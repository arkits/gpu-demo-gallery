use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::{Error, assets::Assets, nma, render::render_target};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
const SAMPLE_COUNT: usize = 128;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct AoParameters {
    pub rays: [f32; 4],
    pub amount: [f32; 4],
    pub blur: [f32; 4],
    pub samples: [[f32; 4]; SAMPLE_COUNT],
}

impl AoParameters {
    pub fn samples(assets: &Assets) -> Result<[[f32; 4]; SAMPLE_COUNT], Error> {
        let scene = nma::read_text(assets.get("models/background.nma")?)?;
        let samples = scene
            .nodes("constantBuffers")
            .iter()
            .find(|buffer| buffer.name == "g_ssaoParams")
            .and_then(|buffer| {
                buffer
                    .nodes("constants")
                    .iter()
                    .find(|constant| constant.text("paramName") == "_sampleData")
            })
            .and_then(|constant| constant.get("value"));
        let Some(nma::Value::Nums(values)) = samples else {
            return Err("Missing authored ambient-occlusion rays".into());
        };
        if values.len() != SAMPLE_COUNT * 4 {
            return Err("Invalid ambient-occlusion ray count".into());
        }
        Ok(std::array::from_fn(|i| {
            std::array::from_fn(|j| values[i * 4 + j] as f32)
        }))
    }
}

struct Targets {
    result: wgpu::TextureView,
    scratch: wgpu::TextureView,
    rays: wgpu::BindGroup,
    blur: [wgpu::BindGroup; 2],
}

pub struct Occlusion {
    pipelines: [wgpu::RenderPipeline; 3],
    params: wgpu::Buffer,
    sampler: wgpu::Sampler,
    targets: Targets,
}

impl Occlusion {
    pub fn new(
        device: &wgpu::Device,
        params: &AoParameters,
        frame: &wgpu::Buffer,
        depth: &wgpu::TextureView,
        normal: &wgpu::TextureView,
        size: (u32, u32),
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("../shaders/ssao.wgsl"));
        let pipelines = ["ao_fs", "blur_x", "blur_y"].map(|entry| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("ao_vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    targets: &[Some(FORMAT.into())],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Authored AO sample positions and settings"),
            contents: bytemuck::bytes_of(params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let targets = Targets::new(
            device, &pipelines, &params, &sampler, frame, depth, normal, size,
        );
        Self {
            pipelines,
            params,
            sampler,
            targets,
        }
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        frame: &wgpu::Buffer,
        depth: &wgpu::TextureView,
        normal: &wgpu::TextureView,
        size: (u32, u32),
    ) {
        self.targets = Targets::new(
            device,
            &self.pipelines,
            &self.params,
            &self.sampler,
            frame,
            depth,
            normal,
            size,
        );
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.targets.result
    }

    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder) {
        let passes = [
            (
                &self.targets.result,
                &self.targets.rays,
                "Ambient occlusion",
            ),
            (
                &self.targets.scratch,
                &self.targets.blur[0],
                "Horizontal AO blur",
            ),
            (
                &self.targets.result,
                &self.targets.blur[1],
                "Vertical AO blur",
            ),
        ];
        for ((view, group, label), pipeline) in passes.into_iter().zip(&self.pipelines) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

impl Targets {
    fn new(
        device: &wgpu::Device,
        pipelines: &[wgpu::RenderPipeline; 3],
        params: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        frame: &wgpu::Buffer,
        depth: &wgpu::TextureView,
        normal: &wgpu::TextureView,
        size: (u32, u32),
    ) -> Self {
        let size = (size.0.div_ceil(2), size.1.div_ceil(2));
        let result = render_target(device, "Half-resolution occlusion", FORMAT, size);
        let scratch = render_target(device, "Half-resolution occlusion blur", FORMAT, size);
        let uniform = wgpu::BindGroupEntry {
            binding: 1,
            resource: params.as_entire_binding(),
        };
        let rays = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Occlusion depth and normals"),
            layout: &pipelines[0].get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame.as_entire_binding(),
                },
                uniform.clone(),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(normal),
                },
            ],
        });
        let blur = [&result, &scratch]
            .into_iter()
            .zip(&pipelines[1..])
            .map(|(view, pipeline)| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("Occlusion blur source"),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &[
                        uniform.clone(),
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                })
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        Self {
            result,
            scratch,
            rays,
            blur,
        }
    }
}
