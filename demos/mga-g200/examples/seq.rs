//! seq DATA OUT.png FROM TO: draws every frame from FROM to TO seconds (so the
//! kept picture is as in a real run) and saves the last.
use mga_g200::data::Files;
use mga_g200::demo::Demo;
use mga_g200::gpu::{Device, Gpu};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let files = Files::from_path(std::path::Path::new(&a[1])).unwrap();
    let (from, to): (f64, f64) = (a[3].parse().unwrap(), a[4].parse().unwrap());
    let gpu = Gpu::headless().unwrap();
    let fmt = wgpu::TextureFormat::Rgba8Unorm;
    let mut dev = Device::new(&gpu, fmt);
    let (w, h) = (1024, 768);
    let mut demo = Demo::new(files).unwrap();
    demo.run_for(from);
    let tex = gpu.target((w, h), fmt, 1);
    let n = ((to - from) * 60.0).round() as usize;
    for _ in 0..n {
        demo.run_for(1.0 / 60.0);
        dev.begin((w, h));
        demo.draw(&gpu, &mut dev);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        dev.finish(&gpu, &mut demo.c.tex, &mut enc, &tex.create_view(&Default::default()));
        gpu.queue.submit([enc.finish()]);
    }
    let px = gpu.read(&tex);
    let f = std::fs::File::create(&a[2]).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&px).unwrap();
}
