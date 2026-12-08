//! Deferred decals (FRCPassPostProcessDeferredDecals::Process, 0x1027f70),
//! the GBuffer stage after the base pass: the bootprints are DBM_Translucent
//! (the default) decal materials. Each decal draws the unit cube (decal size
//! 1, so the component's scale sizes it) with FDeferredDecalVS/PS into
//! SceneColor and GBufferA..D with the TargetBlends::DecalTranslucent set,
//! no depth test, back faces culled from outside the box and front faces
//! from inside (when the camera is within 1.05 * the box's radius plus twice
//! the near plane). The pixel shader rebuilds each pixel's position from the
//! scene depth through ScreenToDecal and discards outside the box.

use glam::{Mat4, Vec3, Vec4};

use super::program::{PipeKey, States, TargetBlends};
use super::{GBUFFER_8, GBUFFER_A, GBUFFER_C, Renderer, SCENE_COLOR, Targets};
use crate::scene::World;
use crate::ue::Assets;

pub struct Decal {
    pub material: usize,
    /// component to world (FDecalComponent: decal size 1)
    pub to_world: Mat4,
    pub component: usize,
}

impl Renderer {
    /// Collects the level's DecalComponents.
    pub fn build_decals(&mut self, a: &Assets, world: &World) {
        let none = |_: usize, _: &str| None;
        for (ci, o) in world.objects.iter().enumerate() {
            if o.class != "DecalComponent" || o.bool("bVisible") == Some(false) || o.bool("bHiddenInGame") == Some(true) {
                continue;
            }
            let Some(path) = o.get("DecalMaterial").and_then(|v| world.ref_path(ci, v)) else { continue };
            let Some(material) = self.material(a, &path) else { continue };
            let to_world = world.component_world(ci, &none).matrix();
            self.decals.push(Decal { material, to_world, component: ci });
        }
        // a stable order (the original sorts by SortOrder, all 0 here)
        self.decals.sort_by_key(|d| d.component);
    }

    /// Draws the decals over the GBuffer (SceneDepthTexture must be set).
    #[allow(clippy::too_many_arguments)]
    pub fn decal_pass(
        &mut self,
        enc: &mut wgpu::CommandEncoder,
        t: &Targets,
        view: &wgpu::Buffer,
        translated_world_to_clip: Mat4,
        world_to_clip: Mat4,
        proj: Mat4,
        pre_view_translation: Vec3,
        camera: Vec3,
        near: f32,
    ) {
        if self.decals.is_empty() {
            return;
        }
        let cube = self.cube();
        let mut items = Vec::new();
        for i in 0..self.decals.len() {
            let (mat, c2w) = (self.decals[i].material, self.decals[i].to_world);
            let Some(prog) = self.material_program_vf(mat, None, "FDeferredDecalVS", Some("FDeferredDecalPS")) else { continue };
            // FUN_0102f8d0: FrustumComponentToClip
            let to_clip = translated_world_to_clip * Mat4::from_translation(pre_view_translation) * c2w;
            // FDeferredDecalPS::SetParameters (0x102f3e0): ScreenToDecal =
            // [1 0 0 0; 0 1 0 0; 0 0 P22 1; 0 0 P32 0] * InvViewProj * WorldToComponent
            let ms = Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, proj.z_axis.z, 1.0), Vec4::new(0.0, 0.0, proj.w_axis.z, 0.0));
            let screen_to_decal = c2w.inverse() * world_to_clip.inverse() * ms;
            let consts = vec![
                ("?0x2b4", to_clip.to_cols_array().to_vec()),
                ("ScreenToDecal", screen_to_decal.to_cols_array().to_vec()),
                ("DecalToWorld", c2w.to_cols_array().to_vec()),
            ];
            // inside the box: its radius is the scaled unit cube's half diagonal
            let radius = (c2w.x_axis.truncate().length_squared() + c2w.y_axis.truncate().length_squared() + c2w.z_axis.truncate().length_squared()).sqrt();
            let centre = c2w.w_axis.truncate();
            let inside = camera.distance(centre) < near * 2.0 + radius * 1.05;
            let key = PipeKey {
                vertex: vec![wgpu::VertexBufferLayout {
                    array_stride: 16,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 0 }],
                }],
                colors: vec![SCENE_COLOR, GBUFFER_A, GBUFFER_8, GBUFFER_C, GBUFFER_8],
                depth: None,
                states: States {
                    cull: if std::env::var_os("APOLLO_DECAL_NOCULL").is_some() { None } else { Some(if inside { wgpu::Face::Front } else { wgpu::Face::Back }) },
                    front_ccw: true,
                    depth_write: false,
                    depth_compare: wgpu::CompareFunction::Always,
                    // FUN_0102c520: DBM_Translucent picks the set by the decal's bHasNormal
                    target_blends: if self.gpu_materials[mat].instance.base.has_normal { TargetBlends::DecalTranslucentNormal } else { TargetBlends::DecalTranslucent },
                    ..Default::default()
                },
                topology: wgpu::PrimitiveTopology::TriangleList,
            };
            let pipe = prog.pipeline(&self.gpu, &key);
            let prim = self.white_buffer();
            let groups = self.bind_groups_with(&prog, mat, view, &prim, &consts);
            items.push((pipe, groups));
        }
        if std::env::var_os("APOLLO_DECAL_DEBUG").is_some() {
            eprintln!("decal pass: {} draws of {}", items.len(), self.decals.len());
        }
        let views: Vec<wgpu::TextureView> = std::iter::once(&t.scene_color).chain(t.gbuffer[..4].iter()).map(|x| x.create_view(&Default::default())).collect();
        let atts: Vec<Option<wgpu::RenderPassColorAttachment>> = views
            .iter()
            .map(|v| {
                Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })
            })
            .collect();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("DeferredDecals"),
            color_attachments: &atts,
            depth_stencil_attachment: None,
            timestamp_writes: crate::gpu::stamp("decals"),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for (pipe, groups) in &items {
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &groups[0], &[]);
            pass.set_bind_group(1, &groups[1], &[]);
            pass.set_vertex_buffer(0, cube.slice(..));
            pass.draw(0..36, 0..1);
        }
    }

    /// The unit cube, 36 vertices (float4 positions), faces counter-clockwise
    /// seen from outside.
    fn cube(&self) -> wgpu::Buffer {
        const F: [[[f32; 3]; 4]; 6] = [
            [[1.0, -1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0], [1.0, -1.0, 1.0]],
            [[-1.0, 1.0, -1.0], [-1.0, -1.0, -1.0], [-1.0, -1.0, 1.0], [-1.0, 1.0, 1.0]],
            [[1.0, 1.0, -1.0], [-1.0, 1.0, -1.0], [-1.0, 1.0, 1.0], [1.0, 1.0, 1.0]],
            [[-1.0, -1.0, -1.0], [1.0, -1.0, -1.0], [1.0, -1.0, 1.0], [-1.0, -1.0, 1.0]],
            [[-1.0, -1.0, 1.0], [1.0, -1.0, 1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0]],
            [[-1.0, 1.0, -1.0], [1.0, 1.0, -1.0], [1.0, -1.0, -1.0], [-1.0, -1.0, -1.0]],
        ];
        let mut v: Vec<f32> = Vec::new();
        for f in F {
            for i in [0, 1, 2, 0, 2, 3] {
                v.extend(f[i]);
                v.push(1.0);
            }
        }
        self.gpu.frame_buffer("decal cube", bytemuck::cast_slice(&v), wgpu::BufferUsages::VERTEX)
    }
}
