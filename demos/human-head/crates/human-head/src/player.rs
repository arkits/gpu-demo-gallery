//! The demo in a window or a canvas: the surface, the input as the viewer takes it (mouse
//! positions as window fractions from the top left; a press goes to the menus first and, if
//! they take it, the drag does not move anything, as the navigators check), keys and the
//! menu callbacks of `0x40e520`.
use wgpu::CurrentSurfaceTexture as Acquired;

use crate::demo::{self, Nav};
use crate::ui::Event;
use crate::{App, Error, Files};

pub struct Player {
    pub app: App,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    target: wgpu::Texture,
    blit: (wgpu::RenderPipeline, wgpu::BindGroupLayout, wgpu::Sampler),
    /// Window pixels per menu pixel.
    pub scale: f32,
    mouse: [f32; 2],
    buttons: [bool; 3],
    /// The last press went to a menu.
    menu_took: bool,
    pub quit: bool,
}

const BLIT: &str = "
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
struct O { @builtin(position) p: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> O {
  let x = f32((i << 1u) & 2u); let y = f32(i & 2u);
  var o: O; o.p = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0); o.uv = vec2<f32>(x, y); return o;
}
@fragment fn fs(i: O) -> @location(0) vec4<f32> { return textureSampleLevel(t, s, i.uv, 0.0); }";

