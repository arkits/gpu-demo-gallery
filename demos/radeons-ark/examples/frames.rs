//! Renders frames at given seconds: `frames DATA DIR WxH T1 T2 ...` into DIR/t<T>.png.
use radeons_ark::d3d::{COLOR, Device, Gpu};
use radeons_ark::demo::Demo;
use radeons_ark::{Error, data::Files};

fn main() -> Result<(), Error> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let files = Files::from_path(std::path::Path::new(&a[0]))?;
    let (w, h) = a[2].split_once('x').ok_or("size")?;
    let size: (u32, u32) = (w.parse()?, h.parse()?);
    let gpu = Gpu::headless()?;
    let mut dev = Device::new(&gpu, COLOR, 7);
    let mut demo = Demo::new(&gpu, &mut dev, &files)?;
    let target = gpu.target(size, COLOR, 1);
    for ts in &a[3..] {
        let t: f64 = ts.parse()?;
        demo.freeze(t, "");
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
        let out = format!("{}/t{ts}.png", a[1]);
        let mut png = png::Encoder::new(std::fs::File::create(&out)?, size.0, size.1);
        png.set_color(png::ColorType::Rgb);
        png.write_header()?.write_image_data(&rgb)?;
    }
    Ok(())
}
