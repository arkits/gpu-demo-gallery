//! Checks how the drawing takes a stall: plays a chapter from a moment on with the clock
//! a player has (the next frame is as much later as this one took, at least a 60th of a
//! second), after one frame that is held up, and prints how long frames take.
//! `follow <Sushi.ati> <chapter> <from> <seconds> <stall in ms>`
use std::time::{Duration, Instant};
use sushi_engine::{demo::Demo, gpu::Gpu, targets::Targets};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data, chapter, from, seconds, stall] = args.as_slice() else {
        return Err("usage: follow <Sushi.ati> <chapter> <from> <seconds> <stall in ms>".into());
    };
    let chapter = chapter.parse::<usize>()? - 1;
    let (from, seconds): (f32, f32) = (from.parse()?, seconds.parse()?);
    let stall = Duration::from_millis(stall.parse()?);
    let gpu = pollster::block_on(Gpu::headless())?;
    let mut demo = Demo::load(&gpu, &[&std::fs::read(data)?], false)?;
    let targets = Targets::new(&gpu, 1280, 720, false);
    let mut frame = |t: f32| {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        let start = Instant::now();
        demo.draw(&gpu, &mut enc, &targets, chapter, t, None);
        gpu.queue.submit([enc.finish()]);
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        start.elapsed().as_secs_f32()
    };
    // Twice over two seconds at an even pace: pipelines are built, particles are there.
    for _ in 0..2 {
        (0..120).for_each(|i| _ = frame(from - 2.0 + i as f32 / 60.0));
    }
    let (mut t, mut second, mut sum, mut n) = (from, 0, 0.0, 0);
    std::thread::sleep(stall);
    let mut took = stall.as_secs_f32();
    while t < from + seconds {
        // checks: FOLLOW_STEP=seconds plays at that pace whatever frames take
        let pace = std::env::var("FOLLOW_STEP")
            .ok()
            .and_then(|v| v.parse().ok());
        t += pace.unwrap_or(took.max(1.0 / 60.0));
        took = frame(t);
        if took > 0.05 {
            println!("  {:.2}: {:.0} ms", t, took * 1000.0);
        }
        sum += took;
        n += 1;
        if (t - from) as i32 > second {
            println!(
                "after {second} s: {:.0} ms a frame",
                sum / n as f32 * 1000.0
            );
            (second, sum, n) = ((t - from) as i32, 0.0, 0);
        }
    }
    Ok(())
}
