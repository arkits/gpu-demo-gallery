//! One frame of the demo, in the order FDeferredShadingSceneRenderer::Render
//! runs it for this content: base pass, scene depth resolve, per-light
//! shadows + deferred lighting (the sun), post processing.

use glam::{Vec3, Vec4};

use super::global::{Dummies, GlobalProgram};
use super::lighting::{self, DepthCopy, LightParams, LightTargets};
use super::post::{Post, PostSettings};
use super::shadows::{self, CsmSettings, ShadowTargets, ViewFrustum};
use super::view::{self, Camera, ViewParams};
use super::{Renderer, Targets};
use crate::gpu::Gpu;
use crate::scene::World;
use crate::ue::{Assets, Value, global::GlobalShaders};

pub struct Sun {
    pub direction: Vec3,
    pub intensity: f32,
    pub color: Vec3,
    pub min_roughness: f32,
    pub shadow_sharpen: f32,
    pub csm: CsmSettings,
}

impl Sun {
    pub fn from_world(world: &World) -> Option<Sun> {
        let i = world.objects.iter().position(|o| o.class == "DirectionalLightComponent")?;
        let o = &world.objects[i];
        let t = world.component_world(i, &|_, _| None);
        Some(Sun {
            direction: t.rotation * Vec3::X,
            intensity: o.f32("Intensity").unwrap_or(10.0),
            color: Vec3::ONE,
            min_roughness: o.f32("MinRoughness").unwrap_or(0.08),
            shadow_sharpen: o.f32("ShadowSharpen").unwrap_or(0.0),
            csm: CsmSettings {
                radius: o.f32("DynamicShadowDistanceMovableLight").unwrap_or(20000.0),
                cascades: match o.get("DynamicShadowCascades") {
                    Some(Value::Int(i)) => *i as u32,
                    _ => 3,
                },
                distribution_exponent: o.f32("CascadeDistributionExponent").unwrap_or(3.0),
                transition_fraction: o.f32("CascadeTransitionFraction").unwrap_or(0.1),
                shadow_bias: o.f32("ShadowBias").unwrap_or(0.5),
                csm_depth_bias: 20.0,
                transition_scale: 1.0,
            },
        })
    }
}

pub struct Frame {
    pub r: Renderer,
    pub globals: std::rc::Rc<GlobalShaders>,
    pub bloom: super::bloom::Bloom,
    pub taa: super::taa::Taa,
    pub motion_blur: super::motion_blur::MotionBlur,
    /// tonemapper output when the scene colour fringe follows (PF_B8G8R8A8 LDR)
    ldr: Option<wgpu::Texture>,
    /// set by the caller when the camera cut this frame (TAA history reset)
    pub camera_cut: bool,
    last_time: Option<f32>,
    pub dummies: Dummies,
    rect: wgpu::Buffer,
    light: GlobalProgram,
    mark: GlobalProgram,
    shadow_proj: GlobalProgram,
    depth_copy: DepthCopy,
    pub post: Post,
    pub targets: Targets,
    lt: LightTargets,
    pub st: ShadowTargets,
    point: wgpu::Sampler,
    white: wgpu::TextureView,
    view_buf: wgpu::Buffer,
    pub sun: Option<Sun>,
    pub settings: PostSettings,
    lut_view: Option<wgpu::TextureView>,
    lut_weight: f32,
    lut_key: (f32, [f32; 4], [f32; 4]),
    pub exposure: f32,
    pub frame: u32,
    pub missing: Vec<String>,
}

