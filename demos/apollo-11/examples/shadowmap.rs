//! Renders a frame and saves the last cascade's shadow depth map as a PNG.
//!   cargo run --release --example shadowmap -- SECONDS OUT.png
use apollo_11::app::Demo;
use apollo_11::gpu::Gpu;
use apollo_11::ue::{Assets, PakFile};
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let t: f32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(17.0);
    let out = args.get(2).cloned().unwrap_or("target/shadowmap.png".into());
    let pak = PakFile::open(Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let gpu = pollster::block_on(Gpu::new(&instance, None)).unwrap();
    let res = 2048;
    let mut demo = Demo::new(Assets::new(Box::new(pak)), gpu, (640, 360), res).unwrap();
    demo.time = t;
    let g = &demo.frame.r.gpu;
    let tex = g.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 640, height: 360, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[] });
    let view = tex.create_view(&Default::default());
    demo.render(&view, wgpu::TextureFormat::Rgba8Unorm);
    let g = &demo.frame.r.gpu;
    let n = demo.frame.st.size;
    let row = (n * 4).div_ceil(256) * 256;
    let buf = g.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * n) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    let mut enc = g.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture: &demo.frame.st.depth, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::DepthOnly },
        wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(n) } },
        wgpu::Extent3d { width: n, height: n, depth_or_array_layers: 1 },
    );
    g.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let d = buf.slice(..).get_mapped_range().unwrap();
    let mut px = Vec::with_capacity((n * n) as usize);
    for y in 0..n {
        let r: &[f32] = bytemuck::cast_slice(&d[(y * row) as usize..(y * row + n * 4) as usize]);
        px.extend(r.iter().map(|v| ((1.0 - v.clamp(0.0, 1.0)).powf(0.3) * 255.0) as u8));
    }
    let f = std::fs::File::create(&out).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), n, n);
    e.set_color(png::ColorType::Grayscale);
    e.write_header().unwrap().write_image_data(&px).unwrap();
    eprintln!("wrote {out}");
}
