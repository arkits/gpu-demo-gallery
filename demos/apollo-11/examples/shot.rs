//! Renders the demo at a time in the camera sequence to a PNG.
//!   cargo run --release --example shot -- SECONDS OUT.png [WIDTH HEIGHT]
use apollo_11::app::Demo;
use apollo_11::gpu::Gpu;
use apollo_11::ue::{Assets, PakFile};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let t: f32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let out = args.get(2).cloned().unwrap_or("target/shot.png".into());
    let w: u32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1280);
    let h: u32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(720);
    let pak = PakFile::open(Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let mut gpu = pollster::block_on(Gpu::new(&instance, None)).unwrap();
    // NO_BC=1: the path of GPUs without BC textures (decoded on the CPU).
    gpu.bc &= std::env::var_os("NO_BC").is_none();
    let res = std::env::var("SHADOW_RES").ok().and_then(|s| s.parse().ok()).unwrap_or(4096);
    let mut demo = Demo::new(Assets::new(Box::new(pak)), gpu, (w, h), res).unwrap();
    demo.time = t;
    let (cam, fade) = demo.camera();
    eprintln!("t {t}: camera {:?} fov {} fade {fade}", cam.location, cam.fov);
    let g = &demo.frame.r.gpu;
    let tex = g.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
    let view = tex.create_view(&Default::default());
    // eye adaptation needs history: the 3 s before, at 30 Hz
    let warm = std::env::var("WARMUP").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    for i in 0..warm {
        demo.time = (t - warm as f32 / 30.0 + i as f32 / 30.0).max(0.0);
        demo.render(&view, wgpu::TextureFormat::Rgba8Unorm);
    }
    demo.time = t;
    demo.render(&view, wgpu::TextureFormat::Rgba8Unorm);
    let g = &demo.frame.r.gpu;
    let row = (w * 4).div_ceil(256) * 256;
    let buf = g.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut enc = g.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: &tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    g.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let d = buf.slice(..).get_mapped_range().unwrap();
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let o = (y * row) as usize;
        px.extend_from_slice(&d[o..o + (w * 4) as usize]);
    }
    for p in px.chunks_mut(4) {
        p[3] = 255;
    }
    let f = std::fs::File::create(&out).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&px).unwrap();
    if std::env::var_os("APOLLO_TESS_DEBUG").is_some() {
        eprintln!("tess counters (points, indices, draws that did not fit): {:?}", demo.frame.r.tess.read_counters(&demo.frame.r.gpu));
    }
    if demo.frame.r.tess.overflowed {
        eprintln!("tessellation buffers overflowed");
    }
    if !demo.frame.missing.is_empty() {
        eprintln!("missing: {:?}", demo.frame.missing);
    }
    if let Ok(f) = std::env::var("SETTINGS") {
        let pats: Vec<&str> = if f == "1" { vec!["Exposure", "Bloom", "LensFlare", "Histogram"] } else { f.split(',').collect() };
        let mut v: Vec<_> = demo.frame.settings.values.iter().filter(|(k, _)| pats.iter().any(|p| k.contains(p))).collect();
        v.sort_by(|a, b| a.0.cmp(b.0));
        for (k, x) in v {
            eprintln!("  {k} = {x:?}");
        }
    }
    if std::env::var_os("HOT").is_some() {
        let t = &demo.frame.targets.scene_color;
        let (sw, sh) = (t.width(), t.height());
        let row = (sw * 8).div_ceil(256) * 256;
        let g = &demo.frame.r.gpu;
        let b = g.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * sh) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut e = g.device.create_command_encoder(&Default::default());
        e.copy_texture_to_buffer(t.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &b, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(sh) } }, t.size());
        g.queue.submit([e.finish()]);
        b.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let d = b.slice(..).get_mapped_range().unwrap();
        let mut px = Vec::new();
        for y in 0..sh {
            for x in 0..sw {
                let o = (y * row + x * 8) as usize;
                let c: Vec<f32> = (0..3).map(|k| half::f16::from_le_bytes([d[o + k * 2], d[o + k * 2 + 1]]).to_f32()).collect();
                px.push((c[0].max(c[1]).max(c[2]), x, y, c));
            }
        }
        // the top fifth (sky in most shots): brightest and mean
        let sky: Vec<f32> = px.iter().filter(|p| p.2 < sh / 5).map(|p| p.0).collect();
        let smax = sky.iter().cloned().fold(0.0f32, f32::max);
        eprintln!("top fifth: max {smax} mean {}", sky.iter().sum::<f32>() / sky.len() as f32);
        px.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let nan = px.iter().filter(|p| p.0.is_nan()).count();
        eprintln!("nan pixels {nan}; brightest:");
        for p in px.iter().filter(|p| !p.0.is_nan()).take(8) {
            eprintln!("  {:?} at {},{}", p.3, p.1, p.2);
        }
    }
    eprintln!("exposure {}", demo.frame.bloom.read_exposure(&demo.frame.r.gpu));
    eprintln!("wrote {out}");
}
