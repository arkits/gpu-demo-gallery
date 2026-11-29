//! Prints the camera's speed (world units and degrees per 1/30 s) through the sequence.
use apollo_11::app::Demo;
use apollo_11::gpu::Gpu;
use apollo_11::ue::{Assets, PakFile};
use std::path::Path;

fn main() {
    let pak = PakFile::open(Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let gpu = pollster::block_on(Gpu::new(&instance, None)).unwrap();
    let mut demo = Demo::new(Assets::new(Box::new(pak)), gpu, (320, 180), 512).unwrap();
    let mut prev: Option<(glam::Vec3, glam::Quat)> = None;
    for i in 0..(53 * 2) {
        demo.time = i as f32 * 0.5;
        let (c, _) = demo.camera();
        demo.time += 1.0 / 30.0;
        let (c2, _) = demo.camera();
        let _ = prev;
        let d = (c2.location - c.location).length();
        let a = c2.rotation.angle_between(c.rotation).to_degrees();
        println!("t {:5.1}  move {:7.3}  turn {:6.3} deg", i as f32 * 0.5, d, a);
        prev = Some((c.location, c.rotation));
    }
}
