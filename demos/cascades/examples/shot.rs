//! shot DATA PRESET FRAMES OUT.png [W H]: renders a preset offscreen after
//! building for FRAMES frames, and saves the last one.
use cascades::Error;
use cascades::data::Files;
use cascades::demo::Demo;
use cascades::gpu::Gpu;

fn main() -> Result<(), Error> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let files = Files::from_path(std::path::Path::new(&a[0]))?;
    let preset = &a[1];
    let frames: u32 = a[2].parse()?;
    let out = &a[3];
    let (w, h) = (
        a.get(4).map_or(Ok(1024), |s| s.parse())?,
        a.get(5).map_or(Ok(768), |s| s.parse())?,
    );
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let gpu = pollster::block_on(Gpu::from_adapter(&adapter))?;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut demo = Demo::new(&gpu, &files, format)?;
    demo.build_limit = Some(16);
    demo.st.manual = std::env::var_os("AUTO").is_none();
    demo.show_overlays = false;
    if let Some(seed) = std::env::var("SEED").ok().and_then(|s| s.parse().ok()) {
        demo.seed_clock(seed);
    }
    demo.step(&files, 0.0)?;
    if preset != "random" {
        let name = demo
            .presets()
            .iter()
            .find(|p| p.contains(preset.as_str()))
            .cloned()
            .ok_or("no such preset")?;
        demo.load_preset(&files, &name)?;
    }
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
    let view = target.create_view(&Default::default());
    // KEYS=c@100,f@300: press a key at a frame.
    let keys: Vec<(String, u32)> = std::env::var("KEYS")
        .unwrap_or_default()
        .split(',')
        .filter_map(|k| {
            k.split_once('@')
                .map(|(a, b)| (a.to_string(), b.parse().unwrap_or(0)))
        })
        .collect();
    for i in 0..frames {
        for (k, at) in &keys {
            if *at == i {
                demo.key(k);
            }
        }
        if i > 0 {
            demo.step(&files, f64::from(i) / 60.0)?;
        }
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        demo.draw(&gpu, &files, &mut enc, &view, (w, h))?;
        gpu.queue.submit([enc.finish()]);
        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
    }
    eprintln!("{}", demo.report());
    let row = (w * 4).next_multiple_of(256);
    let buf = gpu.buffer("readback", u64::from(row * h), wgpu::BufferUsages::MAP_READ);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        target.as_image_copy(),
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
    gpu.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
    let data = buf
        .slice(..)
        .get_mapped_range()
        .map_err(|e| format!("{e:?}"))?;
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let r = &data[(y * row) as usize..(y * row + w * 4) as usize];
        px.extend_from_slice(r);
    }
    let file = std::fs::File::create(out)?;
    let mut e = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header()?.write_image_data(&px)?;
    Ok(())
}
