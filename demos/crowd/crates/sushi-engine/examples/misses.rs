//! Checks the warm-up: draws the moments the player draws before the start (`step`
//! seconds apart, from half of it), then plays every chapter at 30 frames a second and
//! prints each moment that still makes a pipeline. `misses <Sushi.ati> [step]`
use sushi_engine::{demo::Demo, gpu::Gpu, targets::Targets};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = args.first().ok_or("usage: misses <Sushi.ati> [step]")?;
    let step: f32 = args.get(1).map_or(Ok(4.0), |s| s.parse())?;
    let gpu = pollster::block_on(Gpu::headless())?;
    let mut demo = Demo::load(&gpu, &[&std::fs::read(data)?], false)?;
    let targets = Targets::new(&gpu, 1280, 720, false);
    let durations: Vec<f32> = demo.chapters().iter().map(|c| c.duration()).collect();
    let draw = |demo: &mut Demo, c: usize, t: f32| {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        demo.draw(&gpu, &mut enc, &targets, c, t, None);
        gpu.queue.submit([enc.finish()]);
    };
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    demo.warm_up(&gpu, &mut enc, &targets, 0.0);
    gpu.queue.submit([enc.finish()]);
    let mut samples = 0;
    demo.set_warming(std::env::var_os("MISSES_RESET").is_none());
    for (c, &d) in durations.iter().enumerate() {
        let (mut t, mut worst, start) = (step * 0.5, 0.0f64, std::time::Instant::now());
        while t < d {
            let one = std::time::Instant::now();
            draw(&mut demo, c, t);
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            worst = worst.max(one.elapsed().as_secs_f64());
            samples += 1;
            t += step;
        }
        println!(
            "chapter {}: warm-up {:.2} s, the slowest moment {:.0} ms",
            c + 1,
            start.elapsed().as_secs_f64(),
            worst * 1000.0
        );
    }
    demo.set_warming(false);
    let warmed = demo.pipeline_count();
    println!("{samples} moments warm {warmed} pipelines");
    let mut misses = 0;
    for (c, &d) in durations.iter().enumerate() {
        let mut t = 0.0;
        while t < d {
            let before = demo.pipeline_count();
            draw(&mut demo, c, t);
            let made = demo.pipeline_count() - before;
            if made > 0 {
                println!("chapter {} at {t:.2}: {made} new", c + 1);
                misses += made;
            }
            t += 1.0 / 30.0;
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
    }
    println!("{misses} pipelines made during the show");
    Ok(())
}
