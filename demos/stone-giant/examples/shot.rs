//! Renders one frame offscreen: `cargo run --release --example shot -- out.png [w h]`.
use glam::Mat4;
use stone_giant::app;
use stone_giant::gpu::Gpu;
use stone_giant::render::frame::{Scene, View};
use stone_giant::scene::Resources;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let out = a.first().cloned().unwrap_or("target/shot.png".into());
    let w: u32 = a.get(1).and_then(|s| s.parse().ok()).unwrap_or(1280);
    let h: u32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(720);
    let dir = std::env::var_os("STONE_GIANT_DATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "data".into());
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).expect("adapter");
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features()
            & (wgpu::Features::TEXTURE_COMPRESSION_BC | wgpu::Features::POLYGON_MODE_LINE),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .expect("device");
    device.on_uncaptured_error(std::sync::Arc::new(|e| eprintln!("wgpu: {e}")));
    let gpu = Gpu::new(device, queue);
    let mut res = Resources::new(&gpu, app::bundles_from_dir(&dir).unwrap());
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut r = app::load_renderer(&gpu, &mut res, format).unwrap();
    r.resize(&gpu, w, h);
    let mut insts = Vec::new();
    let only = std::env::var("STONE_GIANT_ONLY").ok();
    for u in app::LEVEL_UNITS {
        if let Some(o) = &only
            && !u.contains(o.as_str())
            && u != "units/cave/cave"
        {
            continue;
        }
        if let Some(i) = app::spawn(&gpu, &mut res, u, Mat4::IDENTITY) {
            insts.push(i);
        }
    }
    if only.is_none()
        && let Some(mut g) = app::spawn(&gpu, &mut res, "units/giant/giant", Mat4::IDENTITY)
    {
        g.start_animation();
        if let Some(p) = &mut g.player {
            p.event(stone_giant::res::hash::h32("idle"));
        }
        let t: f32 = std::env::var("STONE_GIANT_T")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(2.0);
        let mut el = 0.0;
        while el < t {
            g.animate(1.0 / 60.0);
            el += 1.0 / 60.0;
        }
        insts.push(g);
    }
    let cave = &insts[0];
    let cam = cave
        .node("idle_camera_start")
        .map(|n| cave.world[n])
        .unwrap_or(Mat4::IDENTITY);
    let mut lights = Vec::new();
    for i in &insts {
        lights.extend(app::unit_lights(i));
    }
    eprintln!("{} units, {} lights", insts.len(), lights.len());
    // Level:_spawn_effects
    let mut systems = Vec::new();
    let giant_leafs = insts
        .iter()
        .find(|i| i.res.name == "units/giant/giant")
        .map(|g| g.world[g.node("e_leafs").unwrap_or(0)]);
    for (name, pose) in [
        (
            "assets/fx/atmosphere",
            Some(Mat4::from_translation(glam::Vec3::new(7.902, 0.0, 0.763))),
        ),
        ("assets/fx/leafs", giant_leafs),
    ] {
        let Some(pose) = pose else { continue };
        let Some(e) = res
            .bundles
            .get_named(stone_giant::res::bundle::kind::particles(), name)
            .and_then(stone_giant::particles::parse)
        else {
            continue;
        };
        systems.push((
            name,
            stone_giant::particles::System::new(std::rc::Rc::new(e), 0, pose, 1),
        ));
    }
    let pv = stone_giant::particles::View {
        camera_pos: cam.w_axis.truncate(),
        camera_forward: cam.y_axis.truncate(),
    };
    let pt: f32 = std::env::var("STONE_GIANT_PT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5.0);
    let mut particles = Vec::new();
    for (name, sys) in &mut systems {
        let mut el = 0.0;
        while el < pt {
            sys.update(1.0 / 60.0, &|_| None);
            el += 1.0 / 60.0;
        }
        sys.write_vertices(&pv, None);
        let mats = res.materials(&gpu, name);
        for (vis, verts, count) in sys.batches() {
            if let Some(m) = mats.iter().find(|m| m.mat.name == vis.material) {
                particles.push(stone_giant::render::frame::ParticleDraw {
                    material: m.clone(),
                    vis: vis.clone(),
                    vertices: verts.to_vec(),
                    count,
                    depth: 0.0,
                });
            }
        }
        eprintln!("{name}: {} particles", sys.particle_count());
    }
    let scene = Scene {
        instances: insts.iter().collect(),
        particles,
        lights,
        gui: Vec::new(),
        env_values: Default::default(),
    };
    let view = View {
        camera: cam,
        fov: std::f32::consts::FRAC_PI_4,
        near: 0.1,
        far: 10000.0,
        time: 0.0,
        dt: 1.0 / 60.0,
    };
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let tv = target.create_view(&Default::default());
    let t0 = std::time::Instant::now();
    for _ in 0..2 {
        r.render(&gpu, &scene, &view, &tv);
    }
    let bpr = (w * 4).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (bpr * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    eprintln!("rendered in {:?}", t0.elapsed());
    eprintln!("tess counters {:?}", r.tess_counters(&gpu));
    let data = buf.slice(..).get_mapped_range().unwrap();
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let row = &data[(y * bpr) as usize..(y * bpr + w * 4) as usize];
        for c in row.chunks_exact(4) {
            px.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    let f = std::fs::File::create(&out).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data(&px).unwrap();
    eprintln!("wrote {out}");
}
