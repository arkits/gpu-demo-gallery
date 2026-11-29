//! Renders one frame offscreen to a PNG: `shot DEMO_FOLDER OUT.png [W H] [PRESET] [SECONDS] [VIEW]`.
use human_head::{App, Files};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().collect();
    let files = Files::from_dir(std::path::Path::new(&a[1]))?;
    let out = &a[2];
    let w: u32 = a.get(3).map_or(Ok(1280), |s| s.parse())?;
    let h: u32 = a.get(4).map_or(Ok(800), |s| s.parse())?;
    let preset: usize = a.get(5).map_or(Ok(0), |s| s.parse())?;
    let secs: f64 = a.get(6).map_or(Ok(0.0), |s| s.parse())?;
    let view: u32 = a.get(7).map_or(Ok(0), |s| s.parse())?;
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        ..Default::default()
    }))?;
    let mut app = App::new(&files, device.clone(), queue.clone(), (w, h), &mut |_| {})?;
    app.demo.preset(&mut app.scene, preset);
    app.set_view(view);
    // Step the original's frames for SECONDS (30 a second).
    for _ in 0..(secs * 30.0) as usize {
        let t = app.demo.step_at;
        app.demo.step(&mut app.scene, t);
    }
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: human_head::render::WINDOW,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    app.render(&tex.create_view(&Default::default()))?;
    let row = (w * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (row * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely())?;
    let data = buf
        .slice(..)
        .get_mapped_range()
        .map_err(|e| format!("{e:?}"))?;
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        px.extend_from_slice(&data[(y * row) as usize..(y * row + w * 4) as usize]);
    }
    let f = std::fs::File::create(out)?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.write_header()?.write_image_data(&px)?;
    Ok(())
}
