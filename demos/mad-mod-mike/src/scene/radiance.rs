//! Live room reflections and diffuse cubemap filtering.
use super::{Actor, Buffers, Call, Gpu, STRIDE, Uniforms, attachment};
use glam::{Mat4, Vec3};

const CUBE_FACES: [(Vec3, Vec3); 6] = [
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Y, Vec3::NEG_Z),
    (Vec3::NEG_Y, Vec3::Z),
    (Vec3::Z, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y),
];

pub(super) struct Cube {
    pub(super) texture: wgpu::TextureView,
    faces: [wgpu::TextureView; 6],
}

impl Cube {
    pub(super) fn new(gpu: &Gpu, size: u32, label: &str) -> Self {
        let color = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::gpu::COLOR,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        Self {
            texture: color.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            }),
            faces: std::array::from_fn(|face| {
                color.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: face as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            }),
        }
    }
}

pub(super) struct Radiance {
    pub(super) crisp: Cube,
    pub(super) convolution: [Cube; 3],
    pub(super) depth: wgpu::TextureView,
    pub(super) capture: wgpu::RenderPipeline,
    pub(super) emitter: wgpu::RenderPipeline,
    pub(super) filter: [wgpu::RenderPipeline; 3],
    pub(super) filter_groups: [wgpu::BindGroup; 3],
    pub(super) views: [(wgpu::Buffer, wgpu::BindGroup); 6],
}

impl Radiance {
    pub(super) fn draw(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        frame: Uniforms,
        origin: Vec3,
        calls: &[Call],
        world: &Actor,
    ) {
        let projection = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))
            * glam::camera::rh::proj::directx::perspective(
                std::f32::consts::FRAC_PI_2,
                1.0,
                2.0,
                2200.0,
            );
        for (i, (direction, up)) in CUBE_FACES.into_iter().enumerate() {
            let pose =
                glam::camera::model::look_to_mat4(origin, direction, up, Vec3::NEG_Z, Vec3::Y);
            let mut face = frame;
            face.view = pose.inverse().to_cols_array_2d();
            face.projection = projection.to_cols_array_2d();
            face.eye = origin.extend(1.0).into();
            face.time[3] = i as f32;
            gpu.queue
                .write_buffer(&self.views[i].0, 0, bytemuck::bytes_of(&face));
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("room radiance cube face"),
                color_attachments: &[attachment(&self.crisp.faces[i], wgpu::Color::BLACK)],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            for call in calls {
                let shape = &world.shapes[call.shape];
                if let Buffers::Mesh {
                    moving,
                    fixed,
                    indices,
                    count,
                    ..
                } = &shape.buffers
                {
                    let material = &world.model.shapes[call.shape];
                    pass.set_pipeline(if material.name.starts_with("pIllum") {
                        &self.emitter
                    } else {
                        &self.capture
                    });
                    pass.set_bind_group(
                        0,
                        &self.views[i].1,
                        &[(call.backbone as u64 * STRIDE) as u32],
                    );
                    pass.set_bind_group(1, &shape.group, &[]);
                    pass.set_vertex_buffer(0, moving.slice(..));
                    pass.set_vertex_buffer(1, fixed.slice(..));
                    pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*count, 0, 0..1);
                }
            }
        }
        for (axis, cube) in self.convolution.iter().enumerate() {
            for (i, (_, constants)) in self.views.iter().enumerate() {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("diffuse cubemap angular blur"),
                    color_attachments: &[attachment(&cube.faces[i], wgpu::Color::BLACK)],
                    ..Default::default()
                });
                pass.set_pipeline(&self.filter[axis]);
                pass.set_bind_group(0, constants, &[0]);
                pass.set_bind_group(1, &self.filter_groups[axis], &[]);
                pass.draw(0..3, 0..1);
            }
        }
    }
}
