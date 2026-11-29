//! Whole-scene directional light shadows (cascaded shadow maps), following the
//! 4.2 code paths in lunar.exe:
//! - split distances: near plane + ComputeAccumulatedScale(exponent, i, n) *
//!   (radius - near) (0x8aba90), radius = WholeSceneDynamicShadowRadius *
//!   clamp(r.Shadow.DistanceScale) (0x8ae2d0);
//! - bounds: GetShadowSplitBounds (0x8bf510): sphere around the cascade's
//!   frustum slice, centre on the view axis at the optimal offset;
//! - shadow space: FInverseRotationMatrix(LightDir.Rotation()), scale
//!   (1, 1/R, 1/R), face basis for (1,0,0), orthographic z range [-R, R];
//! - depth bias: UpdateShaderDepthBias (0x10157a0): CSMDepthBias / (MaxZ -
//!   MinZ) * (R / ResolutionX) * light ShadowBias.

use glam::{Mat4, Vec3, Vec4};

use crate::scene::rotator_matrix;

pub const SHADOW_BORDER: u32 = 4;

/// FDirectionalLightSceneProxy settings used for shadows.
#[derive(Clone, Copy, Debug)]
pub struct CsmSettings {
    pub radius: f32,
    pub cascades: u32,
    pub distribution_exponent: f32,
    pub transition_fraction: f32,
    pub shadow_bias: f32,
    pub csm_depth_bias: f32,
    pub transition_scale: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Cascade {
    pub split_near: f32,
    pub split_far: f32,
    pub fade_plane_offset: f32,
    pub fade_plane_length: f32,
    pub center: Vec3,
    pub radius: f32,
    /// translated by -center (PreShadowTranslation) then into [-1,1]² x [0,1]
    pub subject_and_receiver: Mat4,
    pub pre_shadow_translation: Vec3,
    pub min_z: f32,
    pub max_z: f32,
    pub depth_bias: f32,
    pub resolution: u32,
}

/// ComputeAccumulatedScale (0x8aba90).
pub fn accumulated_scale(exponent: f32, index: i32, count: i32) -> f32 {
    if index <= 0 {
        return 0.0;
    }
    let (mut cur, mut total, mut ret) = (1.0f32, 0.0f32, 0.0f32);
    for i in 0..count {
        if i < index {
            ret += cur;
        }
        total += cur;
        cur *= exponent;
    }
    ret / total
}

/// `FVector::Rotation()`: pitch and yaw of a direction (roll 0).
pub fn direction_rotator(d: Vec3) -> [f32; 3] {
    let yaw = d.y.atan2(d.x).to_degrees();
    let pitch = d.z.atan2((d.x * d.x + d.y * d.y).sqrt()).to_degrees();
    [pitch, yaw, 0.0]
}

/// View inputs: camera axes (view matrix columns), origin, projection terms.
pub struct ViewFrustum {
    pub origin: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    /// ProjM[0][0] and ProjM[1][1]
    pub m00: f32,
    pub m11: f32,
    pub near: f32,
}

/// `buffer`: shadow depth texture resolution (r.Shadow.MaxResolution); each
/// cascade uses all of it minus the border.
pub fn cascades(s: &CsmSettings, v: &ViewFrustum, light_dir: Vec3, buffer: u32) -> Vec<Cascade> {
    let resolution = buffer;
    let n = s.cascades as i32;
    let split =
        |i: i32| v.near + accumulated_scale(s.distribution_exponent, i, n) * (s.radius - v.near);
    let tan_half = 1.0 / v.m00;
    let aspect = v.m11 / v.m00;
    let res = resolution - 2 * SHADOW_BORDER;
    let mut out = Vec::new();
    for i in 0..n {
        let near = split(i);
        let mut far = split(i + 1);
        let fade_plane = far;
        let fade_ext = (far - near) * s.transition_fraction * s.transition_scale.clamp(0.0, 2.0);
        if i < n - 1 {
            far += fade_ext;
        }
        // frustum slice corners
        let corners = |d: f32| {
            let h = d * tan_half;
            let vv = h / aspect;
            let c = v.origin + v.forward * d;
            [
                c + v.right * h + v.up * vv,
                c - v.right * h + v.up * vv,
                c + v.right * h - v.up * vv,
                c - v.right * h - v.up * vv,
            ]
        };
        let sv = near * tan_half / aspect;
        let sh = near * tan_half;
        let ev = far * tan_half / aspect;
        let eh = far * tan_half;
        let mut off = far
            - (((sv * sv + sh * sh) - (ev * ev + eh * eh)) / ((far - near) * 2.0)
                + (far - near) * 0.5);
        off = off.clamp(near, far);
        let center = v.origin + v.forward * off;
        let mut r2: f32 = 0.0;
        for c in corners(near).iter().chain(corners(far).iter()) {
            r2 = r2.max((*c - center).length_squared());
        }
        let radius = r2.sqrt();
        // shadow space
        let inv_rot = rotator_matrix(direction_rotator(light_dir)).transpose();
        let scale = Mat4::from_scale(Vec3::new(1.0, 1.0 / radius, 1.0 / radius));
        // face basis for (1,0,0): rows -X=(0,0,-1), Y=(0,1,0), Z=(1,0,0)
        let basis = Mat4::from_cols(
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(0.0, 1.0, 0.0, 0.0),
            Vec4::new(-1.0, 0.0, 0.0, 0.0),
            Vec4::W,
        );
        let world_to_face = basis * scale * inv_rot;
        // Texel snapping (0xff64ef, flag 0x16ac559 = 1, step 0x16ac55c = 4
        // texels): move the centre onto a 4-texel grid of the depth buffer.
        let snap = 4.0 * 2.0 / buffer as f32;
        let mut p = world_to_face.transform_point3(center);
        p.x -= p.x % snap;
        p.y -= p.y % snap;
        let center = world_to_face.inverse().transform_point3(p);
        let max_z = radius;
        let min_z = max_z - radius * 2.0;
        // FShadowProjectionMatrix(MinZ, MaxZ, WAxis = (0,0,0,1)): z' = (z - MinZ) / (MaxZ - MinZ)
        let k = 1.0 / (max_z - min_z);
        let proj = Mat4::from_cols(
            Vec4::X,
            Vec4::Y,
            Vec4::new(0.0, 0.0, k, 0.0),
            Vec4::new(0.0, 0.0, -min_z * k, 1.0),
        );
        let depth_bias = s.csm_depth_bias / (max_z - min_z) * (radius / res as f32) * s.shadow_bias;
        out.push(Cascade {
            split_near: near,
            split_far: far,
            fade_plane_offset: fade_plane,
            fade_plane_length: far - fade_plane,
            center,
            radius,
            subject_and_receiver: proj * world_to_face,
            pre_shadow_translation: -center,
            min_z,
            max_z,
            depth_bias: depth_bias.max(0.0),
            resolution: res,
        });
    }
    out
}

use super::global::{Dummies, GlobalProgram, Inputs};
use super::lighting::{DepthCopy, LIGHT_ATTENUATION, LightTargets, SCENE_DEPTH};
use super::program::{PipeKey, States, StencilState};
use super::{DEPTH, Renderer, Targets};

pub const SHADOW_DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// ShadowDepthZ (rendered) and its R32Float copy for the projection shader.
pub struct ShadowTargets {
    pub size: u32,
    pub depth: wgpu::Texture,
    pub copy: wgpu::Texture,
}

impl ShadowTargets {
    pub fn new(gpu: &crate::gpu::Gpu, size: u32) -> Self {
        let mk = |label, format, usage| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let u = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        ShadowTargets {
            size,
            depth: mk("ShadowDepthZ", SHADOW_DEPTH, u),
            copy: mk("ShadowDepthTexture", SCENE_DEPTH, u | wgpu::TextureUsages::COPY_SRC),
        }
    }
}

/// NDC quad (FShadowProjectionNoTransformVS input) at device depth `z`.
fn ndc_quad(gpu: &crate::gpu::Gpu, z: f32) -> wgpu::Buffer {
    let v: [f32; 12] = [-1.0, 1.0, z, 1.0, 1.0, z, -1.0, -1.0, z, 1.0, -1.0, z];
    gpu.buffer(
        "ndc quad",
        bytemuck::cast_slice(&v),
        wgpu::BufferUsages::VERTEX,
    )
}

fn ndc_layout() -> Vec<wgpu::VertexBufferLayout<'static>> {
    const A: &[wgpu::VertexAttribute] = &[wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: 0,
        shader_location: 0,
    }];
    vec![wgpu::VertexBufferLayout {
        array_stride: 12,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: A,
    }]
}

