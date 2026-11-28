//! Renders one frame: `shot DATA SECONDS KEYS OUT.png [WIDTHxHEIGHT]`.
use clear_sailing::demo::{self, Demo, PROGRAMS};
use clear_sailing::gl::{COLOR, Gl, Gpu};
use clear_sailing::{Error, data::Files};

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data, seconds, keys, out, rest @ ..] = args.as_slice() else {
        return Err("usage: shot DATA SECONDS KEYS OUT.png [WIDTHxHEIGHT]".into());
    };
    let size = match rest.first().and_then(|s| s.split_once('x')) {
        Some((w, h)) => (w.parse()?, h.parse()?),
        None => (1024, 768),
    };
    let files = Files::from_path(std::path::Path::new(data))?;
    let gpu = Gpu::headless()?;
    let mut gl = Gl::new(&gpu, &demo::shader(&files)?, PROGRAMS, COLOR);
    let mut demo = Demo::new(&gpu, &mut gl, &files)?;
    if let Ok(o) = std::env::var("SHOT_ORBIT") {
        let v: Vec<f32> = o.split(',').filter_map(|x| x.parse().ok()).collect();
        if let [az, el, dist] = v[..] {
            demo.orbit(az, el, dist);
        }
    }
    demo.freeze(seconds.parse()?, keys);
    let target = gpu.target(size, COLOR, 1);
    let reps: u32 = std::env::var("SHOT_REPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let t0 = std::time::Instant::now();
    for _ in 1..reps {
        demo.step(1.0 / 60.0);
        demo.draw(&gpu, &mut gl, size);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        gl.finish(
            &gpu,
            &mut enc,
            &target.create_view(&Default::default()),
            size,
        );
        gpu.queue.submit([enc.finish()]);
    }
    if reps > 1 {
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        eprintln!(
            "{:.2} ms a frame",
            t0.elapsed().as_secs_f64() * 1000.0 / f64::from(reps - 1)
        );
    }
    demo.draw(&gpu, &mut gl, size);
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    gl.finish(
        &gpu,
        &mut enc,
        &target.create_view(&Default::default()),
        size,
    );
    gpu.queue.submit([enc.finish()]);
    let rgba = gpu.read(&target);
    let rgb: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut png = png::Encoder::new(std::fs::File::create(out)?, size.0, size.1);
    png.set_color(png::ColorType::Rgb);
    png.write_header()?.write_image_data(&rgb)?;
    println!("wrote {out}: {}", demo.report());
    Ok(())
}