impl Player {
    pub async fn new(
        instance: &wgpu::Instance,
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        size: (u32, u32),
        scale: f32,
        files: &Files,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Self, Error> {
        let surface = instance.create_surface(target)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await?;
        let mut limits =
            wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
        limits.max_texture_dimension_2d = adapter.limits().max_texture_dimension_2d.max(4096);
        limits.max_color_attachment_bytes_per_sample =
            adapter.limits().max_color_attachment_bytes_per_sample;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: None,
                required_limits: limits,
                ..Default::default()
            })
            .await?;
        let mut config = surface
            .get_default_config(&adapter, size.0.max(1), size.1.max(1))
            .ok_or("surface not supported by this adapter")?;
        let caps = surface.get_capabilities(&adapter);
        // The demo writes gamma-space values; show them as they are.
        config.format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(config.format);
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&device, &config);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("present"),
            source: wgpu::ShaderSource::Wgsl(BLIT.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(config.format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&Default::default());
        let app = App::new(
            files,
            device.clone(),
            queue,
            (config.width, config.height),
            progress,
        )?;
        let target = Self::make_target(&device, config.width, config.height);
        let mut p = Player {
            app,
            surface,
            config,
            target,
            blit: (pipe, bgl, sampler),
            scale,
            mouse: [0.0; 2],
            buttons: [false; 3],
            menu_took: false,
            quit: false,
        };
        p.app.ui.px = (
            p.config.width as f32 / scale,
            p.config.height as f32 / scale,
        );
        Ok(p)
    }

    fn make_target(device: &wgpu::Device, w: u32, h: u32) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::render::WINDOW,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    pub fn resize(&mut self, w: u32, h: u32, scale: f32) {
        let max = self.app.renderer.device.limits().max_texture_dimension_2d;
        let (w, h) = (w.clamp(1, max), h.clamp(1, max));
        self.scale = scale;
        self.app.ui.px = (w as f32 / scale, h as f32 / scale);
        if (w, h) != (self.config.width, self.config.height) {
            (self.config.width, self.config.height) = (w, h);
            self.surface
                .configure(&self.app.renderer.device, &self.config);
            self.target = Self::make_target(&self.app.renderer.device, w, h);
            if let Err(e) = self.app.resize((w, h)) {
                eprintln!("{e}");
            }
        }
    }

    /// Advances to `now` (seconds) and draws. False if the surface was unavailable.
    pub fn frame(&mut self, now: f64) -> bool {
        self.app.update(now);
        let device = self.app.renderer.device.clone();
        let view = self.target.create_view(&Default::default());
        if let Err(e) = self.app.render(&view) {
            eprintln!("{e}");
        }
        let frame = match self.surface.get_current_texture() {
            Acquired::Success(t) | Acquired::Suboptimal(t) => t,
            Acquired::Outdated | Acquired::Lost => {
                self.surface.configure(&device, &self.config);
                return false;
            }
            _ => return false,
        };
        let out = frame.texture.create_view(&Default::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.blit.1,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.blit.2),
                },
            ],
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&self.blit.0);
            rp.set_bind_group(0, &bg, &[]);
            rp.draw(0..3, 0..1);
        }
        self.app.renderer.queue.submit([enc.finish()]);
        self.app.renderer.queue.present(frame);
        true
    }

    fn at(&self, x: f64, y: f64) -> [f32; 2] {
        [
            x as f32 / self.config.width as f32,
            y as f32 / self.config.height as f32,
        ]
    }

    /// A mouse button (0 left, 1 middle, 2 right) at a point of the surface in pixels.
    pub fn mouse_button(&mut self, b: usize, down: bool, x: f64, y: f64) {
        let p = self.at(x, y);
        self.mouse = p;
        if b < 3 {
            self.buttons[b] = down;
        }
        if down {
            self.menu_took = false;
            if b == 0 {
                let (took, events) = self.app.ui.press(p[0], p[1]);
                self.menu_took = took;
                for e in events {
                    self.event(e);
                }
            }
        } else {
            self.app.ui.release();
        }
    }

    /// The mouse moving to a point of the surface in pixels.
    pub fn mouse_move(&mut self, x: f64, y: f64) {
        let p = self.at(x, y);
        let (dx, dy) = (p[0] - self.mouse[0], p[1] - self.mouse[1]);
        self.mouse = p;
        if self.app.ui.dragging() {
            for e in self.app.ui.drag(p[0]) {
                self.event(e);
            }
            return;
        }
        if self.menu_took {
            return;
        }
        self.app
            .demo
            .drag(&mut self.app.scene, dx, dy, self.buttons);
    }

    fn event(&mut self, e: Event) {
        let s = &mut self.app.scene;
        match e {
            Event::Slider { callback, value } => match callback.as_str() {
                "waxy_cb" => demo::waxy(s, value),
                "ambient_cb" => demo::ambient(s, value),
                "background_cb" => demo::background(s, value),
                "chrome_cb" => demo::chrome(s, value),
                "bump_cb" => demo::bump(s, value),
                _ => {}
            },
            Event::Button { callback, on, .. } => match callback.as_str() {
                "help_cb" => self.app.ui.set_visible("box_help", on),
                "quit_cb" => self.quit = true,
                "camera_cb" | "model_cb" | "light1_cb" | "light2_cb" => {
                    let (nav, me) = match callback.as_str() {
                        "camera_cb" => (Nav::Camera, "button_camera"),
                        "model_cb" => (Nav::Model, "button_model"),
                        "light1_cb" => (Nav::Light1, "button_light1"),
                        _ => (Nav::Light2, "button_light2"),
                    };
                    // 0x40ddf0...: this button on, the other three off.
                    for b in [
                        "button_camera",
                        "button_model",
                        "button_light1",
                        "button_light2",
                    ] {
                        self.app.ui.set_on(b, b == me);
                    }
                    self.app.demo.nav = nav;
                }
                c => {
                    if let Some(n) = c
                        .strip_prefix("preset")
                        .and_then(|r| r.strip_suffix("_cb"))
                        .and_then(|n| n.parse::<usize>().ok())
                        && (1..=6).contains(&n)
                    {
                        self.app.demo.preset(s, n - 1);
                    }
                }
            },
        }
    }

    /// A typed key (`0x411eb0`). Returns true to quit.
    pub fn key(&mut self, c: char) -> bool {
        let d = &mut self.app.demo;
        match c {
            '0'..='5' => self.app.set_view(c as u32 - '0' as u32),
            'a' => d.spin_on = !d.spin_on,
            // DAT_0054b83c is never written: 'A' puts the spin back to 0.
            'A' => d.angle = 0.0,
            '-' => d.speed *= 0.9,
            '=' => d.speed *= 1.1,
            'w' | 'W' => self.app.renderer.wireframe = !self.app.renderer.wireframe,
            '\u{1b}' => return true,
            _ => {}
        }
        false
    }

    /// F1 (special key 0x81): the help box.
    pub fn help_key(&mut self) {
        let v = self.app.ui.is_visible("box_help");
        self.app.ui.set_visible("box_help", !v);
    }
}