impl Renderer {
    /// Renders one cascade's casters into ShadowDepthZ (FProjectedShadowInfo::
    /// RenderDepth): viewport inside the border, depth cleared to 1, LessEqual,
    /// each material's TShadowDepthVS<OutputDepth> with no pixel shader.
    pub fn shadow_depth(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        st: &ShadowTargets,
        c: &Cascade,
        view: &wgpu::Buffer,
        pre_view_translation: Vec3,
    ) {
        let proj = c.subject_and_receiver
            * Mat4::from_translation(c.pre_shadow_translation - pre_view_translation);
        let consts = vec![
            ("ProjectionMatrix", proj.to_cols_array().to_vec()),
            ("ShadowParams", vec![c.depth_bias, 1.0]),
            ("bClampToNearPlane", vec![1.0]),
        ];
        let mut items = Vec::new();
        let world_to_shadow = c.subject_and_receiver * Mat4::from_translation(c.pre_shadow_translation);
        for d in 0..self.draws.len() {
            if !self.draws[d].cast_shadow || !self.draws[d].visible(world_to_shadow, false) {
                continue;
            }
            let mat = self.draws[d].material;
            let vf = self.draws[d].vertex_factory();
            let tessellated = self.draws[d].instances.is_none() && self.is_tess(mat, vf, "TShadowDepthHSVertexShadowDepth_OutputDepthtrue");
            let prog = if tessellated {
                self.material_tess_program(
                    mat,
                    vf,
                    [
                        "TShadowDepthVSVertexShadowDepth_OutputDepthtrue",
                        "TShadowDepthHSVertexShadowDepth_OutputDepthtrue",
                        "TShadowDepthDSVertexShadowDepth_OutputDepthtrue",
                        "",
                    ],
                )
            } else {
                self.material_program(mat, vf, "TShadowDepthVSVertexShadowDepth_OutputDepthtrue", None)
            };
            let Some(prog) = prog else {
                continue;
            };
            if tessellated && std::env::var_os("APOLLO_NO_TESS_SHADOW").is_some() {
                continue;
            }
            let tslot = if tessellated {
                match self.record_tess(enc, &prog, d, view, &consts) {
                    Some(t) => Some(t),
                    None => continue,
                }
            } else {
                None
            };
            let dr = &self.draws[d];
            let base = &self.gpu_materials[mat].instance.base;
            let key = PipeKey {
                vertex: if tessellated { Vec::new() } else { self.layout(&prog, d) },
                colors: vec![],
                depth: Some(SHADOW_DEPTH),
                states: States {
                    cull: if base.two_sided {
                        None
                    } else {
                        Some(wgpu::Face::Back)
                    },
                    front_ccw: dr.local_to_world.determinant() >= 0.0,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    ..Default::default()
                },
                topology: wgpu::PrimitiveTopology::TriangleList,
            };
            let pipe = prog.pipeline(&self.gpu, &key);
            let mut all = consts.clone();
            all.extend(self.draw_consts(d, pre_view_translation));
            let mut groups = self.bind_groups_with(&prog, mat, view, &dr.primitive, &all);
            let slot = tslot.map(|(slot, g)| {
                groups.push(g);
                slot
            });
            items.push((d, pipe, groups, slot));
        }
        self.tess.flush(enc);
        let dv = st.depth.create_view(&Default::default());
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ShadowDepths"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &dv,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let b = SHADOW_BORDER as f32;
        pass.set_viewport(b, b, c.resolution as f32, c.resolution as f32, 0.0, 1.0);
        for (d, pipe, groups, slot) in &items {
            let dr = &self.draws[*d];
            let s = &dr.mesh.mesh.sections[dr.section];
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &groups[0], &[]);
            pass.set_bind_group(1, &groups[1], &[]);
            if let Some(slot) = slot {
                pass.set_bind_group(2, &groups[2], &[]);
                pass.set_index_buffer(self.tess.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed_indirect(self.tess.indirect_buffer(), *slot as u64 * 20);
                continue;
            }
            pass.set_vertex_buffer(0, dr.mesh.positions.slice(..));
            pass.set_vertex_buffer(1, dr.mesh.vertices.slice(..));
            pass.set_vertex_buffer(
                2,
                dr.mesh
                    .colors
                    .as_ref()
                    .unwrap_or(&self.white_buffer())
                    .slice(..),
            );
            let n = match &dr.instances {
                Some((b, n)) => {
                    pass.set_vertex_buffer(3, b.slice(..));
                    *n
                }
                None => 1,
            };
            pass.set_index_buffer(dr.mesh.indices.slice(..), dr.mesh.index_format);
            pass.draw_indexed(s.first_index..s.first_index + s.triangles * 3, 0, 0..n);
        }
    }
}

