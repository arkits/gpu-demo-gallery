//! Camera motion blur as the demo runs it, after temporal AA
//! (AddPostProcessingPasses 0x103cee0, enabled by 0x1025ff0: SM5, the
//! MotionBlur show flag, MotionBlurAmount and MotionBlurMax above 0.001,
//! r.MotionBlurQuality > 0, no camera cut). The scene draws no velocity (the
//! velocity target is cleared to 0), so every pixel takes the camera's motion
//! from its depth.
//!
//! 1. FRCPassPostProcessMotionBlurSetup (Process 0x105e190): velocity, scene
//!    colour and depth to half resolution; two targets (velocity, colour with
//!    linear depth in w). Point/clamp samplers. VelocityScale (0x107f100).
//! 2. QuarterResVelocity: FRCPassPostProcessDownsample quality 0 of the half
//!    velocity.
//! 3. r.MotionBlurSoftEdgeSize 1: Gaussian VelocityBlurX/Y (0x1046e20, the
//!    bloom's blur) of the quarter velocity.
//! 4. FRCPassPostProcessMotionBlur (Process 0x105db60, quality 4 -> PS4,
//!    parameters 0x1079500): Input0 the half colour, Input1 the soft-edge
//!    velocity, Input2 the half velocity; point sampling with border
//!    addressing. PrevViewProjMatrix = T(ViewOrigin - PrevViewOrigin) *
//!    PrevViewRotationProjMatrix (show flag CameraInterpolation),
//!    TextureViewMad maps the view rect inset by a texel to 0..1,
//!    MotionBlurParameters = (s / m, -s / m * h / w, 2m, -2m * w / h) with
//!    s = 0.5 * MotionBlurTimeScale * MotionBlurAmount, m = MotionBlurMax / 100.
//! 5. FRCPassPostProcessMotionBlurRecombine (Process 0x105de40): the full
//!    colour under the blurred half, bilinear with border addressing.
//!
//! MotionBlurTimeScale (view setup 0x100c270) = 1 / (max(dt, 0.00833) * 30).

use glam::{Mat4, Vec3};

use super::bloom::{self, Bloom, Target};
use super::global::{Dummies, GlobalProgram, Inputs};
use super::post::PostSettings;
use super::program::{PipeKey, States};
use crate::gpu::Gpu;
use crate::ue::global::GlobalShaders;

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

struct Targets {
    w: u32,
    h: u32,
    half_velocity: Target,
    half_color: Target,
    quarter: Target,
    blur_x: Target,
    blur_y: Target,
    blurred: Target,
    out: Target,
}

pub struct MotionBlur {
    setup: GlobalProgram,
    down: GlobalProgram,
    blur: GlobalProgram,
    recombine: GlobalProgram,
    point_clamp: wgpu::Sampler,
    point_border: wgpu::Sampler,
    linear_border: wgpu::Sampler,
    t: Option<Targets>,
    /// previous frame's jittered translated view-projection and view origin
    prev: Option<(Mat4, Vec3)>,
}

/// r.MotionBlurSoftEdgeSize (cvars.json).
const SOFT_EDGE_SIZE: f32 = 1.0;

