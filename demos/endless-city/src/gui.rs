//! The original's two always-on GUI images: the NVIDIA logo that slides in
//! from the right once the city is ready (0x14037fee0, 0x14037d980) and the
//! flight-mode hint that slides up from the bottom while flying (0x140385490).
//! Both are placed in window pixels; the logo is drawn at 0.75 scale.

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::assets::Assets;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Placement {
    rect: [f32; 4],
    viewport: [f32; 4],
}

struct Image {
    size: [f32; 2],
    uniform: wgpu::Buffer,
    resources: wgpu::BindGroup,
}

pub struct Gui {
    pipeline: wgpu::RenderPipeline,
    logo: Option<Image>,
    message: Option<Image>,
}

const LOGO_SCALE: f32 = 0.75;

impl Gui {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        assets: &Assets,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("../shaders/gui.wgsl"));
        let mut target: wgpu::ColorTargetState = format.into();
        target.blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("GUI images"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("gui_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("gui_fs"),
                targets: &[Some(target)],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let texture_format = if format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let load = |name: &str, scale: f32| {
            let image = assets.image(name).ok()?;
            let texture = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some(name),
                    size: wgpu::Extent3d {
                        width: image.width,
                        height: image.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: texture_format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &image.data,
            );
            let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(name),
                size: size_of::<Placement>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let view = texture.create_view(&Default::default());
            let resources = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(name),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            });
            Some(Image {
                size: [image.width as f32 * scale, image.height as f32 * scale],
                uniform,
                resources,
            })
        };
        Self {
            logo: load("ui/logo.png", LOGO_SCALE),
            message: load("ui/menu_flight_msg.png", 1.0),
            pipeline,
        }
    }

    /// `logo` and `message` are the fader values; `scale` converts the
    /// original's window pixels to this target's pixels.
    pub fn update(
        &self,
        queue: &wgpu::Queue,
        size: (u32, u32),
        scale: f32,
        logo: f32,
        message: f32,
    ) {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let viewport = [w, h, 0.0, 0.0];
        if let Some(image) = &self.logo {
            let [iw, ih] = image.size.map(|v| v * scale);
            let rect = [w - iw * logo, h - ih, iw, ih];
            queue.write_buffer(
                &image.uniform,
                0,
                bytemuck::bytes_of(&Placement { rect, viewport }),
            );
        }
        if let Some(image) = &self.message {
            let [iw, ih] = image.size.map(|v| v * scale);
            let rect = [((w - iw) / 2.0).floor(), h - message * ih, iw, ih];
            queue.write_buffer(
                &image.uniform,
                0,
                bytemuck::bytes_of(&Placement { rect, viewport }),
            );
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, logo: f32, message: f32) {
        pass.set_pipeline(&self.pipeline);
        for (image, shown) in [(&self.logo, logo), (&self.message, message)] {
            if let Some(image) = image
                && shown > 0.0
            {
                pass.set_bind_group(0, &image.resources, &[]);
                pass.draw(0..6, 0..1);
            }
        }
    }
}
