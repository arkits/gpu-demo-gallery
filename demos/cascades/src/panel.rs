//! The slider panel ('s', 0x402280): one NVSlider per SliderCB constant, each a
//! stretched `sliderbar.tga` with a `sliderbutton.tga` knob and the label
//! "name = %1.3f" in bold Arial (D3DX10, 0x487800) at its top left. Positions
//! are fractions of the viewport: x 0.015, y from 0.98 - (n + 1) * 0.021 in
//! steps of 0.023, 0.23 wide and 0.021 high (0x6480a0..a8).
//!
//! The labels use Liberation Sans Bold (SIL OFL 1.1, Arial's metrics), baked
//! by `tools/font_atlas.py`.
use crate::gpu::Gpu;
use crate::image::Image;
use crate::render::Sliders;

const X0: f32 = 0.015;
const TOP: f32 = 0.98;
const W: f32 = 0.23;
const H: f32 = 0.021;

struct Glyph {
    adv: u8,
    xoff: i8,
    w: u8,
    bits: Vec<u8>,
}

struct Face {
    h: u8,
    glyphs: Vec<Glyph>,
}

fn font() -> Vec<Face> {
    let d: &[u8] = include_bytes!("../assets/font.bin");
    assert_eq!(&d[..4], b"FNT1");
    let mut p = 5;
    (0..d[4])
        .map(|_| {
            let h = d[p];
            p += 2;
            let glyphs = (32..127)
                .map(|_| {
                    let (adv, xoff, w) = (d[p], d[p + 1] as i8, d[p + 2]);
                    p += 3;
                    let n = usize::from(w) * usize::from(h);
                    let bits = d[p..p + n].to_vec();
                    p += n;
                    Glyph { adv, xoff, w, bits }
                })
                .collect();
            Face { h, glyphs }
        })
        .collect()
}

/// One slider: its name, range, and where the knob is (0..1).
struct Slider {
    name: String,
    min: f32,
    max: f32,
}

/// The labels' picture, its bind group, size and clip rectangle.
type Labels = (wgpu::Texture, wgpu::BindGroup, (u32, u32), [f32; 4]);

pub struct Panel {
    pub visible: bool,
    sliders: Vec<Slider>,
    drag: Option<usize>,
    faces: Vec<Face>,
    pipe: wgpu::RenderPipeline,
    bufs: Vec<wgpu::Buffer>,
    bgs: Vec<wgpu::BindGroup>,
    text: Option<Labels>,
    text_key: String,
    bar: wgpu::TextureView,
    button: wgpu::TextureView,
    button_aspect: f32,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    count: usize,
}

