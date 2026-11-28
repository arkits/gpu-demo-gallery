//! Renders one frame: `shot DATA SECONDS YAW PITCH KEY OUT.png`. A key of `-` is none.
//! `OGRE_SHOT_SIZE=WxH` changes the picture's size from 1024x768.
use ogre::{data::Files, gpu, scene::Scene};

const SIZE: (u32, u32) = (1024, 768);

fn main() -> Result<(), ogre::Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data, seconds, yaw, pitch, key, out] = args.as_slice() else {
        return Err("usage: shot DATA SECONDS YAW PITCH KEY OUT.png".into());
    };
    let data = std::path::Path::new(data);
    let files = match data.is_dir() {
        true => Files::from_dir(data)?,
        false => Files::open(&std::fs::read(data)?)?,
    };
    let size = std::env::var("OGRE_SHOT_SIZE")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or(SIZE);
    let g = gpu::Gpu::headless()?;
    let mut scene = Scene::new(&g, &files, gpu::COLOR)?;
    let mut show = scene.show();
    show.freeze(
        seconds.parse()?,
        yaw.parse()?,
        pitch.parse()?,
        key.trim_matches('-'),
    );
    let target = g.target(size.0, size.1, gpu::COLOR, 1);
    let mut enc = g.device.create_command_encoder(&Default::default());
    let view = target.create_view(&Default::default());
    scene.draw(&g, &mut enc, &show.frame(), &view, size);
    g.queue.submit([enc.finish()]);
    let rgba = g.read(&target);
    let rgb: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut png = png::Encoder::new(std::fs::File::create(out)?, size.0, size.1);
    png.set_color(png::ColorType::Rgb);
    png.write_header()?.write_image_data(&rgb)?;
    println!("wrote {out}");
    Ok(())
}
