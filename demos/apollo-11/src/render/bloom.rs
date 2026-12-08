//! Eye adaptation (histogram) and bloom, as AddPostProcessingPasses (0x103cee0)
//! builds them for r.EyeAdaptationQuality 2 and r.BloomQuality 5:
//!
//! - SceneColorHalfRes: FRCPassPostProcessDownsample, quality 1 (DownsamplePS1).
//! - Histogram (Process 0x10433c0): FPostProcessHistogramCS over the half-res
//!   view, 32x32 texels per 4x4-thread group, into a 16 x groups RGBA16F texture;
//!   HistogramReduce (0x1043580) to 16x2 RGBA32F, its second row carrying last
//!   frame's exposure; EyeAdaptation (0x10427e0) into the view's 1x1 R32F
//!   target. EyeAdaptationParams are ComputeEyeAdaptationParamsValue (0x10391b0).
//! - Bloom (RenderBloom 0x1036a30): BloomSetup (threshold, scaled by the
//!   exposure) on the half-res colour, four further downsamples, then per stage
//!   (Bloom5 on the smallest .. Bloom1 on the setup output) a separable Gaussian
//!   (FRCPassPostProcessWeightedSampleSum, Process 0x1062f70) adding the
//!   previous stage, tint * 1/5.

use std::cell::RefCell;
use std::collections::HashMap;

use super::global::{self, Dummies, GlobalCompute, GlobalProgram, Inputs};
use super::post::PostSettings;
use super::program::{PipeKey, States};
use crate::gpu::Gpu;
use crate::ue::global::GlobalShaders;

/// FPostProcessSettings::LensFlareTints defaults (0x94c690): colour, and in
/// .w the flare's position along the axis through the centre.
const LENS_FLARE_TINTS: [[f32; 4]; 8] = [
    [1.0, 0.8, 0.4, 0.6],
    [1.0, 1.0, 0.6, 0.53],
    [0.8, 0.8, 1.0, 0.46],
    [0.5, 1.0, 0.4, 0.39],
    [0.5, 0.8, 1.0, 0.31],
    [0.9, 1.0, 0.8, 0.27],
    [1.0, 0.8, 0.4, 0.22],
    [0.9, 0.7, 0.7, 0.15],
];

/// FRCPassPostProcessWeightedSampleSum maximum samples at SM5.
const MAX_SAMPLES: usize = 32;
/// r.FastBlurThreshold default.
const FAST_BLUR_THRESHOLD: f32 = 7.0;

#[derive(Clone)]
pub(super) struct Target {
    pub tex: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub w: u32,
    pub h: u32,
}

pub(super) fn target(gpu: &Gpu, label: &str, w: u32, h: u32, format: wgpu::TextureFormat, storage: bool) -> Target {
    let mut usage = wgpu::TextureUsages::TEXTURE_BINDING;
    usage |= if storage { wgpu::TextureUsages::STORAGE_BINDING } else { wgpu::TextureUsages::RENDER_ATTACHMENT };
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    Target { tex, view, w: w.max(1), h: h.max(1) }
}

/// Render targets of one view size.
struct Targets {
    w: u32,
    h: u32,
    half: Target,
    setup: Target,
    /// BloomDownsample1..4
    down: Vec<Target>,
    histogram: Target,
    groups: (u32, u32),
    reduce: Target,
}

/// 1D Gaussian kernel (0x1055260): bilinear pairs, (offset, weight), normalized.
pub fn gaussian_kernel(radius: f32) -> Vec<(f32, f32)> {
    let max = (MAX_SAMPLES - 1) as f32;
    let clamped = radius.clamp(1e-5, max);
    let r = (clamped.ceil() as i32).min(MAX_SAMPLES as i32 - 1);
    let w = |x: i32| (-(x * x) as f32 / (2.0 * clamped)).exp();
    let mut out = Vec::new();
    let mut sum = 0.0;
    let mut i = -r;
    while i <= r {
        let w0 = w(i);
        let w1 = if i != r { w(i + 1) } else { 0.0 };
        let t = w0 + w1;
        out.push((i as f32 + w1 / t, t));
        sum += t;
        i += 2;
    }
    for o in &mut out {
        o.1 /= sum;
    }
    out
}

