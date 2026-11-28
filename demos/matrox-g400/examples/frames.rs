//! Renders many moments: `frames DATA OUTDIR T1 T2 ...` (640x480 PNGs named by time).
use matrox_g400::d3d::{COLOR, Device, Gpu};
use matrox_g400::demo::Demo;
use matrox_g400::{Error, data::Files};

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let files = Files::from_path(std::path::Path::new(&args[0]))?;
    let gpu = Gpu::headless()?;
    let mut dev = Device::new(&gpu, COLOR, 7);
    let mut demo = Demo::new(&gpu, &mut dev, &files)?;
    let size = (640, 480);
    let target = gpu.target(size, COLOR, 1);
    for t in &args[2..] {
        demo.freeze(t.parse()?, "");
        dev.begin(size);
        demo.draw(&gpu, &mut dev);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        dev.finish(&gpu, &mut enc, &target.create_view(&Default::default()));
        gpu.queue.submit([enc.finish()]);
        let rgba = gpu.read(&target);
        let rgb: Vec<u8> = rgba
            .chunks_exact(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        let out = format!("{}/{t}.png", args[1]);
        let mut png = png::Encoder::new(std::fs::File::create(&out)?, size.0, size.1);
        png.set_color(png::ColorType::Rgb);
        png.write_header()?.write_image_data(&rgb)?;
    }
    Ok(())
}
