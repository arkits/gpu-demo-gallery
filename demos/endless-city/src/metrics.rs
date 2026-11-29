use bytemuck::{Pod, Zeroable};

const COLUMNS: usize = 23;
const ROWS: usize = 3;
const GLYPH_VECTORS: usize = (COLUMNS * ROWS).div_ceil(4);

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Overlay {
    viewport: [f32; 4],
    glyphs: [[u32; 4]; GLYPH_VECTORS],
}

#[derive(Default)]
pub struct Metrics {
    previous: Option<f64>,
    elapsed: f64,
    frames: u32,
    frame_ms: Option<f64>,
}

impl Metrics {
    pub fn presented(&mut self, timestamp: f64) {
        if let Some(previous) = self.previous.replace(timestamp) {
            let dt = timestamp - previous;
            // A suspended tab or sleeping computer starts a fresh sample window.
            if !(0.0..=2.0).contains(&dt) {
                *self = Self {
                    previous: Some(timestamp),
                    ..Self::default()
                };
            } else {
                self.elapsed += dt;
                self.frames += 1;
                if self.elapsed >= 0.35 {
                    self.frame_ms = Some(self.elapsed * 1000.0 / f64::from(self.frames));
                    self.elapsed = 0.0;
                    self.frames = 0;
                }
            }
        }
    }
}

pub struct Hud {
    uniform: wgpu::Buffer,
    resources: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

impl Hud {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        tessellation: &wgpu::Buffer,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("../shaders/metrics.wgsl"));
        let mut target: wgpu::ColorTargetState = format.into();
        target.blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Performance metrics"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("hud_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("hud_fs"),
                targets: &[Some(target)],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Metrics display"),
            size: size_of::<Overlay>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let resources = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Metrics display"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: tessellation.as_entire_binding(),
                },
            ],
        });
        Self {
            uniform,
            resources,
            pipeline,
        }
    }

    pub fn update(
        &self,
        queue: &wgpu::Queue,
        metrics: &Metrics,
        size: (u32, u32),
        triangles: u64,
        adaptive: bool,
        lights: usize,
    ) {
        let timing = metrics.frame_ms.map_or_else(
            || String::from("-- FPS        -- MS"),
            |ms| format!("{:>4.0} FPS  {:>7.1} MS", (1000.0 / ms).min(9999.0), ms),
        );
        let mesh = "          TRIS";
        let lamps = format!("{lights:>9} LIGHTS");
        let mut display = Overlay {
            viewport: [
                size.0 as f32,
                size.1 as f32,
                triangles as f32,
                f32::from(adaptive),
            ],
            glyphs: [[0; 4]; GLYPH_VECTORS],
        };
        for (row, text) in [timing.as_str(), mesh, lamps.as_str()].iter().enumerate() {
            for (col, ch) in text.bytes().take(COLUMNS).enumerate() {
                let index = row * COLUMNS + col;
                display.glyphs[index / 4][index % 4] = glyph(ch);
            }
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&display));
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.resources, &[]);
        pass.draw(0..6, 0..1);
    }
}

fn glyph(ch: u8) -> u32 {
    // The seven nibbles are the pixel rows, from top to bottom.
    let rows = match ch {
        b'0' => 0x6999996u32,
        b'1' => 0x2622227,
        b'2' => 0x691248f,
        b'3' => 0xe11211e,
        b'4' => 0x26aaf22,
        b'5' => 0xf88e11e,
        b'6' => 0x688e996,
        b'7' => 0xf112244,
        b'8' => 0x6996996,
        b'9' => 0x6997116,
        b'F' => 0xf88e888,
        b'P' => 0xe99e888,
        b'S' => 0x788611e,
        b'M' => 0x9ff9999,
        b'T' => 0xf666666,
        b'R' => 0xe99eaa9,
        b'I' => 0xe44444e,
        b'L' => 0x888888f,
        b'G' => 0x788b997,
        b'H' => 0x999f999,
        b'.' => 0x0000002,
        b'-' => 0x000f000,
        _ => 0,
    };
    rows
}
