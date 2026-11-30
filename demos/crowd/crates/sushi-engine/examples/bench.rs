//! Times the CPU side of drawing: `bench <Sushi.ati> <chapter> <from> <to>`.
//! Draws the span once to build pipelines, then again at 60 frames a second.
use std::time::Instant;
use sushi_engine::{demo::Demo, gpu::Gpu, targets::Targets};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data, chapter, from, to] = args.as_slice() else {
        return Err("usage: bench <Sushi.ati> <chapter> <from> <to>".into());
    };
    let chapter = chapter
        .parse::<usize>()?
        .checked_sub(1)
        .ok_or("chapters start at 1")?;
    let (from, to): (f32, f32) = (from.parse()?, to.parse()?);
    let ten = std::env::var_os("SUSHI_TEN_BIT").is_some();
    let gpu = pollster::block_on(Gpu::headless())?;
    let mut demo = Demo::load(&gpu, &[&std::fs::read(data)?], ten)?;
    let targets = Targets::new(&gpu, 1280, 720, ten);
    for pass in 0..2 {
        let (mut frames, mut cpu, mut worst, mut draws) = (0u32, 0.0f64, 0.0f64, 0usize);
        let begin = Instant::now();
        let mut t = from;
        while t < to {
            let mut enc = gpu.device.create_command_encoder(&Default::default());
            let start = Instant::now();
            demo.draw(&gpu, &mut enc, &targets, chapter, t, None);
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            gpu.queue.submit([enc.finish()]);
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            cpu += ms;
            worst = worst.max(ms);
            draws += demo.draw_calls();
            frames += 1;
            t += 1.0 / 60.0;
        }
        println!(
            "pass {pass}: {frames} frames, draw {:.2} ms a frame (worst {worst:.1}), {} draws a frame, {:.2} ms a frame in all",
            cpu / f64::from(frames),
            draws / frames as usize,
            begin.elapsed().as_secs_f64() * 1000.0 / f64::from(frames)
        );
    }
    Ok(())
}
