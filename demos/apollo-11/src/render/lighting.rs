//! Deferred lighting (FDeferredShadingSceneRenderer::RenderLights in 4.2):
//! per light a light-attenuation (screen shadow) buffer, then
//! TDeferredLightVS/PS additively into SceneColor.

use glam::{Vec3, Vec4};

use super::global::{self, Dummies, GlobalProgram, Inputs};
use super::program::{PipeKey, States};
use super::view::Ub;
use super::{SCENE_COLOR, Targets, ublayout};
use crate::gpu::Gpu;

pub const SCENE_DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
pub const LIGHT_ATTENUATION: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A light as the deferred pass needs it (FLightParameters).
#[derive(Clone, Copy, Debug)]
pub struct LightParams {
    pub position: Vec3,
    pub inv_radius: f32,
    /// linear colour * intensity
    pub color: Vec3,
    pub falloff_exponent: f32,
    /// direction towards the light
    pub direction: Vec3,
    pub spot_angles: [f32; 2],
    pub source_radius: f32,
    pub source_length: f32,
    pub min_roughness: f32,
    pub distance_fade_mad: [f32; 2],
    pub shadow_map_channel_mask: Vec4,
}

pub fn deferred_light_uniforms(l: &LightParams) -> Vec<u8> {
    let mut u = Ub::new(ublayout::DEFERRED_LIGHT, ublayout::DEFERRED_LIGHT_SIZE);
    u.v3("LightPosition", l.position);
    u.f("LightInvRadius", &[l.inv_radius]);
    u.v3("LightColor", l.color);
    u.f("LightFalloffExponent", &[l.falloff_exponent]);
    u.v3("NormalizedLightDirection", l.direction);
    u.f("SpotAngles", &l.spot_angles);
    u.f("SourceRadius", &[l.source_radius]);
    u.f("SourceLength", &[l.source_length]);
    u.f("MinRoughness", &[l.min_roughness]);
    u.f("DistanceFadeMAD", &l.distance_fade_mad);
    u.v4("ShadowMapChannelMask", l.shadow_map_channel_mask);
    u.data
}

/// Render-target sized textures the lighting passes add.
pub struct LightTargets {
    pub scene_depth: wgpu::Texture,
    pub light_attenuation: wgpu::Texture,
}

impl LightTargets {
    pub fn new(gpu: &Gpu, w: u32, h: u32) -> Self {
        let mk = |label, format| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        LightTargets {
            scene_depth: mk("SceneDepthTexture", SCENE_DEPTH),
            light_attenuation: mk("LightAttenuation", LIGHT_ATTENUATION),
        }
    }
}

/// Copies the depth buffer into an R32Float texture (what D3D gets by binding
/// the depth target's SRV; WGSL can't filter-sample depth formats).
pub struct DepthCopy {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl DepthCopy {
    pub fn new(gpu: &Gpu) -> Self {
        let src = "@group(0) @binding(0) var d: texture_depth_2d;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
  let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
  return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
  return vec4<f32>(textureLoad(d, vec2<i32>(p.xy), 0), 0.0, 0.0, 0.0);
}";
        let m = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("depth copy"),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });
        let layout = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                }],
            });
        let pl = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
        let pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("depth copy"),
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
                    targets: &[Some(SCENE_DEPTH.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        DepthCopy { pipeline, layout }
    }

    pub fn run(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        depth: &wgpu::Texture,
        out: &wgpu::Texture,
    ) {
        let dv = depth.create_view(&wgpu::TextureViewDescriptor {
            aspect: wgpu::TextureAspect::DepthOnly,
            ..Default::default()
        });
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&dv),
            }],
        });
        let ov = out.create_view(&Default::default());
        let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ResolveSceneDepth"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &ov,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::gpu::stamp("resolve depth"),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        p.set_pipeline(&self.pipeline);
        p.set_bind_group(0, &bg, &[]);
        p.draw(0..3, 0..1);
    }
}

/// One directional light: clears the light attenuation buffer to white (no
/// shadow yet), then the deferred light shader adds its lighting.
#[allow(clippy::too_many_arguments)]
pub fn directional_light(
    gpu: &Gpu,
    enc: &mut wgpu::CommandEncoder,
    prog: &GlobalProgram,
    dummies: &Dummies,
    rect: &wgpu::Buffer,
    t: &Targets,
    lt: &LightTargets,
    view: &wgpu::Buffer,
    light: &LightParams,
    point_sampler: &wgpu::Sampler,
    preintegrated_brdf: &wgpu::TextureView,
    missing: &mut Vec<String>,
) {
    let (w, h) = (t.width as f32, t.height as f32);
    let rect_ub = gpu.frame_uniform(
        "DrawRectangle",
        &global::draw_rect_params(0.0, 0.0, w, h, 0.0, 0.0, w, h, (w, h), (w, h)),
    );
    let light_ub = gpu.frame_uniform("DeferredLight", &deferred_light_uniforms(light));
    let views: Vec<wgpu::TextureView> = t
        .gbuffer
        .iter()
        .map(|g| g.create_view(&Default::default()))
        .collect();
    let depth = lt.scene_depth.create_view(&Default::default());
    let atten = lt.light_attenuation.create_view(&Default::default());
    let inp = Inputs::new()
        .ub("FViewUniformShaderParameters", view)
        .ub("FDrawRectangleParameters", &rect_ub)
        .ub("FDeferredLightUniformStruct", &light_ub)
        .ts("SceneDepthTexture", &depth, point_sampler)
        .ts("GBufferATexture", &views[0], point_sampler)
        .ts("GBufferBTexture", &views[1], point_sampler)
        .ts("GBufferCTexture", &views[2], point_sampler)
        .ts("GBufferDTexture", &views[3], point_sampler)
        .ts("GBufferETexture", &views[4], point_sampler)
        .ts("LightAttenuationTexture", &atten, point_sampler)
        .ts("PreIntegratedBRDF", preintegrated_brdf, point_sampler);
    let groups = prog.bind(gpu, dummies, &inp, missing);
    let key = PipeKey {
        vertex: global::rect_layout(),
        colors: vec![SCENE_COLOR],
        depth: None,
        states: States {
            cull: None,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::Always,
            blend: Some(wgpu::BlendState {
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
            }),
            ..Default::default()
        },
        topology: wgpu::PrimitiveTopology::TriangleStrip,
    };
    let pipe = prog.prog.pipeline(gpu, &key);
    let sc = t.scene_color.create_view(&Default::default());
    let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("DirectionalLight"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &sc,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: crate::gpu::stamp("sun light"),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    p.set_pipeline(&pipe);
    p.set_bind_group(0, &groups[0], &[]);
    p.set_bind_group(1, &groups[1], &[]);
    p.set_vertex_buffer(0, rect.slice(..));
    p.draw(0..4, 0..1);
}

/// Light attenuation cleared to white = unshadowed (stored as sqrt; 1 stays 1).
pub fn clear_attenuation(enc: &mut wgpu::CommandEncoder, lt: &LightTargets) {
    let atten = lt.light_attenuation.create_view(&Default::default());
    let _ = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("ClearLightAttenuation"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &atten,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: crate::gpu::stamp("clear attenuation"),
        occlusion_query_set: None,
        multiview_mask: None,
    });
}
