//! shot DATA OUT.png SECONDS... : frames of the demo (logic at 60 Hz), 1024x768.
//! With several times, OUT gets the time appended.
use mga_g200::data::Files;
use mga_g200::demo::Demo;
use mga_g200::gpu::{Device, Gpu};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let files = Files::from_path(std::path::Path::new(&a[1])).unwrap();
    let out = &a[2];
    let times: Vec<f64> = a[3..].iter().map(|t| t.parse().unwrap()).collect();
    let gpu = Gpu::headless().unwrap();
    let fmt = wgpu::TextureFormat::Rgba8Unorm;
    let mut dev = Device::new(&gpu, fmt);
    let (w, h) = (1024, 768);
    let mut demo = Demo::new(files).unwrap();
    let mut at = 0.0;
    for t in times {
        demo.run_for(t - at);
        at = t;
        eprintln!("{t}: {}", demo.report());
        let tex = gpu.target((w, h), fmt, 1);
        // Twice, as a frozen browser frame is: undrawn pixels keep the frame.
        for _ in 0..2 {
            dev.begin((w, h));
            demo.draw(&gpu, &mut dev);
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            dev.finish(&gpu, &mut demo.c.tex, &mut enc, &tex.create_view(&Default::default()));
            gpu.queue.submit([enc.finish()]);
        }
        let px = gpu.read(&tex);
        let name = if a.len() > 4 { out.replace(".png", &format!("-{t:05.1}.png")) } else { out.clone() };
        let f = std::fs::File::create(&name).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&px).unwrap();
    }
}
