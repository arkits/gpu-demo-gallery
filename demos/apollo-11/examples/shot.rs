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
    let gpu = pollster::block_on(Gpu::new(&instance, None)).unwrap();
    let res = std::env::var("SHADOW_RES").ok().and_then(|s| s.parse().ok()).unwrap_or(4096);
    let mut demo = Demo::new(Assets::new(Box::new(pak)), gpu, (w, h), res).unwrap();
    demo.time = t;
    let (cam, fade) = demo.camera();
    eprintln!("t {t}: camera {:?} fov {} fade {fade}", cam.location, cam.fov);
    let g = &demo.frame.r.gpu;
    let tex = g.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
    let view = tex.create_view(&Default::default());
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
        eprintln!("tess counters (points, indices, overflowed patches): {:?}", demo.frame.r.tess.read_counters(&demo.frame.r.gpu));
    }
    if demo.frame.r.tess.overflowed {
        eprintln!("tessellation buffers overflowed");
    }
    if !demo.frame.missing.is_empty() {
        eprintln!("missing: {:?}", demo.frame.missing);
    }
    eprintln!("wrote {out}");
}