/// Projects one cascade into the light attenuation buffer
/// (FProjectedShadowInfo::RenderProjection for a whole-scene directional
/// shadow): stencil marks pixels beyond the split near plane, then
/// FShadowProjectionPS runs on pixels nearer than the split far plane, Min
/// blending into RGB.
#[allow(clippy::too_many_arguments)]
pub fn project(
    gpu: &crate::gpu::Gpu,
    enc: &mut wgpu::CommandEncoder,
    mark: &GlobalProgram,
    prog: &GlobalProgram,
    dummies: &Dummies,
    t: &Targets,
    lt: &LightTargets,
    st: &ShadowTargets,
    c: &Cascade,
    view: &wgpu::Buffer,
    view_proj: Mat4,
    inv_translated_view_proj: Mat4,
    pre_view_translation: Vec3,
    shadow_sharpen: f32,
    point: &wgpu::Sampler,
    missing: &mut Vec<String>,
) {
    let near_z = view_proj
        .project_point3(Vec3::new(0.0, 0.0, c.split_near))
        .z;
    let far_z = view_proj.project_point3(Vec3::new(0.0, 0.0, c.split_far)).z;
    let qn = ndc_quad(gpu, near_z);
    let qf = ndc_quad(gpu, far_z);
    // ScreenToShadowMatrix (GetScreenToShadowMatrix)
    let bufres = st.size as f32;
    let fx = 0.5 * c.resolution as f32 / bufres;
    let screen = Mat4::from_cols(
        Vec4::new(1.0, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 1.0, 0.0, 0.0),
        Vec4::new(0.0, 0.0, view_proj.z_axis.z, 1.0),
        Vec4::new(0.0, 0.0, view_proj.w_axis.z, 0.0),
    );
    let to_tex = Mat4::from_cols(
        Vec4::new(fx, 0.0, 0.0, 0.0),
        Vec4::new(0.0, -fx, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 0.0),
        Vec4::new(
            SHADOW_BORDER as f32 / bufres + fx,
            SHADOW_BORDER as f32 / bufres + fx,
            0.0,
            1.0,
        ),
    );
    let s2s = to_tex
        * c.subject_and_receiver
        * Mat4::from_translation(c.pre_shadow_translation - pre_view_translation)
        * inv_translated_view_proj
        * screen;
    let depth = lt.scene_depth.create_view(&Default::default());
    let ga = t.gbuffer[0].create_view(&Default::default());
    let gb = t.gbuffer[1].create_view(&Default::default());
    let sd = st.copy.create_view(&Default::default());
    let inp = Inputs::new()
        .ub("FViewUniformShaderParameters", view)
        .ts("SceneDepthTexture", &depth, point)
        .ts("GBufferATexture", &ga, point)
        .ts("GBufferBTexture", &gb, point)
        .tex("ShadowDepthTexture", &sd)
        .tex("ShadowDepthTextureObject", &sd)
        .samp("ShadowDepthTextureSampler", point)
        .samp("ShadowDepthSampler", point)
        .c("ScreenToShadowMatrix", &s2s.to_cols_array())
        .c(
            "SoftTransitionScale",
            &[0.0, 0.0, 1.0 / c.depth_bias.max(0.00001)],
        )
        .c(
            "ShadowBufferSize",
            &[bufres, bufres, 1.0 / bufres, 1.0 / bufres],
        )
        .c("ProjectionDepthBiasParameters", &[c.depth_bias, 1.0])
        .c("FadePlaneOffset", &[c.fade_plane_offset])
        .c(
            "InvFadePlaneLength",
            &[1.0 / c.fade_plane_length.max(0.00001)],
        )
        .c("ShadowFadeFraction", &[1.0])
        .c("ShadowSharpen", &[shadow_sharpen * 7.0 + 1.0]);
    let groups = prog.bind(gpu, dummies, &inp, missing);
    let mark_groups = mark.bind(gpu, dummies, &Inputs::new(), missing);
    let stencil_mark = PipeKey {
        vertex: ndc_layout(),
        colors: vec![],
        depth: Some(DEPTH),
        states: States {
            cull: None,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::GreaterEqual,
            write_mask: wgpu::ColorWrites::empty(),
            stencil: Some(StencilState {
                compare: wgpu::CompareFunction::Always,
                pass: wgpu::StencilOperation::Replace,
                read_mask: 0xff,
                write_mask: 0xff,
            }),
            ..Default::default()
        },
        topology: wgpu::PrimitiveTopology::TriangleStrip,
    };
    let min_blend = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Min,
    };
    let shade = PipeKey {
        vertex: ndc_layout(),
        colors: vec![LIGHT_ATTENUATION],
        depth: Some(DEPTH),
        states: States {
            cull: None,
            depth_write: false,
            depth_compare: wgpu::CompareFunction::LessEqual,
            blend: Some(wgpu::BlendState {
                color: min_blend,
                alpha: min_blend,
            }),
            write_mask: wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN | wgpu::ColorWrites::BLUE,
            stencil: Some(StencilState {
                compare: wgpu::CompareFunction::Equal,
                pass: wgpu::StencilOperation::Keep,
                read_mask: 0xff,
                write_mask: 0,
            }),
            ..Default::default()
        },
        topology: wgpu::PrimitiveTopology::TriangleStrip,
    };
    let pm = mark.prog.pipeline(gpu, &stencil_mark);
    let ps = prog.prog.pipeline(gpu, &shade);
    let av = lt.light_attenuation.create_view(&Default::default());
    let dv = t.depth.create_view(&Default::default());
    {
        let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ShadowStencil"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &dv,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Store,
                }),
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        p.set_stencil_reference(1);
        p.set_pipeline(&pm);
        p.set_bind_group(0, &mark_groups[0], &[]);
        p.set_bind_group(1, &mark_groups[1], &[]);
        p.set_vertex_buffer(0, qn.slice(..));
        p.draw(0..4, 0..1);
    }
    let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("ShadowProjection"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &av,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &dv,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            }),
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    p.set_stencil_reference(1);
    p.set_pipeline(&ps);
    p.set_bind_group(0, &groups[0], &[]);
    p.set_bind_group(1, &groups[1], &[]);
    p.set_vertex_buffer(0, qf.slice(..));
    p.draw(0..4, 0..1);
}

pub fn copy_depth(
    gpu: &crate::gpu::Gpu,
    enc: &mut wgpu::CommandEncoder,
    dc: &DepthCopy,
    st: &ShadowTargets,
) {
    dc.run(gpu, enc, &st.depth, &st.copy);
}