impl Panel {
    /// `cb`: SliderCB's constants (name, min, max) in order.
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        cb: &[(String, f32, f32)],
        bar: &Image,
        button: &Image,
    ) -> Self {
        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("panel"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/panel.wgsl").into()),
            });
        let pipe = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("slider panel"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_quad"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_quad"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        let layout = pipe.get_bind_group_layout(0);
        let sampler = crate::gpu::sampler(
            gpu,
            wgpu::FilterMode::Linear,
            wgpu::MipmapFilterMode::Linear,
            [wgpu::AddressMode::ClampToEdge; 3],
            1,
        );
        let view = |i: &Image, l: &str| gpu.image(l, i).create_view(&Default::default());
        let bar_view = view(bar, "sliderBar");
        let button_view = view(button, "sliderBtn");
        let count = cb.len();
        let bufs: Vec<_> = (0..2 * count)
            .map(|_| gpu.uniform("slider quad", 16))
            .collect();
        let bgs = bufs
            .iter()
            .enumerate()
            .map(|(k, b)| {
                let v = if k < count { &bar_view } else { &button_view };
                bind(gpu, &layout, b, v, &sampler)
            })
            .collect();
        Self {
            visible: false,
            sliders: cb
                .iter()
                .map(|(n, lo, hi)| Slider {
                    name: n.clone(),
                    min: *lo,
                    max: *hi,
                })
                .collect(),
            drag: None,
            faces: font(),
            pipe,
            bufs,
            bgs,
            text: None,
            text_key: String::new(),
            bar: bar_view,
            button: button_view,
            button_aspect: button.width as f32 / button.height as f32,
            layout,
            sampler,
            count,
        }
    }

    fn top(&self) -> f32 {
        TOP - (self.count as f32 + 1.0) * H
    }

    /// Top left of slider `i`, as fractions of the viewport from its top left.
    fn at(&self, i: usize) -> (f32, f32) {
        (
            X0,
            (f64::from(i as u32) * 0.023 + f64::from(self.top())) as f32,
        )
    }

    /// The knob's width: the button picture's aspect times the bar's height,
    /// in x fractions as NVSlider takes it.
    fn knob(&self) -> f32 {
        self.button_aspect * H
    }

    /// Pointer in fractions of the viewport. True when the panel took it.
    pub fn pointer(&mut self, x: f32, y: f32, left: bool, values: &mut Sliders) -> bool {
        if !self.visible || !left {
            self.drag = None;
            return false;
        }
        if self.drag.is_none() {
            self.drag = (0..self.count).find(|&i| {
                let (x0, y0) = self.at(i);
                x >= x0 && x <= x0 + W && y >= y0 && y <= y0 + H
            });
        }
        let Some(i) = self.drag else { return false };
        let (x0, _) = self.at(i);
        let k = self.knob();
        let f = ((x - x0 - k * 0.5) / (W - k)).clamp(0.0, 1.0);
        let s = &self.sliders[i];
        let v: &mut [f32; 16] = bytemuck::cast_mut(values);
        v[i] = (s.max - s.min) * f + s.min;
        true
    }

    /// Draws the panel; `size` in pixels.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        values: &Sliders,
        size: (u32, u32),
        p: &mut wgpu::RenderPass<'_>,
    ) {
        if !self.visible {
            return;
        }
        let v: &[f32; 16] = bytemuck::cast_ref(values);
        let clip = |x: f32, y: f32, w: f32, h: f32| {
            [
                x * 2.0 - 1.0,
                1.0 - (y + h) * 2.0,
                (x + w) * 2.0 - 1.0,
                1.0 - y * 2.0,
            ]
        };
        let k = self.knob();
        for i in 0..self.count {
            let (x0, y0) = self.at(i);
            let s = &self.sliders[i];
            let f = ((v[i] - s.min) / (s.max - s.min)).clamp(0.0, 1.0);
            gpu.queue
                .write_buffer(&self.bufs[i], 0, bytemuck::cast_slice(&clip(x0, y0, W, H)));
            let kx = (W - k) * f + x0;
            gpu.queue.write_buffer(
                &self.bufs[self.count + i],
                0,
                bytemuck::cast_slice(&clip(kx, y0, k, H)),
            );
        }
        self.labels(gpu, v, size);
        p.set_pipeline(&self.pipe);
        for b in &self.bgs {
            p.set_bind_group(0, b, &[]);
            p.draw(0..4, 0..1);
        }
        if let Some((_, bg, _, _)) = &self.text {
            p.set_bind_group(0, bg, &[]);
            p.draw(0..4, 0..1);
        }
    }

    /// The labels, white, drawn into one picture over the panel's area.
    fn labels(&mut self, gpu: &Gpu, v: &[f32; 16], (sw, sh): (u32, u32)) {
        let lines: Vec<String> = (0..self.count)
            .map(|i| format!("{} = {:.3}", self.sliders[i].name, v[i]))
            .collect();
        let key = format!("{sw}x{sh}:{}", lines.join("|"));
        if key == self.text_key {
            return;
        }
        self.text_key = key;
        // 0x487800: cell height 14/768 of the window plus 2, 10 to 16.
        let h = (sh * 14 / 768 + 2).clamp(10, 16) as u8;
        let face = self
            .faces
            .iter()
            .find(|f| f.h == h)
            .unwrap_or(&self.faces[0]);
        let (x0, y0) = self.at(0);
        let px = (x0 * sw as f32).round() as i32;
        let py = (y0 * sh as f32).round() as i32;
        let tw = (sw as i32 - px).clamp(1, 1024) as u32;
        let last = self.at(self.count - 1).1;
        let th = (((last - y0) * sh as f32) as i32 + i32::from(face.h) + 2).max(1) as u32;
        let mut img = vec![0u8; (tw * th * 4) as usize];
        for (i, line) in lines.iter().enumerate() {
            let ly = (self.at(i).1 * sh as f32).round() as i32 - py;
            let mut pen = 0i32;
            for c in line.bytes() {
                let g = &face.glyphs[usize::from(c.clamp(32, 126) - 32)];
                for gy in 0..i32::from(face.h) {
                    for gx in 0..i32::from(g.w) {
                        let a = g.bits[(gy * i32::from(g.w) + gx) as usize];
                        let (x, y) = (pen + i32::from(g.xoff) + gx, ly + gy);
                        if a == 0 || x < 0 || y < 0 || x >= tw as i32 || y >= th as i32 {
                            continue;
                        }
                        // Stored from the bottom row, like the pictures.
                        let o = (((th as i32 - 1 - y) * tw as i32 + x) * 4) as usize;
                        let a = a.max(img[o + 3]);
                        img[o..o + 4].copy_from_slice(&[255, 255, 255, a]);
                    }
                }
                pen += i32::from(g.adv);
            }
        }
        let rect = {
            let (x, y) = (px as f32 / sw as f32, py as f32 / sh as f32);
            let (w, hh) = (tw as f32 / sw as f32, th as f32 / sh as f32);
            [
                x * 2.0 - 1.0,
                1.0 - (y + hh) * 2.0,
                (x + w) * 2.0 - 1.0,
                1.0 - y * 2.0,
            ]
        };
        let fresh = !matches!(&self.text, Some((_, _, s, _)) if *s == (tw, th));
        if fresh {
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("slider labels"),
                size: wgpu::Extent3d {
                    width: tw,
                    height: th,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let buf = gpu.uniform("slider labels", 16);
            let bg = bind(
                gpu,
                &self.layout,
                &buf,
                &t.create_view(&Default::default()),
                &self.sampler,
            );
            self.bufs.push(buf);
            self.text = Some((t, bg, (tw, th), rect));
        }
        let Some((t, _, _, r)) = &mut self.text else {
            return;
        };
        *r = rect;
        gpu.queue.write_texture(
            t.as_image_copy(),
            &img,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(tw * 4),
                rows_per_image: Some(th),
            },
            wgpu::Extent3d {
                width: tw,
                height: th,
                depth_or_array_layers: 1,
            },
        );
        let b = self.bufs.last().expect("label buffer");
        gpu.queue.write_buffer(b, 0, bytemuck::cast_slice(&rect));
        let _ = (&self.bar, &self.button);
    }
}

fn bind(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    buf: &wgpu::Buffer,
    view: &wgpu::TextureView,
    s: &wgpu::Sampler,
) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("slider quad"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(s),
            },
        ],
    })
}
