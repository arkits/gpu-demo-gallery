//! Frame time at points of the camera sequence, the GPU waited for.
//!   cargo run --release --example bench -- [WIDTH HEIGHT] [SECONDS...]
use apollo_11::app::Demo;
use apollo_11::gpu::Gpu;
use apollo_11::ue::{Assets, PakFile};
use std::path::Path;
use std::time::Instant;

fn main() {
    let args: Vec<f32> = std::env::args().skip(1).filter_map(|s| s.parse().ok()).collect();
    let (w, h) = (args.first().map_or(1280, |v| *v as u32), args.get(1).map_or(720, |v| *v as u32));
    let times: Vec<f32> = if args.len() > 2 { args[2..].to_vec() } else { vec![5.0, 30.0, 60.0, 90.0] };
    let pak = PakFile::open(Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let gpu = pollster::block_on(Gpu::new(&instance, None)).unwrap();
    let res = std::env::var("SHADOW_RES").ok().and_then(|s| s.parse().ok()).unwrap_or(9000).min(gpu.device.limits().max_texture_dimension_2d);
    let mut demo = Demo::new(Assets::new(Box::new(pak)), gpu, (w, h), res).unwrap();
    let g = demo.frame.r.gpu.device.clone();
    let tex = g.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
    let view = tex.create_view(&Default::default());
    eprintln!("{w}x{h}, shadow {res}");
    for t in times {
        let mut ms = Vec::new();
        let mut cpu = Vec::new();
        let (mut patches, mut differing, mut overflowed) = (0, 0, false);
        for i in 0..40 {
            demo.time = t + i as f32 / 60.0;
            let s = Instant::now();
            demo.render(&view, wgpu::TextureFormat::Rgba8Unorm);
            cpu.push(s.elapsed().as_secs_f64() * 1000.0);
            g.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            ms.push(s.elapsed().as_secs_f64() * 1000.0);
            // what the shadow passes' use of the base pass's tessellation rests on
            if i % 10 == 9 {
                let (n, d) = demo.frame.r.tess.factor_differences(&demo.frame.r.gpu);
                patches += n;
                differing += d;
                let c = demo.frame.r.tess.read_counters(&demo.frame.r.gpu);
                overflowed |= c[2] > 0 || demo.frame.r.tess.overflowed;
            }
        }
        let tail = &mut ms[10..];
        tail.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if let Some(p) = apollo_11::gpu::timing() {
            let passes = p.read(&demo.frame.r.gpu);
            let all: f64 = passes.iter().map(|p| p.1).sum();
            for (l, ms, n) in passes {
                println!("    {ms:6.2} ms  {l} x{n}");
            }
            println!("    {all:6.2} ms  in timed passes");
        }
        let c = &mut cpu[10..];
        c.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "t {t:6.1}: median {:6.2} ms, worst {:6.2} ms, of which recording {:6.2} ms; {differing} of {patches} shared patches differ in a factor{}",
            tail[tail.len() / 2],
            tail[tail.len() - 1],
            c[c.len() / 2],
            if overflowed { "; TESSELLATION OVERFLOWED" } else { "" }
        );
    }
}
