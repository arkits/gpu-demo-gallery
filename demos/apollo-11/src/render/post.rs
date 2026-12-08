//! Post processing: FinalPostProcessSettings (volume blending), the colour
//! grading LUT (FLUTBlenderPS), and the tonemapper (FPostProcessTonemapPS).
//!
//! Settings defaults are FPostProcessSettings' constructor (0x94c690) at the
//! property offsets the exe registers (tools/propoffsets.py).

use std::collections::HashMap;

use glam::Vec4;

use super::global::{self, Dummies, GlobalProgram, Inputs};
use super::program::{PipeKey, States};
use crate::gpu::Gpu;
use crate::scene::World;
use crate::ue::{Value, global::GlobalShaders};

/// Default values (FPostProcessSettings::FPostProcessSettings).
const DEFAULTS: &[(&str, &[f32])] = &[
    ("FilmWhitePoint", &[1.0, 1.0, 1.0, 1.0]),
    ("FilmShadowTint", &[1.0, 1.0, 1.0, 1.0]),
    ("FilmShadowTintBlend", &[0.5]),
    ("FilmShadowTintAmount", &[0.0]),
    ("FilmSaturation", &[1.0]),
    ("FilmChannelMixerRed", &[1.0, 0.0, 0.0, 1.0]),
    ("FilmChannelMixerGreen", &[0.0, 1.0, 0.0, 1.0]),
    ("FilmChannelMixerBlue", &[0.0, 0.0, 1.0, 1.0]),
    ("FilmContrast", &[0.03]),
    ("FilmToeAmount", &[1.0]),
    ("FilmHealAmount", &[0.18]),
    ("FilmDynamicRange", &[4.0]),
    ("SceneColorTint", &[1.0, 1.0, 1.0, 1.0]),
    ("SceneFringeIntensity", &[0.0]),
    ("SceneFringeSaturation", &[0.5]),
    ("BloomIntensity", &[1.0]),
    ("BloomThreshold", &[1.0]),
    ("Bloom1Size", &[1.0]),
    ("Bloom2Size", &[4.0]),
    ("Bloom3Size", &[16.0]),
    ("Bloom4Size", &[32.0]),
    ("Bloom5Size", &[100.0]),
    ("Bloom1Tint", &[0.5, 0.5, 0.5, 1.0]),
    ("Bloom2Tint", &[0.5, 0.5, 0.5, 1.0]),
    ("Bloom3Tint", &[0.5, 0.5, 0.5, 1.0]),
    ("Bloom4Tint", &[0.5, 0.5, 0.5, 1.0]),
    ("Bloom5Tint", &[0.5, 0.5, 0.5, 1.0]),
    ("BloomDirtMaskIntensity", &[1.0]),
    ("BloomDirtMaskTint", &[0.5, 0.5, 0.5, 1.0]),
    ("LPVIntensity", &[1.0]),
    ("AmbientCubemapTint", &[1.0, 1.0, 1.0, 1.0]),
    ("AmbientCubemapIntensity", &[1.0]),
    ("AutoExposureLowPercent", &[80.0]),
    ("AutoExposureHighPercent", &[98.3]),
    ("AutoExposureMinBrightness", &[0.03]),
    ("AutoExposureMaxBrightness", &[2.0]),
    ("AutoExposureSpeedUp", &[3.0]),
    ("AutoExposureSpeedDown", &[1.0]),
    ("AutoExposureBias", &[0.0]),
    ("HistogramLogMin", &[-8.0]),
    ("HistogramLogMax", &[4.0]),
    ("LensFlareIntensity", &[1.0]),
    ("LensFlareTint", &[1.0, 1.0, 1.0, 1.0]),
    ("LensFlareThreshold", &[8.0]),
    ("VignetteIntensity", &[0.0]),
    ("VignetteColor", &[0.0, 0.0, 0.0, 1.0]),
    ("GrainJitter", &[0.0]),
    ("GrainIntensity", &[0.0]),
    ("AmbientOcclusionIntensity", &[0.5]),
    ("AmbientOcclusionRadius", &[40.0]),
    ("IndirectLightingColor", &[1.0, 1.0, 1.0, 1.0]),
    ("IndirectLightingIntensity", &[1.0]),
    ("ColorGradingIntensity", &[1.0]),
    ("DepthOfFieldFocalDistance", &[1000.0]),
    ("DepthOfFieldScale", &[0.0]),
    ("MotionBlurAmount", &[0.5]),
    ("MotionBlurMax", &[5.0]),
    ("ScreenPercentage", &[100.0]),
    ("ScreenSpaceReflectionIntensity", &[100.0]),
    ("ScreenSpaceReflectionQuality", &[50.0]),
    ("ScreenSpaceReflectionMaxRoughness", &[0.6]),
];