impl MotionBlur {
    pub fn new(gpu: &Gpu, g: &GlobalShaders) -> Result<MotionBlur, String> {
        let border = gpu.device.features().contains(wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER);
        // WebGPU has no border addressing: clamp there
        let am = if border { wgpu::AddressMode::ClampToBorder } else { wgpu::AddressMode::ClampToEdge };
        let s = |filter| {
            gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: am,
                address_mode_v: am,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: filter,
                min_filter: filter,
                border_color: border.then_some(wgpu::SamplerBorderColor::TransparentBlack),
                ..Default::default()
            })
        };
        Ok(MotionBlur {
            setup: GlobalProgram::new(gpu, g, "FPostProcessVS", Some("FPostProcessMotionBlurSetupPS"))?,
            down: GlobalProgram::new(gpu, g, "FPostProcessDownsampleVS", Some("FPostProcessDownsamplePS0"))?,
            blur: GlobalProgram::new(gpu, g, "FPostProcessVS", Some("FPostProcessMotionBlurPS4"))?,
            recombine: GlobalProgram::new(gpu, g, "FPostProcessVS", Some("FPostProcessMotionBlurRecombinePS"))?,
            point_clamp: gpu.device.create_sampler(&Default::default()),
            point_border: s(wgpu::FilterMode::Nearest),
            linear_border: s(wgpu::FilterMode::Linear),
            t: None,
            prev: None,
        })
    }

    /// Whether the passes run (0x1025ff0; the rest of its conditions hold here).
    pub fn enabled(s: &PostSettings) -> bool {
        s.f("MotionBlurAmount") > 0.001 && s.f("MotionBlurMax") > 0.001 && std::env::var_os("APOLLO_NO_MOTION_BLUR").is_none()
    }

    fn targets(&mut self, gpu: &Gpu, w: u32, h: u32) {
        if self.t.as_ref().is_some_and(|t| (t.w, t.h) == (w, h)) {
            return;
        }
        let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
        let (qw, qh) = (hw.div_ceil(2), hh.div_ceil(2));
        // the fast blur (radius >= r.FastBlurThreshold) halves the X pass's width
        let fast = qw as f32 * SOFT_EDGE_SIZE * 0.02 >= 7.0;
        let xw = if fast { qw.div_ceil(2) } else { qw };
        let yw = if fast { xw * 2 } else { xw };
        let mk = |label, w, h| bloom::target(gpu, label, w, h, FORMAT, false);
        self.t = Some(Targets {
            w,
            h,
            half_velocity: mk("MotionBlurSetup0", hw, hh),
            half_color: mk("MotionBlurSetup1", hw, hh),
            quarter: mk("QuarterResVelocity", qw, qh),
            blur_x: mk("VelocityBlurX", xw, qh),
            blur_y: mk("VelocityBlurY", yw, qh),
            blurred: mk("MotionBlur", hw, hh),
            out: mk("MotionBlurRecombine", w, h),
        });
    }

    /// A camera cut: no blur this frame; the next one measures from here.
    pub fn cut(&mut self, twc: Mat4, origin: Vec3) {
        self.prev = Some((twc, origin));
    }

    /// Blurs `scene_color` (view size `size`); returns the recombined colour.
    /// `twc`: this frame's jittered translated world-to-clip; `origin`: the
    /// view origin; `dt`: the world's delta time.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        bl: &Bloom,
        s: &PostSettings,
        view_ub: &wgpu::Buffer,
        scene_color: &wgpu::TextureView,
        scene_depth: &wgpu::TextureView,
        twc: Mat4,
        origin: Vec3,
        dt: f32,
        size: (u32, u32),
        missing: &mut Vec<String>,
    ) -> wgpu::TextureView {
        let (prev_twc, mut prev_origin) = self.prev.unwrap_or((twc, origin));
        // debug: pretend the camera moved this far (world units, X) since last frame
        if let Some(d) = std::env::var("APOLLO_MB_TEST").ok().and_then(|v| v.parse::<f32>().ok()) {
            prev_origin.x += d;
        }
        self.prev = Some((twc, origin));
        self.targets(gpu, size.0, size.1);
        let t = self.t.take().unwrap();
        let (w, h) = (size.0 as f32, size.1 as f32);
        let half = (t.half_color.w as f32, t.half_color.h as f32);
        let time_scale = 1.0 / (dt.max(0.00833) * 30.0);
        let m = s.f("MotionBlurMax") * 0.01;
        let sm = 0.5 * time_scale * s.f("MotionBlurAmount") / m;
        let full = (w, h);
        let black = dummies.view(gpu, "texture_2d<f32>");

        // 1. setup: two targets
        // Input0: the (cleared) full-size velocity target
        let inp = Bloom::pp(Inputs::new(), "PostprocessInput0", full, full, half)
            .ts("PostprocessInput0", &black, &self.point_clamp)
            .ts("PostprocessInput1", scene_color, &self.point_clamp)
            .c("PostprocessInput1Size", &[w, h, 1.0 / w, 1.0 / h])
            .ts("PostprocessInput2", scene_depth, &self.point_clamp)
            .c("PostprocessInput2Size", &[w, h, 1.0 / w, 1.0 / h])
            .ub("FViewUniformShaderParameters", view_ub)
            .c("VelocityScale", &[sm, -sm * h / w, 0.0, 0.0]);
        self.draw_mrt(gpu, enc, dummies, bl, &self.setup, inp, &[&t.half_velocity, &t.half_color], [0.0, 0.0, half.0 * 2.0, half.1 * 2.0], full, missing);

        // 2. QuarterResVelocity
        let q = (t.quarter.w as f32, t.quarter.h as f32);
        let inp = Bloom::pp(Inputs::new(), "PostprocessInput0", half, half, q).ts("PostprocessInput0", &t.half_velocity.view, &bl.linear).tex("PostprocessInput0Unknown", &t.half_velocity.view);
        bl.draw(gpu, enc, dummies, &self.down, inp, &t.quarter, [0.0, 0.0, q.0, q.1], [0.0, 0.0, q.0 * 2.0, q.1 * 2.0], half, missing);

        // 3. soft edge
        let fast = t.blur_x.w != t.quarter.w;
        bl.blur_pass(gpu, enc, dummies, &t.quarter, None, &t.blur_x, SOFT_EDGE_SIZE, [1.0; 4], false, fast, missing);
        bl.blur_pass(gpu, enc, dummies, &t.blur_x, None, &t.blur_y, SOFT_EDGE_SIZE, [1.0; 4], true, fast, missing);
        let soft = (t.blur_y.w as f32, t.blur_y.h as f32);

        // 4. the blur
        let prev_vp = prev_twc * Mat4::from_translation(origin - prev_origin);
        let (x0, x1) = (1.0 / w, (w - 1.0) / w);
        let (y0, y1) = (1.0 / h, (h - 1.0) / h);
        let (mx, my) = (1.0 / (x1 - x0), 1.0 / (y1 - y0));
        let inp = Bloom::pp(Inputs::new(), "PostprocessInput0", half, half, half)
            .ts("PostprocessInput0", &t.half_color.view, &self.point_border)
            .ts("PostprocessInput1", &t.blur_y.view, &self.point_border)
            .c("PostprocessInput1Size", &[soft.0, soft.1, 1.0 / soft.0, 1.0 / soft.1])
            .ts("PostprocessInput2", &t.half_velocity.view, &self.point_border)
            .c("PostprocessInput2Size", &[half.0, half.1, 1.0 / half.0, 1.0 / half.1])
            .ub("FViewUniformShaderParameters", view_ub)
            .c("PrevViewProjMatrix", &prev_vp.to_cols_array())
            .c("TextureViewMad", &[mx, my, -x0 * mx, -y0 * my])
            .c("MotionBlurParameters", &[sm, -sm * h / w, 2.0 * m, -2.0 * m * w / h]);
        bl.draw(gpu, enc, dummies, &self.blur, inp, &t.blurred, [0.0, 0.0, half.0, half.1], [0.0, 0.0, half.0, half.1], half, missing);

        // 5. recombine
        let inp = Bloom::pp(Inputs::new(), "PostprocessInput0", full, full, full)
            .ts("PostprocessInput0", scene_color, &self.linear_border)
            .ts("PostprocessInput1", &t.blurred.view, &self.linear_border)
            .c("PostprocessInput1Size", &[half.0, half.1, 1.0 / half.0, 1.0 / half.1]);
        bl.draw(gpu, enc, dummies, &self.recombine, inp, &t.out, [0.0, 0.0, w, h], [0.0, 0.0, w, h], full, missing);
        let out = t.out.view.clone();
        self.t = Some(t);
        out
    }

    /// A full-target rectangle into several targets of one size.
    #[allow(clippy::too_many_arguments)]
    fn draw_mrt(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, dummies: &Dummies, bl: &Bloom, prog: &GlobalProgram, inp: Inputs, outs: &[&Target], src: [f32; 4], tex: (f32, f32), missing: &mut Vec<String>) {
        let (ow, oh) = (outs[0].w as f32, outs[0].h as f32);
        let rect_ub = gpu.frame_uniform("DrawRectangle", &super::global::draw_rect_params(0.0, 0.0, ow, oh, src[0], src[1], src[2], src[3], (ow, oh), tex));
        let inp = inp.ub("FDrawRectangleParameters", &rect_ub);
        let groups = prog.bind(gpu, dummies, &inp, missing);
        let key = PipeKey {
            vertex: super::global::rect_layout(),
            colors: outs.iter().map(|o| o.tex.format()).collect(),
            depth: None,
            states: States { cull: None, depth_write: false, depth_compare: wgpu::CompareFunction::Always, ..Default::default() },
            topology: wgpu::PrimitiveTopology::TriangleStrip,
        };
        let pipe = prog.prog.pipeline(gpu, &key);
        let atts: Vec<_> = outs
            .iter()
            .map(|o| {
                Some(wgpu::RenderPassColorAttachment {
                    view: &o.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })
            })
            .collect();
        let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(&prog.prog.label),
            color_attachments: &atts,
            depth_stencil_attachment: None,
            timestamp_writes: crate::gpu::stamp("motion blur"),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        p.set_pipeline(&pipe);
        p.set_bind_group(0, &groups[0], &[]);
        p.set_bind_group(1, &groups[1], &[]);
        p.set_vertex_buffer(0, bl.rect.slice(..));
        p.draw(0..4, 0..1);
    }
}
