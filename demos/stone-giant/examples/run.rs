//! Plays the demo headless at a fixed step and saves frames:
//! `cargo run --release --example run -- [--enter T]... [--key T F1|F2|F3|F4|P|O|Space]... [--shot T out.png]... [--fps 60] [--size WxH]`
use stone_giant::game::Key;
use stone_giant::gpu::Gpu;
use stone_giant::player::Player;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut enters = Vec::new();
    let mut shots = Vec::new();
    let mut fps = 60.0f32;
    let (mut w, mut h) = (1280u32, 720u32);
    let mut i = 0;
    while i < a.len() {
        match a[i].as_str() {
            "--enter" => {
                enters.push((a[i + 1].parse::<f32>().unwrap(), Key::Enter));
                i += 2;
            }
            "--key" => {
                let k = match a[i + 2].as_str() {
                    "F1" => Key::F1,
                    "F2" => Key::F2,
                    "F3" => Key::F3,
                    "F4" => Key::F4,
                    "P" => Key::P,
                    "O" => Key::O,
                    "Space" => Key::Space,
                    _ => Key::Enter,
                };
                enters.push((a[i + 1].parse::<f32>().unwrap(), k));
                i += 3;
            }
            "--shot" => {
                shots.push((a[i + 1].parse::<f32>().unwrap(), a[i + 2].clone()));
                i += 3;
            }
            "--fps" => {
                fps = a[i + 1].parse().unwrap();
                i += 2;
            }
            "--size" => {
                let (x, y) = a[i + 1].split_once('x').unwrap();
                w = x.parse().unwrap();
                h = y.parse().unwrap();
                i += 2;
            }
            _ => panic!("unknown {}", a[i]),
        }
    }
    let dir = std::env::var_os("STONE_GIANT_DATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "data".into());
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let bundles = stone_giant::app::bundles_from_dir(&dir).unwrap();
    let mut p = pollster::block_on(Player::create(&inst, None, (w, h), bundles)).unwrap();
    p.gpu
        .device
        .on_uncaptured_error(std::sync::Arc::new(|e| eprintln!("wgpu: {e:?}")));
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let target = p.gpu.device.create_texture(&wgpu::TextureDescriptor {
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
    let end = shots.iter().map(|s| s.0).fold(0.0, f32::max);
    let dt = 1.0 / fps;
    let mut t = 0.0f32;
    let mut frame = 0u32;
    let t0 = std::time::Instant::now();
    while t <= end + dt * 0.5 {
        for &(e, k) in &enters {
            if e >= t && e < t + dt {
                p.input.pressed.insert(k);
            }
        }
        p.step(dt, &tv);
        for v in p.take_started() {
            eprintln!(
                "t={t:.2} sound {} {:?}",
                v.name,
                p.sound(&v.name)
                    .and_then(stone_giant::audio::decode)
                    .map(|d| (d.channels, d.rate, d.samples.len()))
            );
        }
        if let Some((_, out)) = shots.iter().find(|s| s.0 >= t && s.0 < t + dt) {
            save(&p.gpu, &target, w, h, out);
            eprintln!("t={t:.2} state={:?} -> {out}", p.game.state);
        }
        t += dt;
        frame += 1;
        if frame.is_multiple_of(600) {
            p.gpu.device.poll(wgpu::PollType::wait_indefinitely()).ok();
        }
    }
    eprintln!("{frame} frames in {:?}", t0.elapsed());
}

fn save(gpu: &Gpu, target: &wgpu::Texture, w: u32, h: u32, out: &str) {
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
    let data = buf.slice(..).get_mapped_range().unwrap();
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for c in data[(y * bpr) as usize..(y * bpr + w * 4) as usize].chunks_exact(4) {
            px.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    let f = std::fs::File::create(out).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data(&px).unwrap();
}