#[derive(Clone, Debug, Default)]
pub struct PostSettings {
    pub values: HashMap<String, Vec<f32>>,
    /// contributing colour grading LUTs (object path, weight); the neutral
    /// LUT takes the remaining weight.
    pub luts: Vec<(String, f32)>,
    pub objects: HashMap<String, String>,
}

impl PostSettings {
    pub fn defaults() -> Self {
        let mut s = PostSettings::default();
        for (k, v) in DEFAULTS {
            s.values.insert(k.to_string(), v.to_vec());
        }
        s
    }
    pub fn f(&self, k: &str) -> f32 {
        self.values.get(k).map_or(0.0, |v| v[0])
    }
    pub fn v4(&self, k: &str) -> Vec4 {
        let v = self.values.get(k).cloned().unwrap_or_default();
        Vec4::new(
            *v.first().unwrap_or(&0.0),
            *v.get(1).unwrap_or(&0.0),
            *v.get(2).unwrap_or(&0.0),
            *v.get(3).unwrap_or(&0.0),
        )
    }

    /// FSceneView::OverridePostProcessSettings: every overridden value lerps
    /// toward the volume's by `weight`; the LUT joins the contributing list.
    pub fn apply(&mut self, world: &World, obj: usize, settings: &crate::ue::Props, weight: f32) {
        for (name, _, v) in &settings.0 {
            if name.starts_with("bOverride_") {
                continue;
            }
            let over = format!("bOverride_{name}");
            if settings.get(&over).and_then(|b| {
                if let Value::Bool(b) = b {
                    Some(*b)
                } else {
                    None
                }
            }) != Some(true)
            {
                continue;
            }
            match v {
                Value::Float(x) => {
                    let cur = self.values.entry(name.clone()).or_insert_with(|| vec![*x]);
                    cur[0] += (x - cur[0]) * weight;
                }
                Value::Vec4(x) => {
                    let cur = self
                        .values
                        .entry(name.clone())
                        .or_insert_with(|| x.to_vec());
                    for i in 0..4 {
                        cur[i] += (x[i] - cur[i]) * weight;
                    }
                }
                Value::Bool(b) => {
                    if weight > 0.5 {
                        self.values
                            .insert(name.clone(), vec![if *b { 1.0 } else { 0.0 }]);
                    }
                }
                Value::Enum(e) | Value::Name(e) => {
                    if weight > 0.5 {
                        self.objects.insert(name.clone(), e.clone());
                    }
                }
                Value::Obj(_) => {
                    if let Some(p) = world.ref_path(obj, v) {
                        if name == "ColorGradingLUT" {
                            // FFinalPostProcessSettings::LerpTo / PushLUT
                            for l in &mut self.luts {
                                l.1 *= 1.0 - weight;
                            }
                            self.luts.retain(|l| l.0 != p);
                            self.luts.push((p, weight));
                        } else if weight > 0.5 {
                            self.objects.insert(name.clone(), p);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Blends the world's enabled, unbound post process volumes in priority order.
    pub fn from_world(world: &World, enabled: &dyn Fn(&str) -> Option<bool>) -> Self {
        let mut s = PostSettings::defaults();
        let mut vols: Vec<(f32, usize)> = Vec::new();
        for (i, o) in world.objects.iter().enumerate() {
            if o.class != "PostProcessVolume" {
                continue;
            }
            let on = enabled(&o.name).unwrap_or_else(|| o.bool("bEnabled").unwrap_or(true));
            if !on || o.bool("bUnbound") != Some(true) {
                continue;
            }
            vols.push((o.f32("Priority").unwrap_or(0.0), i));
        }
        vols.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        for (_, i) in vols {
            let o = &world.objects[i];
            let w = o.f32("BlendWeight").unwrap_or(1.0);
            if let Some(Value::Struct(_, p)) = o.get("Settings") {
                let p = p.clone();
                s.apply(world, i, &p, w);
            }
        }
        s
    }
}

/// FilmPostSetConstants (0x1056b50), transcribed from the decompile: the
/// tonemapper's colour matrix, filmic curve and shadow tint. Returns the 8
/// float4s ColorMatrixR_ColorCurveCd1, ColorMatrixG_ColorCurveCd3Cm3,
/// ColorMatrixB_ColorCurveCm2, ColorCurve_Cm0Cd0_Cd2_Ch0Cm1_Ch3,
/// ColorCurve_Ch1_Ch2, ColorShadow_Luma, ColorShadow_Tint1, ColorShadow_Tint2.
pub fn film_constants(s: &PostSettings, bitmask: u32) -> [[f32; 4]; 8] {
    let eps = 4.768_371_6e-7f32;
    let c01 = |x: f32| x.clamp(0.0, 1.0);
    let sat = s.f("FilmSaturation").clamp(0.0, 2.0);
    let contrast = c01(s.f("FilmContrast")) + 1.0;
    let dynamic_range = 2f32.powf(s.f("FilmDynamicRange").clamp(1.0, 4.0));
    let mut toe = (1.0 - c01(s.f("FilmToeAmount"))) * 0.18;
    if !(0.0225..0.16875).contains(&toe) {
        toe = if toe < 0.0225 { 0.0225 } else { 0.16875 };
    }
    let heal_k = (1.0 - c01(s.f("FilmHealAmount"))).max(0.03125);
    let tint_blend = c01(s.f("FilmShadowTintBlend")) * 64.0;
    let tint_amount = c01(s.f("FilmShadowTintAmount"));
    let wp = s.v4("FilmWhitePoint");
    let stint = s.v4("FilmShadowTint");
    // white point normalised to luma 1
    let wl = 1.0 / ((wp.y + eps) * 0.7152 + (wp.x + eps) * 0.2126 + (wp.z + eps) * 0.0722);
    let white = [wl * (wp.x + eps), wl * (wp.y + eps), wl * (wp.z + eps)];
    // shadow tint lerped from the white point
    let t = [
        (stint.x - wp.x) * tint_amount + wp.x + eps,
        (stint.y - wp.y) * tint_amount + wp.y + eps,
        (stint.z - wp.z) * tint_amount + wp.z + eps,
    ];
    let tl = 1.0 / (t[0] * 0.2126 + t[1] * 0.7152 + t[2] * 0.0722);
    // channel mixers, each summing to 1
    let r = s.v4("FilmChannelMixerRed");
    let g = s.v4("FilmChannelMixerGreen");
    let b = s.v4("FilmChannelMixerBlue");
    let ri = 1.0 / (r.y + r.x + eps + r.z);
    let red = [ri * (r.x + eps), ri * r.y, ri * r.z];
    let gi = 1.0 / (g.x + g.y + eps + g.z);
    let green = [gi * g.x, gi * (g.y + eps), gi * g.z];
    let bi = 1.0 / (b.x + b.y + b.z + eps);
    let blue = [bi * b.x, bi * b.y, bi * (b.z + eps)];
    let third = 0.333_333_34f32;
    let avg = [
        (green[0] + red[0] + blue[0]) * third,
        (green[1] + red[1] + blue[1]) * third,
        (green[2] + red[2] + blue[2]) * third,
    ];
    let shadow_tint = bitmask >> 2 & 1 != 0;
    let (mut mr, mut mg, mut mb) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3]);
    if bitmask >> 1 & 1 == 0 {
        if !shadow_tint {
            mb = white;
        }
    } else {
        let lerp = |a: f32, b: f32| a + (b - a) * sat;
        mr = [
            lerp(avg[0], red[0]),
            lerp(avg[1], red[1]),
            lerp(avg[2], red[2]),
        ];
        mg = [
            lerp(avg[0], green[0]),
            lerp(avg[1], green[1]),
            lerp(avg[2], green[2]),
        ];
        mb = [
            lerp(avg[0], blue[0]),
            lerp(avg[1], blue[1]),
            lerp(avg[2], blue[2]),
        ];
        if !shadow_tint {
            mr = mr.map(|x| x * white[0]);
            mg = mg.map(|x| x * white[1]);
            mb = mb.map(|x| x * white[2]);
        }
    }
    // filmic curve
    let k = 0.18 - contrast * 0.18;
    let c0 = -((1.0 / contrast) * k);
    let c1 = (1.0 - k) * (1.0 / contrast) - c0;
    let toe_x = c1 * toe + c0;
    let heal_x = c1 * (1.0 - heal_k * 0.82) + c0;
    let heal_y = heal_x * contrast + k;
    let toe_y = toe_x * contrast + k;
    let slope = (heal_y - toe_y) / (heal_x - toe_x);
    let head = 1.0 - heal_y;
    let dr = slope * (dynamic_range - heal_x);
    let dr = (dr - head) / dr;
    let ts = slope * toe_x;
    let tm = (ts - toe_y) / ts;
    let (o3, o7, o11, o12, o13, o15);
    let o17 = -((head / dr) * heal_x);
    if bitmask >> 3 & 1 == 0 {
        o13 = 0.0;
        o3 = 0.0;
        o11 = 0.0;
        o15 = head / (dr * slope) - heal_x;
        o12 = 0.0;
        o7 = 0.0;
    } else {
        o15 = head / (dr * slope) - heal_x;
        o11 = slope;
        if tm == 0.0 {
            o3 = 0.0;
            o12 = 0.0;
            o13 = 1.0;
            o7 = 0.0;
        } else {
            o3 = -(toe_y / tm);
            o13 = toe_y / (tm * slope);
            o7 = toe_y - ts;
            o12 = toe_x;
        }
    }
    let o16 = head / dr;
    [
        [mr[0], mr[1], mr[2], o3],
        [mg[0], mg[1], mg[2], o7],
        [mb[0], mb[1], mb[2], o11],
        [o12, o13, heal_x, o15],
        [o16, o17, 0.0, 0.0],
        [
            tint_blend * 0.2126,
            tint_blend * 0.7152,
            tint_blend * 0.0722,
            0.0,
        ],
        [white[0], white[1], white[2], 0.0],
        [
            t[0] * tl - white[0],
            t[1] * tl - white[1],
            t[2] * tl - white[2],
            0.0,
        ],
    ]
}

/// The post chain's programs and targets.
pub struct Post {
    pub lut_prog: GlobalProgram,
    pub tonemap: GlobalProgram,
    /// FRCPassPostProcessSceneColorFringe (Process 0x105e950), after the tonemapper
    pub fringe: GlobalProgram,
    pub lut: wgpu::Texture,
    /// one slice of `lut`: the WebGPU backend of wgpu 30 drops a colour
    /// attachment's depth slice, so slices are drawn here and copied in
    lut_slice: wgpu::Texture,
    pub eye: wgpu::Texture,
    pub black: wgpu::Texture,
    pub linear: wgpu::Sampler,
    pub rect: wgpu::Buffer,
}

pub const LUT_SIZE: u32 = 16;

impl Post {
    pub fn new(gpu: &Gpu, g: &GlobalShaders) -> Result<Post, String> {
        let mk = |label, dim, w, h, d, format| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: d,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: dim,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        Ok(Post {
            lut_prog: GlobalProgram::new(gpu, g, "FWriteToSliceVS", Some("FLUTBlenderPS<2>"))?,
            tonemap: GlobalProgram::new(
                gpu,
                g,
                "FPostProcessTonemapVS",
                Some("FPostProcessTonemapPS0"),
            )?,
            fringe: GlobalProgram::new(
                gpu,
                g,
                "FPostProcessSceneColorFringeVS",
                Some("FPostProcessSceneColorFringePS"),
            )?,
            lut: mk(
                "CombineLUTs",
                wgpu::TextureDimension::D3,
                LUT_SIZE,
                LUT_SIZE,
                LUT_SIZE,
                wgpu::TextureFormat::Rgba8Unorm,
            ),
            lut_slice: mk(
                "CombineLUTs slice",
                wgpu::TextureDimension::D2,
                LUT_SIZE,
                LUT_SIZE,
                1,
                wgpu::TextureFormat::Rgba8Unorm,
            ),
            eye: mk(
                "EyeAdaptation",
                wgpu::TextureDimension::D2,
                1,
                1,
                1,
                wgpu::TextureFormat::R32Float,
            ),
            black: mk(
                "Black",
                wgpu::TextureDimension::D2,
                1,
                1,
                1,
                wgpu::TextureFormat::Rgba16Float,
            ),
            linear: gpu.device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                ..Default::default()
            }),
            rect: global::rect_buffer(gpu),
        })
    }

    pub fn set_exposure(&self, gpu: &Gpu, exposure: f32) {
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.eye,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &exposure.to_le_bytes(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }

    /// FRCPassPostProcessCombineLUTs: neutral LUT weighted with the
    /// contributing LUT texture into a 16³ volume, one slice per draw.
    #[allow(clippy::too_many_arguments)]
    pub fn combine_luts(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        lut_tex: Option<&wgpu::TextureView>,
        weight: f32,
        color_scale: Vec4,
        overlay: Vec4,
        missing: &mut Vec<String>,
    ) {
        let empty;
        let lut_view = match lut_tex {
            Some(v) => v,
            None => {
                empty = self.black.create_view(&Default::default());
                &empty
            }
        };
        // FLUTBlenderPS<2> constants (by DXBC use): cb0[17] mapping polynomial,
        // cb0[27+i].x weights, cb0[31].yzw colour scale, cb0[32] overlay colour.
        let mut cb = vec![0f32; 33 * 4];
        cb[17 * 4..17 * 4 + 3].copy_from_slice(&[0.0, 1.0, 0.0]);
        cb[27 * 4] = 1.0 - weight;
        cb[28 * 4] = weight;
        cb[31 * 4 + 1..31 * 4 + 4].copy_from_slice(&[color_scale.x, color_scale.y, color_scale.z]);
        cb[32 * 4..32 * 4 + 4].copy_from_slice(&overlay.to_array());
        let cbuf = gpu.frame_uniform("LUTBlender", bytemuck::cast_slice(&cb));
        let size = LUT_SIZE as f32;
        let vs_cb = gpu.frame_uniform(
            "WriteToSlice",
            bytemuck::cast_slice(&[1.0f32, 1.0, 0.0, 0.0]),
        );
        let quad: [f32; 24] = [
            -1.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, size, 0.0, -1.0, -1.0, 0.0, 1.0,
            0.0, size, 1.0, -1.0, 0.0, 1.0, size, size,
        ];
        let _ = quad;
        let verts: [f32; 16] = [
            -1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 1.0, -1.0, 1.0, 1.0,
        ];
        let vb = gpu.frame_buffer(
            "slice quad",
            bytemuck::cast_slice(&verts),
            wgpu::BufferUsages::VERTEX,
        );
        const A: &[wgpu::VertexAttribute] = &[
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 8,
                shader_location: 1,
            },
        ];
        let key = PipeKey {
            vertex: vec![wgpu::VertexBufferLayout {
                array_stride: 16,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: A,
            }],
            colors: vec![wgpu::TextureFormat::Rgba8Unorm],
            depth: None,
            states: States {
                cull: None,
                depth_write: false,
                depth_compare: wgpu::CompareFunction::Always,
                ..Default::default()
            },
            topology: wgpu::PrimitiveTopology::TriangleStrip,
        };
        let pipe = self.lut_prog.prog.pipeline(gpu, &key);
        for slice in 0..LUT_SIZE {
            let rt = gpu.frame_uniform("rt_index", bytemuck::cast_slice(&[slice, 0, 0, 0]));
            let inp = Inputs::new()
                .tex("Texture1", lut_view)
                .samp("Sampler1", &self.linear);
            let groups = self.bind_lut(gpu, dummies, &inp, &cbuf, &vs_cb, &rt, lut_view, missing);
            let view = self.lut_slice.create_view(&Default::default());
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("CombineLUTs"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: crate::gpu::stamp("LUT"),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            p.set_pipeline(&pipe);
            p.set_bind_group(0, &groups[0], &[]);
            p.set_bind_group(1, &groups[1], &[]);
            p.set_vertex_buffer(0, vb.slice(..));
            p.draw(0..4, 0..1);
            drop(p);
            enc.copy_texture_to_texture(
                self.lut_slice.as_image_copy(),
                wgpu::TexelCopyTextureInfo { texture: &self.lut, mip_level: 0, origin: wgpu::Origin3d { x: 0, y: 0, z: slice }, aspect: wgpu::TextureAspect::All },
                wgpu::Extent3d { width: LUT_SIZE, height: LUT_SIZE, depth_or_array_layers: 1 },
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn bind_lut(
        &self,
        gpu: &Gpu,
        dummies: &Dummies,
        _inp: &Inputs,
        cbuf: &wgpu::Buffer,
        vs_cb: &wgpu::Buffer,
        rt: &wgpu::Buffer,
        lut: &wgpu::TextureView,
        _missing: &mut Vec<String>,
    ) -> Vec<wgpu::BindGroup> {
        use crate::shader::wgsl;
        let mut out = Vec::new();
        for (gi, st) in [Some(&self.lut_prog.prog.vs), self.lut_prog.prog.ps.as_ref()]
            .into_iter()
            .enumerate()
        {
            let st = st.unwrap();
            let mut entries: Vec<wgpu::BindGroupEntry> = Vec::new();
            for &(slot, _) in &st.reflect.cbuffers {
                entries.push(wgpu::BindGroupEntry {
                    binding: wgsl::CB_BASE + slot,
                    resource: if gi == 0 {
                        vs_cb.as_entire_binding()
                    } else {
                        cbuf.as_entire_binding()
                    },
                });
            }
            let dummy_views: Vec<(u32, wgpu::TextureView)> = st
                .reflect
                .textures
                .iter()
                .filter(|t| t.0 != 0)
                .map(|&(slot, ty)| (slot, dummies.view(gpu, ty)))
                .collect();
            for &(slot, _) in &st.reflect.textures {
                let v = if slot == 0 {
                    lut
                } else {
                    &dummy_views.iter().find(|d| d.0 == slot).unwrap().1
                };
                entries.push(wgpu::BindGroupEntry {
                    binding: wgsl::TEX_BASE + slot,
                    resource: wgpu::BindingResource::TextureView(v),
                });
            }
            for &(slot, _) in &st.reflect.samplers {
                entries.push(wgpu::BindGroupEntry {
                    binding: wgsl::SAMP_BASE + slot,
                    resource: wgpu::BindingResource::Sampler(&self.linear),
                });
            }
            if st.reflect.rt_index {
                entries.push(wgpu::BindGroupEntry {
                    binding: wgsl::RT_INDEX_BINDING,
                    resource: rt.as_entire_binding(),
                });
            }
            out.push(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.lut_prog.prog.groups[gi],
                entries: &entries,
            }));
        }
        out
    }

    /// FPostProcessTonemapPS0 (config 0x6fe) onto `out` (sRGB-encoded by the
    /// shader's InverseGamma; `out` is a non-sRGB 8-bit target).
    #[allow(clippy::too_many_arguments)]
    pub fn tonemap(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        s: &PostSettings,
        scene_color: &wgpu::TextureView,
        bloom: Option<&wgpu::TextureView>,
        eye: &wgpu::TextureView,
        size: (u32, u32),
        out: &wgpu::TextureView,
        out_format: wgpu::TextureFormat,
        viewport: [u32; 2],
        frame: u32,
        missing: &mut Vec<String>,
    ) {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let rect_ub = gpu.frame_uniform(
            "DrawRectangle",
            &global::draw_rect_params(0.0, 0.0, w, h, 0.0, 0.0, w, h, (w, h), (w, h)),
        );
        let fc = film_constants(s, 0x6fe);
        let tint = s.v4("SceneColorTint");
        let bloom_i = s.f("BloomIntensity");
        let black = self.black.create_view(&Default::default());
        let lut = self.lut.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D3),
            ..Default::default()
        });
        let vc = s.v4("VignetteColor");
        let grain_jitter = s.f("GrainJitter");
        let rnd = |i: u32| ((i.wrapping_mul(2654435761) >> 8) as f32) / (1u32 << 24) as f32;
        let inp = Inputs::new()
            .ub("FDrawRectangleParameters", &rect_ub)
            .ts("PostprocessInput0", scene_color, &self.linear)
            .ts("PostprocessInput1", bloom.unwrap_or(&black), &self.linear)
            .tex("EyeAdaptation", eye)
            .ts("ColorGradingLUT", &lut, &self.linear)
            .ts("BloomDirtMask", &black, &self.linear)
            .c("ViewportSize", &[w, h, 1.0 / w, 1.0 / h])
            .c("PostprocessInput0Size", &[w, h, 1.0 / w, 1.0 / h])
            .c("PostprocessInput1Size", &[w, h, 1.0 / w, 1.0 / h])
            .c("ColorScale0", &[tint.x, tint.y, tint.z, 0.0])
            .c("ColorScale1", &[bloom_i, bloom_i, bloom_i, 0.0])
            // (1 / DisplayGamma, 2.2 / DisplayGamma) with gamma 2.2
            .c("InverseGamma", &[1.0 / 2.2, 1.0])
            .c(
                "VignetteColorIntensity",
                &[vc.x, vc.y, vc.z, s.f("VignetteIntensity")],
            )
            .c(
                "GrainScaleBiasJitter",
                &[
                    -s.f("GrainIntensity"),
                    s.f("GrainIntensity") * 0.5 + 0.5,
                    grain_jitter,
                ],
            )
            .c("GrainRandomFull", &[rnd(frame), rnd(frame + 1), 0.0])
            .c("BloomDirtMaskTint", &[0.0, 0.0, 0.0, 0.0])
            .c("ColorMatrixR_ColorCurveCd1", &fc[0])
            .c("ColorMatrixG_ColorCurveCd3Cm3", &fc[1])
            .c("ColorMatrixB_ColorCurveCm2", &fc[2])
            .c("ColorCurve_Cm0Cd0_Cd2_Ch0Cm1_Ch3", &fc[3])
            .c("ColorCurve_Ch1_Ch2", &fc[4])
            .c("ColorShadow_Luma", &fc[5])
            .c("ColorShadow_Tint1", &fc[6])
            .c("ColorShadow_Tint2", &fc[7]);
        let groups = self.tonemap.bind(gpu, dummies, &inp, missing);
        let key = PipeKey {
            vertex: global::rect_layout(),
            colors: vec![out_format],
            depth: None,
            states: States {
                cull: None,
                depth_write: false,
                depth_compare: wgpu::CompareFunction::Always,
                ..Default::default()
            },
            topology: wgpu::PrimitiveTopology::TriangleStrip,
        };
        let pipe = self.tonemap.prog.pipeline(gpu, &key);
        let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Tonemapper"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: out,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::gpu::stamp("tonemap"),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        // letterboxed view (camera bConstrainAspectRatio): black around it
        p.set_viewport(viewport[0] as f32, viewport[1] as f32, w, h, 0.0, 1.0);
        p.set_pipeline(&pipe);
        p.set_bind_group(0, &groups[0], &[]);
        p.set_bind_group(1, &groups[1], &[]);
        p.set_vertex_buffer(0, self.rect.slice(..));
        p.draw(0..4, 0..1);
    }

    /// Scene colour fringe (0x105e950): runs when SceneFringeIntensity > 0.01
    /// and r.SceneColorFringeQuality > 0 (1 in this build).
    pub fn fringe_enabled(s: &PostSettings) -> bool {
        s.f("SceneFringeIntensity") > 0.01
    }

    /// FPostProcessSceneColorFringeVS/PS from the tonemapped `ldr` (size
    /// `size`) onto `out` at `viewport`. FringeUVParams = (1, 1 - f / 2,
    /// 1 - f, 0) with f = SceneFringeIntensity / 100 (per-channel UV scales
    /// about the centre); FringeColorParams = the saturation matrix rows
    /// (b, a, a), (a, b, a), (a, a, b) with a = (1 - s) / 3, b = 2s / 3 + 1/3.
    #[allow(clippy::too_many_arguments)]
    pub fn fringe(
        &self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        dummies: &Dummies,
        s: &PostSettings,
        ldr: &wgpu::TextureView,
        size: (u32, u32),
        out: &wgpu::TextureView,
        out_format: wgpu::TextureFormat,
        viewport: [u32; 2],
        missing: &mut Vec<String>,
    ) {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let rect_ub = gpu.frame_uniform(
            "DrawRectangle",
            &global::draw_rect_params(0.0, 0.0, w, h, 0.0, 0.0, w, h, (w, h), (w, h)),
        );
        let f = s.f("SceneFringeIntensity") * 0.01;
        let sat = s.f("SceneFringeSaturation");
        let a = (1.0 - sat) / 3.0;
        let b = sat * 2.0 / 3.0 + 1.0 / 3.0;
        let sz = [w, h, 1.0 / w, 1.0 / h];
        let inp = Inputs::new()
            .ub("FDrawRectangleParameters", &rect_ub)
            .ts("PostprocessInput0", ldr, &self.linear)
            .c("ViewportSize", &sz)
            .c("ViewportRect", &[0.0, 0.0, w, h])
            .c("ScreenPosToPixel", &[w * 0.5, -h * 0.5, w * 0.5 - 0.5, h * 0.5 - 0.5])
            .c("PostprocessInput0Size", &sz)
            .c("PostprocessInput0MinMax", &[0.5 / w, 0.5 / h, (w - 0.5) / w, (h - 0.5) / h])
            .c("FringeUVParams", &[1.0, 1.0 - f * 0.5, 1.0 - f, 0.0])
            .c("FringeColorParams", &[b, a, a, 0.0, a, b, a, 0.0, a, a, b, 0.0]);
        let groups = self.fringe.bind(gpu, dummies, &inp, missing);
        let key = PipeKey {
            vertex: global::rect_layout(),
            colors: vec![out_format],
            depth: None,
            states: States {
                cull: None,
                depth_write: false,
                depth_compare: wgpu::CompareFunction::Always,
                ..Default::default()
            },
            topology: wgpu::PrimitiveTopology::TriangleStrip,
        };
        let pipe = self.fringe.prog.pipeline(gpu, &key);
        let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("SceneColorFringe"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: out,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: crate::gpu::stamp("fringe"),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        p.set_viewport(viewport[0] as f32, viewport[1] as f32, w, h, 0.0, 1.0);
        p.set_pipeline(&pipe);
        p.set_bind_group(0, &groups[0], &[]);
        p.set_bind_group(1, &groups[1], &[]);
        p.set_vertex_buffer(0, self.rect.slice(..));
        p.draw(0..4, 0..1);
    }
}