pub struct Bloom {
    downsample: GlobalProgram,
    setup: GlobalProgram,
    histogram: GlobalCompute,
    reduce: GlobalProgram,
    eye_adapt: GlobalProgram,
    filters: RefCell<HashMap<(usize, u32), std::rc::Rc<GlobalProgram>>>,
    lens_blur: GlobalProgram,
    flare_base: GlobalProgram,
    flares: GlobalProgram,
    /// GEngine->DefaultBokehTexture (LensFlareBokehShape unset)
    bokeh: Option<wgpu::TextureView>,
    pub(super) rect: wgpu::Buffer,
    pub(super) linear: wgpu::Sampler,
    pub(super) point: wgpu::Sampler,
    format: wgpu::TextureFormat,
    t: Option<Targets>,
    /// blur outputs by (width, height, stage * 2 + pass)
    pool: HashMap<(u32, u32, usize), Target>,
    /// eye adaptation targets: written this frame, read next (the original
    /// keeps one and reads the old value through the reduce pass)
    pub eye: [wgpu::Texture; 2],
    pub eye_index: usize,
    pub(super) globals: std::rc::Rc<GlobalShaders>,
}

impl Bloom {
    pub fn new(gpu: &Gpu, g: std::rc::Rc<GlobalShaders>) -> Result<Bloom, String> {
        let link = Default::default();
        // PF_FloatRGB (R11G11B10) when renderable, else half floats
        let format = if gpu.device.features().contains(wgpu::Features::RG11B10UFLOAT_RENDERABLE) {
            wgpu::TextureFormat::Rg11b10Ufloat
        } else {
            wgpu::TextureFormat::Rgba16Float
        };
        let eye = |label| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        Ok(Bloom {
            downsample: GlobalProgram::new(gpu, &g, "FPostProcessDownsampleVS", Some("FPostProcessDownsamplePS1"))?,
            setup: GlobalProgram::new(gpu, &g, "FPostProcessBloomSetupVS", Some("FPostProcessBloomSetupPS"))?,
            histogram: GlobalCompute::new(gpu, &g, "FPostProcessHistogramCS", &link)?,
            reduce: GlobalProgram::new(gpu, &g, "FPostProcessVS", Some("FPostProcessHistogramReducePS"))?,
            eye_adapt: GlobalProgram::new(gpu, &g, "FPostProcessVS", Some("FPostProcessEyeAdaptationPS"))?,
            filters: Default::default(),
            lens_blur: GlobalProgram::new(gpu, &g, "FPostProcessLensBlurVS", Some("FPostProcessLensBlurPS"))?,
            flare_base: GlobalProgram::new(gpu, &g, "FPostProcessVS", Some("FPostProcessLensFlareBasePS"))?,
            flares: GlobalProgram::new(gpu, &g, "FPostProcessVS", Some("FPostProcessLensFlaresPS"))?,
            bokeh: None,
            rect: global::rect_buffer(gpu),
            linear: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            point: gpu.device.create_sampler(&Default::default()),
            format,
            t: None,
            pool: HashMap::new(),
            eye: [eye("EyeAdaptation A"), eye("EyeAdaptation B")],
            eye_index: 0,
            globals: g,
        })
    }

    /// Loads the default bokeh shape (BaseEngine.ini DefaultBokehTextureName).
    pub fn load_bokeh(&mut self, gpu: &Gpu, a: &crate::ue::Assets) {
        self.bokeh = a
            .object("/Engine/EngineMaterials/DefaultBokeh.DefaultBokeh")
            .ok()
            .and_then(|(p, i)| crate::ue::tex::load(&p, i).ok())
            .map(|t| crate::gpu::upload(gpu, &t, 0).create_view(&Default::default()));
    }

