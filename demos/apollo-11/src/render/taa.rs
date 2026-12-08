//! Temporal AA as the demo runs it (AddTemporalAA 0x1038aa0, pass Process
//! 0x105f250, r.PostProcessAAQuality 4): FPostProcessTonemapVS (exposure) with
//! FPostProcessTemporalAAPS10 over static pixels (stencil 0; this scene draws
//! no velocity), history from the previous frame, reset on camera cuts.
//!
//! - Jitter (FSceneRenderer view setup 0x100c270): r.TemporalAASamples 2 in
//!   the device profile alternates (-0.5, 0) and (0, +0.5) pixels; the
//!   projection's M[2][0], M[2][1] get 2 * jitter / view size.
//! - Weights (0x1079e60): for the 3x3 offsets d = offset - (jx * 0.5,
//!   jy * -0.5), exp(-2.29 * |d * s|^2) and the low-pass exp(-2.29 *
//!   |d * s / 4|^2), s = 1 + r.TemporalAASharpness / 2 = 1, normalized.
//! - CameraMotion (FCameraMotionParameters::Set, 0x102b8a0): the shader
//!   evaluates the camera velocity in clip units from the pixel's UV (u, v)
//!   and device depth z as -2 * NX / D and 2 * NY / D with D linear and NX,
//!   NY quadratic in (u, v, z); the coefficients come from
//!   K = PrevViewProj * InvViewProj * A, A taking (u, v, z, 1) to clip space
//!   (both matrices without jitter).

use glam::{DMat4, DVec4, Mat4};

use super::global::{self, Dummies, GlobalProgram, Inputs};
use super::program::{PipeKey, States};
use crate::gpu::Gpu;
use crate::ue::global::GlobalShaders;

/// r.TemporalAASamples 2 (device profile) sample positions in pixels.
const SAMPLES: [[f32; 2]; 2] = [[-0.5, 0.0], [0.0, 0.5]];
const OFFSETS: [[f32; 2]; 9] = [[-1.0, -1.0], [0.0, -1.0], [1.0, -1.0], [-1.0, 0.0], [0.0, 0.0], [1.0, 0.0], [-1.0, 1.0], [0.0, 1.0], [1.0, 1.0]];

pub struct Taa {
    prog: GlobalProgram,
    rect: wgpu::Buffer,
    point: wgpu::Sampler,
    linear: wgpu::Sampler,
    history: Vec<wgpu::Texture>,
    index: usize,
    size: (u32, u32),
    /// unjittered world-to-clip of the previous frame
    prev_view_proj: Option<DMat4>,
    sample: usize,
    pub valid: bool,
}

impl Taa {
    pub fn new(gpu: &Gpu, g: &GlobalShaders) -> Result<Taa, String> {
        Ok(Taa {
            prog: GlobalProgram::new(gpu, g, "FPostProcessTonemapVS", Some("FPostProcessTemporalAAPS10"))?,
            rect: global::rect_buffer(gpu),
            point: gpu.device.create_sampler(&Default::default()),
            linear: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            history: Vec::new(),
            index: 0,
            size: (0, 0),
            prev_view_proj: None,
            sample: 0,
            valid: false,
        })
    }

    /// This frame's jitter in pixels (advances the sample index).
    pub fn next_jitter(&mut self) -> [f32; 2] {
        self.sample = (self.sample + 1) % SAMPLES.len();
        SAMPLES[self.sample]
    }

    /// Projection offset (added to M[2][0], M[2][1]) for a jitter.
    pub fn clip_offset(j: [f32; 2], w: u32, h: u32) -> [f32; 2] {
        [j[0] * 2.0 / w as f32, j[1] * 2.0 / h as f32]
    }

    fn weights(j: [f32; 2]) -> ([f32; 36], [f32; 36]) {
        let (jx, jy) = (j[0] * 0.5, j[1] * -0.5);
        let s = 1.0;
        let mut w = [0.0f32; 9];
        let mut l = [0.0f32; 9];
        for (i, o) in OFFSETS.iter().enumerate() {
            let (dx, dy) = ((o[0] - jx) * s, (o[1] - jy) * s);
            w[i] = (-2.29 * (dx * dx + dy * dy)).exp();
            let (lx, ly) = (dx * 0.25, dy * 0.25);
            l[i] = (-2.29 * (lx * lx + ly * ly)).exp();
        }
        let (sw, sl): (f32, f32) = (w.iter().sum(), l.iter().sum());
        let mut a = [0.0; 36];
        let mut b = [0.0; 36];
        for i in 0..9 {
            a[i * 4] = w[i] / sw;
            b[i * 4] = l[i] / sl;
        }
        (a, b)
    }

