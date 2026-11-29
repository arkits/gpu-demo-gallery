//! Native front end: windowed player and headless screenshots.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use crate::content::{self, Dir, Files};
use crate::model::GpuModel;
use crate::render::{Entry, Tracer};
use crate::sbf::Sbf;
use crate::session::Session;
use crate::shader::Sources;
use crate::Error;

pub fn sources(files: &dyn Files) -> Result<Sources, Error> {
    let exe = files.read("DesignGarage.exe")?;
    let r = content::resources(&exe)?;
    Sources::parse(&r.raygen, &[&r.uber, &r.phong, &r.metal, &r.glass, &r.carpaint])
}

pub fn load_model(files: &dyn Files, path: &str) -> Result<GpuModel, Error> {
    let t = Instant::now();
    let bytes = files.read(path)?;
    let model = Sbf::new(&bytes)?.model()?;
    let g = GpuModel::from_sbf(model);
    eprintln!("{path}: {} triangles, {} textures, {:.1}s", g.tris.len(), g.textures.len(), t.elapsed().as_secs_f32());
    Ok(g)
}

pub fn device(compatible: Option<&wgpu::Surface>) -> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue), Error> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    device_with(instance, compatible)
}

pub fn device_with(instance: wgpu::Instance, compatible: Option<&wgpu::Surface>) -> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue), Error> {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: compatible,
        force_fallback_adapter: false,
        apply_limit_buckets: false,
    }))?;
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits {
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            max_buffer_size: limits.max_buffer_size,
            max_storage_buffers_per_shader_stage: limits.max_storage_buffers_per_shader_stage.min(16),
            ..wgpu::Limits::default()
        },
        ..Default::default()
    }))?;
    Ok((instance, adapter, device, queue))
}

fn data_dir(args: &[String]) -> PathBuf {
    if let Some(i) = args.iter().position(|a| a == "--data") {
        return PathBuf::from(&args[i + 1]);
    }
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf()));
    for c in [PathBuf::from("data"), PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("data")].into_iter().chain(exe_dir.map(|d| d.join("data"))) {
        if c.join("DesignGarage.exe").exists() {
            return c;
        }
    }
    PathBuf::from("data")
}

pub fn run() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().collect();
    let files = Dir::open(&data_dir(&args))?;
    if let Some(i) = args.iter().position(|a| a == "--shot") {
        let out = args.get(i + 1).cloned().unwrap_or("shot.png".into());
        let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
        let scene = opt("--scene").unwrap_or("Default.sf".into());
        let iters: u32 = opt("--iterations").and_then(|v| v.parse().ok()).unwrap_or(64);
        let entry = if opt("--entry").as_deref() == Some("whitted") { Entry::Whitted } else { Entry::MonteCarlo };
        let w: u32 = opt("--width").and_then(|v| v.parse().ok()).unwrap_or(1024);
        let h: u32 = opt("--height").and_then(|v| v.parse().ok()).unwrap_or(768);
        let cam: usize = opt("--camera").and_then(|v| v.parse().ok()).unwrap_or(0);
        return shot(&files, &scene, entry, iters, w, h, cam, &out);
    }
    crate::app::run_window(files)
}

pub fn shot(files: &Dir, scene: &str, entry: Entry, iters: u32, w: u32, h: u32, cam: usize, out: &str) -> Result<(), Error> {
    let src = sources(files)?;
    let (_i, _a, device, queue) = device(None)?;
    let t = Instant::now();
    let mut tracer = Tracer::new(device, queue, &src, wgpu::TextureFormat::Rgba8Unorm)?;
    eprintln!("pipelines {:.1}s", t.elapsed().as_secs_f32());
    let mut session = Session::new(&src);
    let mut cache: HashMap<String, ()> = HashMap::new();
    let _ = &mut cache;
    session.load_scene(files, scene, &mut |p| load_model(files, p))?;
    if cam < session.cameras.len() {
        session.view = session.cameras[cam];
    }
    let env = session.env.as_ref().ok_or("scene without environment")?;
    let veh = session.vehicle.as_ref().ok_or("scene without vehicle")?;
    tracer.set_scene(&env.model, &veh.model);
    tracer.set_materials(&session.material_words());
    let radius = tracer.scene().unwrap().radius;
    let ctx = session.context(w as f32 / h as f32, radius);
    let target = tracer.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let t = Instant::now();
    for i in 0..iters {
        let mut enc = tracer.device.create_command_encoder(&Default::default());
        tracer.launch(entry, &ctx, w, h, i, &mut enc);
        tracer.queue.submit([enc.finish()]);
        if i % 8 == 7 {
            let _ = tracer.device.poll(wgpu::PollType::wait_indefinitely());
        }
    }
    let mut enc = tracer.device.create_command_encoder(&Default::default());
    let post = session.post();
    tracer.present(&mut enc, entry, &post, &target.create_view(&Default::default()), w, h);
    let bpr = (w * 4).div_ceil(256) * 256;
    let buf = tracer.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (bpr * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) } },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    tracer.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = tracer.device.poll(wgpu::PollType::wait_indefinitely());
    eprintln!("{iters} iterations {:.2}s", t.elapsed().as_secs_f32());
    let data = buf.slice(..).get_mapped_range()?;
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        px.extend_from_slice(&data[(y * bpr) as usize..(y * bpr + w * 4) as usize]);
    }
    let f = std::fs::File::create(out)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header()?.write_image_data(&px)?;
    eprintln!("wrote {out}");
    Ok(())
}