    /// The exposure target the tonemapper and bloom setup read this frame.
    pub fn eye_view(&self) -> wgpu::TextureView {
        self.eye[self.eye_index].create_view(&Default::default())
    }

    /// Reads the current exposure (checks).
    pub fn read_exposure(&self, gpu: &Gpu) -> f32 {
        let b = gpu.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 256, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut e = gpu.device.create_command_encoder(&Default::default());
        e.copy_texture_to_buffer(
            self.eye[self.eye_index].as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &b, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: Some(1) } },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        gpu.queue.submit([e.finish()]);
        b.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let v = f32::from_le_bytes(b.slice(..).get_mapped_range().unwrap()[..4].try_into().unwrap());
        v
    }

    /// Sets both exposure targets (start of the sequence).
    pub fn reset_exposure(&self, gpu: &Gpu, exposure: f32) {
        for t in &self.eye {
            gpu.queue.write_texture(
                t.as_image_copy(),
                bytemuck::bytes_of(&exposure),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4), rows_per_image: Some(1) },
                wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            );
        }
    }

    fn targets(&mut self, gpu: &Gpu, w: u32, h: u32) {
        if self.t.as_ref().is_some_and(|t| t.w == w && t.h == h) {
            return;
        }
        self.pool.clear();
        let f = self.format;
        let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
        let half = target(gpu, "SceneColorHalfRes", hw, hh, f, false);
        let setup = target(gpu, "BloomSetup", hw, hh, f, false);
        let mut down = Vec::new();
        let (mut dw, mut dh) = (hw, hh);
        for i in 1..=4 {
            dw = dw.div_ceil(2);
            dh = dh.div_ceil(2);
            down.push(target(gpu, &format!("BloomDownsample{i}"), dw, dh, f, false));
        }
        // histogram over the half-res view: (extent - 1) / 2 of the full view
        let gx = ((w as i32 - 1) / 2).max(0) as u32;
        let gy = ((h as i32 - 1) / 2).max(0) as u32;
        let groups = (gx.div_ceil(32).max(1), gy.div_ceil(32).max(1));
        let histogram = target(gpu, "Histogram", 16, groups.0 * groups.1, wgpu::TextureFormat::Rgba16Float, true);
        let reduce = target(gpu, "HistogramReduce", 16, 2, wgpu::TextureFormat::Rgba32Float, false);
        self.t = Some(Targets { w, h, half, setup, down, histogram, groups, reduce });
    }

    pub(super) fn filter(&self, gpu: &Gpu, n: usize, combine: u32) -> Result<std::rc::Rc<GlobalProgram>, String> {
        if let Some(p) = self.filters.borrow().get(&(n, combine)) {
            return Ok(p.clone());
        }
        let p = std::rc::Rc::new(GlobalProgram::new(gpu, &self.globals, &format!("TFilterVS<{n}>"), Some(&format!("TFilterPS{n}{combine}")))?);
        self.filters.borrow_mut().insert((n, combine), p.clone());
        Ok(p)
    }

    /// Draws a full-target rectangle with `prog` into `out` (DrawRectangle
    /// from `src` texels of a `tex`-sized input).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        prog: &GlobalProgram,
        inp: Inputs,
        out: &Target,
        dst: [f32; 4],
        src: [f32; 4],
        tex: (f32, f32),
        missing: &mut Vec<String>,
    ) {
        self.draw_ex(gpu, enc, dummies, prog, inp, out, dst, src, tex, None, true, missing);
    }

    /// `draw` with a blend state and clear choice.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_ex(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        prog: &GlobalProgram,
        inp: Inputs,
        out: &Target,
        dst: [f32; 4],
        src: [f32; 4],
        tex: (f32, f32),
        blend: Option<wgpu::BlendState>,
        clear: bool,
        missing: &mut Vec<String>,
    ) {
        let (ow, oh) = (out.w as f32, out.h as f32);
        let rect_ub = gpu.frame_uniform("DrawRectangle", &global::draw_rect_params(dst[0], dst[1], dst[2], dst[3], src[0], src[1], src[2], src[3], (ow, oh), tex));
        let inp = inp.ub("FDrawRectangleParameters", &rect_ub);
        let groups = prog.bind(gpu, dummies, &inp, missing);
        let key = PipeKey {
            vertex: global::rect_layout(),
            colors: vec![out.tex.format()],
            depth: None,
            states: States { cull: None, depth_write: false, depth_compare: wgpu::CompareFunction::Always, blend, ..Default::default() },
            topology: wgpu::PrimitiveTopology::TriangleStrip,
        };
        let pipe = prog.prog.pipeline(gpu, &key);
        let load = if clear { wgpu::LoadOp::Clear(wgpu::Color::BLACK) } else { wgpu::LoadOp::Load };
        let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(&prog.prog.label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &out.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::gpu::stamp("bloom"),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        p.set_pipeline(&pipe);
        p.set_bind_group(0, &groups[0], &[]);
        p.set_bind_group(1, &groups[1], &[]);
        p.set_vertex_buffer(0, self.rect.slice(..));
        p.draw(0..4, 0..1);
    }

    /// FPostProcessPassParameters for one input and a full-target viewport.
    pub(super) fn pp<'a>(inp: Inputs<'a>, name: &'a str, size: (f32, f32), view: (f32, f32), out: (f32, f32)) -> Inputs<'a> {
        let sname: &'a str = Box::leak(format!("{name}Size").into_boxed_str());
        let mname: &'a str = Box::leak(format!("{name}MinMax").into_boxed_str());
        inp.c("ViewportSize", &[out.0, out.1, 1.0 / out.0, 1.0 / out.1])
            .c("ViewportRect", &[0.0, 0.0, out.0, out.1])
            .c("ScreenPosToPixel", &[out.0 * 0.5, -out.1 * 0.5, out.0 * 0.5 - 0.5, out.1 * 0.5 - 0.5])
            .c(sname, &[size.0, size.1, 1.0 / size.0, 1.0 / size.1])
            .c(mname, &[0.5 / size.0, 0.5 / size.1, (view.0 - 0.5) / size.0, (view.1 - 0.5) / size.1])
    }

    /// ComputeEyeAdaptationParamsValue (0x10391b0).
    fn eye_params(s: &PostSettings, dt: f32) -> [f32; 12] {
        let low = s.f("AutoExposureLowPercent").clamp(1.0, 99.0) * 0.01;
        let high = s.f("AutoExposureHighPercent").clamp(1.0, 99.0) * 0.01;
        let max_b = s.f("AutoExposureMaxBrightness");
        let min_b = s.f("AutoExposureMinBrightness").min(max_b);
        let (lmin, lmax) = (s.f("HistogramLogMin"), s.f("HistogramLogMax"));
        let scale = 1.0 / (lmax - lmin);
        [
            low.min(high),
            high,
            min_b,
            max_b,
            2f32.powf(s.f("AutoExposureBias")),
            dt,
            s.f("AutoExposureSpeedUp"),
            s.f("AutoExposureSpeedDown"),
            scale,
            -scale * lmin,
            0.0,
            0.0,
        ]
    }

    /// Runs eye adaptation and bloom for a `w`x`h` SceneColor; returns the
    /// bloom result for the tonemapper.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        s: &PostSettings,
        scene_color: &wgpu::TextureView,
        size: (u32, u32),
        dt: f32,
        missing: &mut Vec<String>,
    ) -> Option<wgpu::TextureView> {
        self.targets(gpu, size.0, size.1);
        let t = self.t.take().unwrap();
        let (w, h) = (size.0 as f32, size.1 as f32);
        let half = (t.half.w as f32, t.half.h as f32);

        // SceneColorHalfRes (0x1042070): half the view rect, floor start, ceil end.
        let inp = Self::pp(Inputs::new(), "PostprocessInput0", (w, h), (w, h), half).ts("PostprocessInput0", scene_color, &self.linear);
        self.draw(gpu, enc, dummies, &self.downsample, inp, &t.half, [0.0, 0.0, half.0, half.1], [0.0, 0.0, half.0 * 2.0, half.1 * 2.0], (w, h), missing);

        // Eye adaptation: histogram, reduce, exposure.
        let ep = Self::eye_params(s, dt);
        if std::env::var_os("APOLLO_EYE_DEBUG").is_some() {
            eprintln!("eye params {ep:?}");
        }
        let prev = self.eye[self.eye_index].create_view(&Default::default());
        let next_i = 1 - self.eye_index;
        let next = Target { tex: self.eye[next_i].clone(), view: self.eye[next_i].create_view(&Default::default()), w: 1, h: 1 };
        let (gx, gy) = t.groups;
        let ext = (((size.0 as i32 - 1) / 2).max(0) as f32, ((size.1 as i32 - 1) / 2).max(0) as f32);
        let inp = Self::pp(Inputs::new(), "PostprocessInput0", half, half, half)
            .tex("PostprocessInput0", &t.half.view)
            .samp("PostprocessInput0Sampler", &self.point)
            .tex("PostprocessInput0Unknown", &t.half.view)
            .storage("HistogramRWTexture", &t.histogram.view)
            .c("HistogramParameters", &[ext.0, ext.1, 0.0, 0.0])
            .c("ThreadGroupCount", &[f32::from_bits(gx), f32::from_bits(gy)])
            .c("LeftTopOffset", &[f32::from_bits(0), f32::from_bits(0)])
            .c("EyeAdaptationParams", &ep);
        let g = self.histogram.bind(gpu, dummies, &inp, missing);
        self.histogram.dispatch(enc, &g, gx, gy, 1);
        let hist = (16.0, (gx * gy) as f32);
        let inp = Self::pp(Inputs::new(), "PostprocessInput0", hist, hist, (16.0, 2.0))
            .ts("PostprocessInput0", &t.histogram.view, &self.point).tex("PostprocessInput0Unknown", &t.histogram.view)
            .c("LoopSize", &[f32::from_bits(gx * gy)])
            .tex("EyeAdaptationTexture", &prev)
            .c("EyeAdapationTemporalParams", &[0.0; 4]);
        self.draw(gpu, enc, dummies, &self.reduce, inp, &t.reduce, [0.0, 0.0, 16.0, 2.0], [0.0, 0.0, 16.0, 0.0], hist, missing);
        let inp = Self::pp(Inputs::new(), "PostprocessInput0", (16.0, 2.0), (16.0, 2.0), (1.0, 1.0))
            .ts("PostprocessInput0", &t.reduce.view, &self.point).tex("PostprocessInput0Unknown", &t.reduce.view)
            .c("EyeAdaptationParams", &ep);
        self.draw(gpu, enc, dummies, &self.eye_adapt, inp, &next, [0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 1.0, 1.0], (1.0, 1.0), missing);
        self.eye_index = next_i;
        let eye = next.view;

        // Bloom setup on the half-res colour, scaled by this frame's exposure.
        let bloom = if s.f("BloomIntensity") > 0.0 {
            let inp = Self::pp(Inputs::new(), "PostprocessInput0", half, half, half)
                .ts("PostprocessInput0", &t.half.view, &self.linear).tex("PostprocessInput0Unknown", &t.half.view)
                .tex("EyeAdaptation", &eye)
                .c("BloomThreshold", &[s.f("BloomThreshold")]);
            self.draw(gpu, enc, dummies, &self.setup, inp, &t.setup, [0.0, 0.0, half.0, half.1], [0.0, 0.0, half.0, half.1], half, missing);
            // BloomDownsample1..4
            let mut src = &t.setup;
            for d in &t.down {
                let (sw, sh) = (src.w as f32, src.h as f32);
                let (dw, dh) = (d.w as f32, d.h as f32);
                let inp = Self::pp(Inputs::new(), "PostprocessInput0", (sw, sh), (sw, sh), (dw, dh)).ts("PostprocessInput0", &src.view, &self.linear).tex("PostprocessInput0Unknown", &src.view);
                self.draw(gpu, enc, dummies, &self.downsample, inp, d, [0.0, 0.0, dw, dh], [0.0, 0.0, dw * 2.0, dh * 2.0], (sw, sh), missing);
                src = d;
            }
            // stages: Bloom5 on d4 .. Bloom1 on the setup output
            let inputs: Vec<&Target> = t.down.iter().rev().chain(std::iter::once(&t.setup)).collect();
            let mut acc: Option<Target> = None;
            for (i, input) in inputs.iter().enumerate() {
                let n = 5 - i;
                let size_scale = s.f(&format!("Bloom{n}Size"));
                let tint = s.v4(&format!("Bloom{n}Tint")) * 0.2;
                if size_scale <= 1e-6 {
                    continue;
                }
                // ComputeOutputDesc (0x1055df0): the fast horizontal pass halves
                // the width, the vertical one doubles it back.
                let fast = input.w as f32 * size_scale * 2.0 * 0.01 >= FAST_BLUR_THRESHOLD;
                let xw = if fast { input.w.div_ceil(2) } else { input.w };
                self.pool_target(gpu, xw, input.h, i * 2);
                let yw = if fast { xw * 2 } else { xw };
                self.pool_target(gpu, yw, input.h, i * 2 + 1);
                let bx = self.pool[&(xw, input.h, i * 2)].clone();
                let by = self.pool[&(yw, input.h, i * 2 + 1)].clone();
                self.blur_pass(gpu, enc, dummies, input, None, &bx, size_scale, [1.0; 4], false, fast, missing);
                self.blur_pass(gpu, enc, dummies, &bx, acc.as_ref(), &by, size_scale, tint.to_array(), true, fast, missing);
                acc = Some(by);
            }
            // RenderBloom's tail: lens flares over the bloom (r.LensFlareQuality 2:
            // the bokeh source is the setup output)
            let tint = s.v4("LensFlareTint") * s.f("LensFlareIntensity");
            match acc {
                Some(bloom) if tint.truncate().length_squared() >= 1e-5 && std::env::var_os("APOLLO_NO_FLARES").is_none() => Some(self.lens_flares(gpu, enc, dummies, s, &t.setup, &bloom, missing)),
                other => other.map(|a| a.view.clone()),
            }
        } else {
            None
        };
        self.t = Some(t);
        bloom
    }

    /// FRCPassPostProcessLensBlur (Process 0x1043880) then
    /// FRCPassPostProcessLensFlares (Process 0x1043bb0); returns bloom + flares.
    #[allow(clippy::too_many_arguments)]
    fn lens_flares(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        s: &PostSettings,
        source: &Target,
        bloom: &Target,
        missing: &mut Vec<String>,
    ) -> wgpu::TextureView {
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        // LensFlareBokehSize > 0.3: the bokeh pass; its size scale is then 2
        let bokeh_size = s.f("LensFlareBokehSize");
        let bokeh = bokeh_size > 0.3 && std::env::var_os("APOLLO_NO_BOKEH").is_none();
        let size_scale = if bokeh { 2.0 } else { 1.0 };
        let (sw, sh) = (source.w, source.h);
        let flare_src = if bokeh {
            if !self.pool.contains_key(&(sw, sh, 100)) {
                let t = target(gpu, "LensBlur", sw, sh, wgpu::TextureFormat::Rgba16Float, false);
                self.pool.insert((sw, sh, 100), t);
            }
            let out = self.pool[&(sw, sh, 100)].clone();
            // FRCPassPostProcessLensBlur(LensFlareBokehSize, LensFlareThreshold):
            // the kernel is BokehSize% of the source width in pixels
            let kernel = bokeh_size * 0.01 * sw as f32;
            let fs = (sw as f32, sh as f32);
            let mut inp = Self::pp(Inputs::new(), "PostprocessInput0", fs, fs, fs)
                .ts("PostprocessInput0", &source.view, &self.linear)
                .tex("PostprocessInput0Unknown", &source.view)
                .c("TileCountAndSize", &[f32::from_bits(sw), f32::from_bits(sh), f32::from_bits(1), f32::from_bits(1)])
                .c("KernelSize", &[kernel, kernel, 0.0, 0.0])
                .c("ColorScale", &[1.0 / (kernel * kernel).max(1.0), s.f("LensFlareThreshold"), 0.0, 0.0]);
            let black;
            let lens = match &self.bokeh {
                Some(b) => b,
                None => {
                    black = dummies.view(gpu, "texture_2d<f32>");
                    &black
                }
            };
            inp = inp.ts("LensTexture", lens, &self.linear);
            let groups = self.lens_blur.bind(gpu, dummies, &inp, missing);
            let key = PipeKey {
                vertex: Vec::new(),
                colors: vec![out.tex.format()],
                depth: None,
                states: States { cull: None, depth_write: false, depth_compare: wgpu::CompareFunction::Always, blend: Some(additive), ..Default::default() },
                topology: wgpu::PrimitiveTopology::TriangleList,
            };
            let pipe = self.lens_blur.prog.pipeline(gpu, &key);
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("LensBlur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: crate::gpu::stamp("lens blur"),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            p.set_pipeline(&pipe);
            p.set_bind_group(0, &groups[0], &[]);
            p.set_bind_group(1, &groups[1], &[]);
            // RHIDrawPrimitive(PT_TriangleList, 0, 2, (tiles + 3) / 4): one quad
            // per instance, though the shader places four per instance, so
            // every fourth tile gets its sprite (as the original draws it)
            p.draw(0..6, 0..(sw * sh).div_ceil(4));
            drop(p);
            out
        } else {
            source.clone()
        };
        if std::env::var_os("APOLLO_SHOW_LENSBLUR").is_some() {
            return flare_src.view.clone();
        }
        // output: the bloom's size and format
        let (bw, bh) = (bloom.w, bloom.h);
        if !self.pool.contains_key(&(bw, bh, 101)) {
            let t = target(gpu, "LensFlares", bw, bh, self.format, false);
            self.pool.insert((bw, bh, 101), t);
        }
        let out = self.pool[&(bw, bh, 101)].clone();
        let bs = (bw as f32, bh as f32);
        let inp = Self::pp(Inputs::new(), "PostprocessInput0", bs, bs, bs).ts("PostprocessInput0", &bloom.view, &self.linear).tex("PostprocessInput0Unknown", &bloom.view);
        self.draw(gpu, enc, dummies, &self.flare_base, inp, &out, [0.0, 0.0, bs.0, bs.1], [0.0, 0.0, bs.0, bs.1], bs, missing);
        let fs = (flare_src.w as f32, flare_src.h as f32);
        let intensity = s.f("LensFlareIntensity") * std::env::var("APOLLO_FLARE_GAIN").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(1.0);
        let tint = s.v4("LensFlareTint");
        for t in LENS_FLARE_TINTS {
            let scale = (t[3] * 7.0 - 3.5) * size_scale;
            let color = [t[0] * intensity * tint.x * 0.25, t[1] * intensity * tint.y * 0.25, t[2] * intensity * tint.z * 0.25, intensity * tint.w * t[3]];
            // input 0 is the bloom, input 1 the flare source
            let inp = Self::pp(Inputs::new(), "PostprocessInput1", fs, fs, bs)
                .ts("PostprocessInput1", &flare_src.view, &self.linear)
                .tex("PostprocessInput1Unknown", &flare_src.view)
                .ts("PostprocessInput0", &bloom.view, &self.linear)
                .c("PostprocessInput0Size", &[bs.0, bs.1, 1.0 / bs.0, 1.0 / bs.1])
                .c("FlareColor", &color)
                .c("TexScale", &[1.0, 1.0, 0.0, 0.0]);
            let dst = [bs.0 * 0.5 - bs.0 * 0.5 * scale, bs.1 * 0.5 - bs.1 * 0.5 * scale, bs.0 * scale, bs.1 * scale];
            self.draw_ex(gpu, enc, dummies, &self.flares, inp, &out, dst, [0.0, 0.0, fs.0, fs.1], fs, Some(additive), false, missing);
        }
        out.view.clone()
    }

    fn pool_target(&mut self, gpu: &Gpu, w: u32, h: u32, slot: usize) {
        let f = self.format;
        self.pool.entry((w, h, slot)).or_insert_with(|| target(gpu, "BloomBlur", w, h, f, false));
    }

    /// One FRCPassPostProcessWeightedSampleSum pass (0x1062f70). With the
    /// fast blur (r.FastBlurThreshold) the horizontal pass writes half width
    /// with the source rectangle twice the destination, and its samples sit
    /// half a texel down; the vertical pass upsamples back, half a texel up.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn blur_pass(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        input: &Target,
        additive: Option<&Target>,
        out: &Target,
        size_scale: f32,
        tint: [f32; 4],
        vertical: bool,
        fast: bool,
        missing: &mut Vec<String>,
    ) {
        let (iw, ih) = (input.w as f32, input.h as f32);
        let axis = if vertical { ih } else { iw };
        let radius = axis * size_scale * 2.0 * 0.01;
        let k = gaussian_kernel(radius);
        let n = k.len();
        // offsets in UV along the axis; packed two per float4 as (a.x, a.y, b.y, b.x)
        let half = if fast { 0.5 / ih } else { 0.0 };
        let off: Vec<[f32; 2]> = k.iter().map(|&(o, _)| if vertical { [0.0, o / ih - half] } else { [o / iw, half] }).collect();
        let mut packed = Vec::new();
        for pair in off.chunks(2) {
            let b = pair.get(1).copied();
            packed.extend([pair[0][0], pair[0][1], b.map_or(0.0, |b| b[1]), b.map_or(1.0, |b| b[0])]);
        }
        let weights: Vec<f32> = k.iter().flat_map(|&(_, wt)| tint.map(|t| t * wt)).collect();
        let combine = if additive.is_some() { 1 } else { 0 };
        let prog = match self.filter(gpu, n, combine) {
            Ok(p) => p,
            Err(e) => {
                missing.push(e);
                return;
            }
        };
        let black = dummies.view(gpu, "texture_2d<f32>");
        let add_view = additive.map(|a| a.view.clone()).unwrap_or(black);
        let inp = Inputs::new()
            .ts("FilterTexture", &input.view, &self.linear)
            .ts("AdditiveTexture", &add_view, &self.linear)
            .c("SampleOffsets", &packed)
            .c("SampleWeights", &weights);
        let (ow, oh) = (out.w as f32, out.h as f32);
        // FUN_01056790: the source rectangle follows the destination
        let src = match (fast, vertical) {
            (true, false) => [0.0, 0.0, ow * 2.0, oh],
            (true, true) => [0.0, 0.0, ow * 0.5, oh],
            _ => [0.0, 0.0, ow, oh],
        };
        self.draw(gpu, enc, dummies, &prog, inp, out, [0.0, 0.0, ow, oh], src, (iw, ih), missing);
    }
}