impl Frame {
    pub fn new(gpu: Gpu, a: &Assets, world: &World, w: u32, h: u32, shadow_res: u32) -> Result<Frame, String> {
        let globals = std::rc::Rc::new(GlobalShaders::parse(&a.source.read("Engine/GlobalShaderCache-PCD3D_SM5.bin").ok_or("no global shader cache")?).map_err(|e| e.0)?);
        let mut r = Renderer::new(gpu);
        r.build_scene(a, world);
        r.build_decals(a, world);
        let g = &r.gpu;
        let white_tex = g.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("white"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        g.queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &white_tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &[255, 255, 255, 255],
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        let settings = PostSettings::from_world(world, &|_| None);
        let (lut_view, lut_weight) = match settings.luts.last() {
            Some((p, wgt)) => {
                let view = a.object(p).ok().and_then(|(pk, i)| crate::ue::tex::load(&pk, i).ok()).map(|t| crate::gpu::upload(g, &t, 0).create_view(&Default::default()));
                (view, *wgt)
            }
            None => (None, 0.0),
        };
        Ok(Frame {
            dummies: Dummies::new(g),
            rect: super::global::rect_buffer(g),
            light: GlobalProgram::new(g, &globals, "TDeferredLightVS<false>", Some("TDeferredLightPSfalsefalsefalsefalse"))?,
            mark: GlobalProgram::new(g, &globals, "FShadowProjectionNoTransformVS", None)?,
            // point samplers and gathers only: it reads the shadow depth buffer itself
            shadow_proj: GlobalProgram::new_sampling(g, &globals, "FShadowProjectionNoTransformVS", Some("FShadowProjectionPS5false"), false)?,
            depth_copy: DepthCopy::new(g),
            post: Post::new(g, &globals)?,
            bloom: {
                let mut b = super::bloom::Bloom::new(g, globals.clone())?;
                b.load_bokeh(g, a);
                // a new D3D11 render target reads 0: adaptation starts from the
                // maximum brightness
                b.reset_exposure(g, 0.0);
                b
            },
            last_time: None,
            taa: super::taa::Taa::new(g, &globals)?,
            motion_blur: super::motion_blur::MotionBlur::new(g, &globals)?,
            ldr: None,
            camera_cut: true,
            targets: Targets::new(g, w, h),
            lt: LightTargets::new(g, w, h),
            st: ShadowTargets::new(g, shadow_res),
            point: g.device.create_sampler(&wgpu::SamplerDescriptor::default()),
            white: white_tex.create_view(&Default::default()),
            view_buf: g.uniform("View", &vec![0u8; super::ublayout::VIEW_SIZE]),
            sun: Sun::from_world(world),
            settings,
            lut_view,
            lut_weight,
            lut_key: (-1.0, [0.0; 4], [0.0; 4]),
            exposure: 6.0,
            frame: 0,
            missing: Vec::new(),
            globals,
            r,
        })
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        let g = &self.r.gpu;
        self.targets = Targets::new(g, w, h);
        self.lt = LightTargets::new(g, w, h);
        self.r.scene_depth = None;
    }

    /// Renders the scene for `cam` and post-processes into `out`.
    /// `fade`: camera fade (OverlayColor alpha, black).
    /// `origin`: where the view sits in `out` (letterboxing).
    pub fn render(&mut self, cam: &Camera, time: f32, fade: f32, out: &wgpu::TextureView, out_format: wgpu::TextureFormat, origin: [u32; 2]) {
        self.r.gpu.next_frame();
        let (w, h) = (self.targets.width, self.targets.height);
        let sun_dir = self.sun.as_ref().map_or(Vec3::Z, |s| s.direction);
        let jitter = if std::env::var_os("APOLLO_NO_TAA").is_some() { [0.0, 0.0] } else { self.taa.next_jitter() };
        let mut p = ViewParams {
            width: w,
            height: h,
            buffer_width: w,
            buffer_height: h,
            exposure_scale: 1.0,
            game_time: time,
            real_time: time,
            frame: self.frame,
            sun_direction: -sun_dir,
            sun_color: Vec4::ONE,
            temporal_jitter: [0.0, 0.0],
        };
        // unjittered view-projection for the TAA reprojection
        let view_proj = view::matrices(cam, &p).world_to_clip;
        p.temporal_jitter = super::taa::Taa::clip_offset(jitter, w, h);
        let (vub, vm) = view::view_uniforms(cam, &p, None);
        self.r.gpu.queue.write_buffer(&self.view_buf, 0, &vub);
        let mut enc = self.r.gpu.device.create_command_encoder(&Default::default());
        if let Some(t) = crate::gpu::timing() {
            t.restart();
        }
        self.r.tess.reset(&self.r.gpu);
        let view_buf = self.view_buf.clone();
        let world_to_clip = vm.translated_world_to_clip * glam::Mat4::from_translation(vm.pre_view_translation);
        self.r.base_pass(&mut enc, &self.targets, &view_buf, world_to_clip, vm.pre_view_translation);
        self.depth_copy.run(&self.r.gpu, &mut enc, &self.targets.depth, &self.lt.scene_depth);
        // deferred decals (GBuffer stage) read the scene depth
        // The same view from frame to frame: the bind groups made with it are kept.
        if self.r.scene_depth.is_none() {
            self.r.scene_depth = Some(self.lt.scene_depth.create_view(&Default::default()));
        }
        if std::env::var_os("APOLLO_NO_DECALS").is_none() {
            self.r.decal_pass(&mut enc, &self.targets, &view_buf, vm.translated_world_to_clip, vm.world_to_clip, vm.proj, vm.pre_view_translation, cam.location, cam.near);
        }
        lighting::clear_attenuation(&mut enc, &self.lt);
        let mut missing = std::mem::take(&mut self.missing);
        if let Some(sun) = self.sun.as_ref().filter(|_| std::env::var_os("APOLLO_NO_SUN").is_none()) {
            let rot = cam.view_rotation().inverse();
            let vf = ViewFrustum { origin: cam.location, right: rot.x_axis.truncate(), up: rot.y_axis.truncate(), forward: rot.z_axis.truncate(), m00: vm.proj.x_axis.x, m11: vm.proj.y_axis.y, near: cam.near };
            let cascades = shadows::cascades(&sun.csm, &vf, sun.direction, self.st.size);
            let inv = vm.translated_world_to_clip.inverse();
            let sharpen = sun.shadow_sharpen;
            let stop: Option<usize> = std::env::var("APOLLO_STOP_CASCADE").ok().and_then(|v| v.parse().ok());
            // the cascades draw the same patches with the same factors
            self.r.tess.share(std::env::var_os("APOLLO_NO_TESS_SHARE").is_none());
            for (ci, c) in cascades.iter().enumerate() {
                if stop.is_some_and(|k| ci > k) {
                    break;
                }
                self.r.shadow_depth(&mut enc, &self.st, c, &view_buf, vm.pre_view_translation);
                shadows::project(&self.r.gpu, &mut enc, &self.mark, &self.shadow_proj, &self.dummies, &self.targets, &self.lt, &self.st, c, &view_buf, vm.proj, inv, vm.pre_view_translation, sharpen, &self.point, &mut missing);
            }
            self.r.tess.share(false);
            let light = LightParams {
                position: Vec3::ZERO,
                inv_radius: 0.0,
                color: sun.color * sun.intensity,
                falloff_exponent: 0.0,
                direction: -sun.direction,
                spot_angles: [0.0, 0.0],
                source_radius: 0.0,
                source_length: 0.0,
                min_roughness: sun.min_roughness,
                distance_fade_mad: [0.0, 0.0],
                shadow_map_channel_mask: Vec4::ZERO,
            };
            lighting::directional_light(&self.r.gpu, &mut enc, &self.light, &self.dummies, &self.rect, &self.targets, &self.lt, &view_buf, &light, &self.point, &self.white, &mut missing);
        }
        // colour grading LUT (rebuilt when its inputs change: camera fades)
        let overlay = [0.0, 0.0, 0.0, fade.clamp(0.0, 1.0)];
        let key = (self.lut_weight, [1.0; 4], overlay);
        if key != self.lut_key {
            self.post.combine_luts(&self.r.gpu, &mut enc, &self.dummies, self.lut_view.as_ref(), self.lut_weight, Vec4::ONE, Vec4::from(overlay), &mut missing);
            self.lut_key = key;
        }
        let mut scv = self.targets.scene_color.create_view(&Default::default());
        if std::env::var_os("APOLLO_NO_TAA").is_none() {
            // TemporalAA reads last frame's exposure (it runs before eye adaptation)
            let eye = self.bloom.eye_view();
            let depth = self.lt.scene_depth.create_view(&Default::default());
            scv = self.taa.run(&self.r.gpu, &mut enc, &self.dummies, &scv, &depth, &eye, jitter, view_proj, self.camera_cut, (w, h), &mut missing);
        }
        let cut = self.camera_cut;
        self.camera_cut = false;
        // the world's delta time (FSceneViewFamily::DeltaWorldTime)
        let dt = self.last_time.map_or(0.0, |l| (time - l).clamp(0.0, 0.1));
        self.last_time = Some(time);
        if super::motion_blur::MotionBlur::enabled(&self.settings) {
            if cut {
                self.motion_blur.cut(vm.translated_world_to_clip, vm.view_origin);
            } else {
                let depth = self.lt.scene_depth.create_view(&Default::default());
                scv = self.motion_blur.run(&self.r.gpu, &mut enc, &self.dummies, &self.bloom, &self.settings, &view_buf, &scv, &depth, vm.translated_world_to_clip, vm.view_origin, dt, (w, h), &mut missing);
            }
        }
        let bloom = if std::env::var_os("APOLLO_NO_BLOOM").is_some() { None } else { self.bloom.run(&self.r.gpu, &mut enc, &self.dummies, &self.settings, &scv, (w, h), dt, &mut missing) };
        let eye = self.bloom.eye_view();
        if Post::fringe_enabled(&self.settings) && std::env::var_os("APOLLO_NO_FRINGE").is_none() {
            if self.ldr.as_ref().is_none_or(|t| (t.width(), t.height()) != (w, h)) {
                self.ldr = Some(self.r.gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("Tonemap LDR"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                }));
            }
            let ldr = self.ldr.as_ref().unwrap().create_view(&Default::default());
            self.post.tonemap(&self.r.gpu, &mut enc, &self.dummies, &self.settings, &scv, bloom.as_ref(), &eye, (w, h), &ldr, wgpu::TextureFormat::Rgba8Unorm, [0, 0], self.frame, &mut missing);
            self.post.fringe(&self.r.gpu, &mut enc, &self.dummies, &self.settings, &ldr, (w, h), out, out_format, origin, &mut missing);
        } else {
            self.post.tonemap(&self.r.gpu, &mut enc, &self.dummies, &self.settings, &scv, bloom.as_ref(), &eye, (w, h), out, out_format, origin, self.frame, &mut missing);
        }
        if let Some(t) = crate::gpu::timing() {
            t.resolve(&mut enc);
        }
        self.r.tess.upload(&self.r.gpu);
        self.r.gpu.queue.submit([enc.finish()]);
        missing.sort();
        missing.dedup();
        self.missing = missing;
        self.frame += 1;
    }
}