    /// CameraMotion[5] from the unjittered current and previous view-projections.
    fn camera_motion(cur: DMat4, prev: DMat4) -> [f32; 20] {
        // A: (u, v, z, 1) -> clip (2u - 1, 1 - 2v, z, 1)
        let a = DMat4::from_cols(
            DVec4::new(2.0, 0.0, 0.0, 0.0),
            DVec4::new(0.0, -2.0, 0.0, 0.0),
            DVec4::new(0.0, 0.0, 1.0, 0.0),
            DVec4::new(-1.0, 1.0, 0.0, 1.0),
        );
        let k = prev * cur.inverse() * a;
        // rows of K: coefficients of P.x, P.y, P.w in (u, v, z, 1)
        let row = |r: usize| DVec4::new(k.x_axis[r], k.y_axis[r], k.z_axis[r], k.w_axis[r]);
        let (x, y, w) = (row(0), row(1), row(3));
        let m = [
            // [18] D = w . (u, v, z, 1)
            w.x, w.y, w.z, w.w,
            // [19] NX: u * (c.x v + c.y z + c.z) + c.w v
            -w.y, -w.z, x.x * 0.5 - w.w + w.x * 0.5, x.y * 0.5 + w.y * 0.5,
            // [20] NX: + c.x u^2 + c.y z + c.z
            -w.x, x.z * 0.5 + w.z * 0.5, x.w * 0.5 + w.w * 0.5, 0.0,
            // [21] NY: v * (c.x u + c.y z + c.z) + c.w u
            -w.x, -w.z, w.y * 0.5 - w.w - y.y * 0.5, w.x * 0.5 - y.x * 0.5,
            // [22] NY: + c.x v^2 + c.y z + c.z
            -w.y, w.z * 0.5 - y.z * 0.5, w.w * 0.5 - y.w * 0.5, 0.0,
        ];
        m.map(|v| v as f32)
    }

    fn ensure(&mut self, gpu: &Gpu, w: u32, h: u32) {
        if self.size == (w, h) && !self.history.is_empty() {
            return;
        }
        self.size = (w, h);
        self.valid = false;
        self.history = (0..2)
            .map(|_| {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("TemporalAAHistory"),
                    size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: super::SCENE_COLOR,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
            })
            .collect();
    }

    /// Resolves `scene_color` into the new history; returns it (the post
    /// chain's input). `cut`: camera cut (no history).
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        scene_color: &wgpu::TextureView,
        scene_depth: &wgpu::TextureView,
        eye: &wgpu::TextureView,
        jitter: [f32; 2],
        view_proj: Mat4,
        cut: bool,
        size: (u32, u32),
        missing: &mut Vec<String>,
    ) -> wgpu::TextureView {
        self.ensure(gpu, size.0, size.1);
        let cur = view_proj.as_dmat4();
        let prev = if cut || !self.valid { cur } else { self.prev_view_proj.unwrap_or(cur) };
        self.prev_view_proj = Some(cur);
        let (w, h) = (size.0 as f32, size.1 as f32);
        let (sw, lw) = Self::weights(jitter);
        let cm = Self::camera_motion(cur, prev);
        let out_i = 1 - self.index;
        let hist_view = self.history[self.index].create_view(&Default::default());
        // no history (start, camera cut): the current frame stands in
        let history = if cut || !self.valid { scene_color } else { &hist_view };
        let black = dummies.view(gpu, "texture_2d<f32>");
        let rect_ub = gpu.frame_uniform("DrawRectangle", &global::draw_rect_params(0.0, 0.0, w, h, 0.0, 0.0, w, h, (w, h), (w, h)));
        let mm = [0.5 / w, 0.5 / h, (w - 0.5) / w, (h - 0.5) / h];
        let sz = [w, h, 1.0 / w, 1.0 / h];
        let inp = Inputs::new()
            .ub("FDrawRectangleParameters", &rect_ub)
            .tex("EyeAdaptation", eye)
            .ts("SceneDepthTexture", scene_depth, &self.point)
            .ts("PostprocessInput0", scene_color, &self.point)
            .ts("PostprocessInput1", history, &self.linear)
            .ts("PostprocessInput3", &black, &self.point)
            .c("ViewportSize", &sz)
            .c("ViewportRect", &[0.0, 0.0, w, h])
            .c("ScreenPosToPixel", &[w * 0.5, -h * 0.5, w * 0.5 - 0.5, h * 0.5 - 0.5])
            .c("PostprocessInput0Size", &sz)
            .c("PostprocessInput0MinMax", &mm)
            .c("PostprocessInput1Size", &sz)
            .c("PostprocessInput1MinMax", &mm)
            .c("PostprocessInput3Size", &sz)
            .c("SampleWeights", &sw)
            .c("LowpassWeights", &lw)
            .c("CameraMotion", &cm)
            .c("GrainRandomFull", &[0.0, 0.0, 0.0, 0.0]);
        let groups = self.prog.bind(gpu, dummies, &inp, missing);
        let key = PipeKey {
            vertex: global::rect_layout(),
            colors: vec![super::SCENE_COLOR],
            depth: None,
            states: States { cull: None, depth_write: false, depth_compare: wgpu::CompareFunction::Always, ..Default::default() },
            topology: wgpu::PrimitiveTopology::TriangleStrip,
        };
        let pipe = self.prog.prog.pipeline(gpu, &key);
        let out = self.history[out_i].create_view(&Default::default());
        {
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("TemporalAA"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: crate::gpu::stamp("TAA"),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            p.set_pipeline(&pipe);
            p.set_bind_group(0, &groups[0], &[]);
            p.set_bind_group(1, &groups[1], &[]);
            p.set_vertex_buffer(0, self.rect.slice(..));
            p.draw(0..4, 0..1);
        }
        self.index = out_i;
        self.valid = true;
        out
    }
}
