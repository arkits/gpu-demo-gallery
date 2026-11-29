use glam::Mat4;
use stone_giant::{app, gpu::Gpu, scene::Resources};
fn main() {
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).unwrap();
    let gpu = Gpu::new(device, queue);
    let mut res = Resources::new(&gpu, app::bundles_from_dir(std::path::Path::new("data")).unwrap());
    let mut g = app::spawn(&gpu, &mut res, "units/giant/giant", Mat4::IDENTITY).unwrap();
    for n in ["root_point", "Hips", "Head", "Crystal_Attach"] { println!("rest {n} {:?}", g.node_position(n)); }
    println!("local0 {:?}\nlocal1 {:?}", g.res.unit.local[0], g.res.unit.local[1]);
    g.start_animation();
    g.player.as_mut().unwrap().event(stone_giant::res::hash::h32("idle"));
    g.animate(0.5);
    for n in ["root_point", "Hips", "Head", "Crystal_Attach"] { println!("anim {n} {:?}", g.node_position(n)); }
    println!("state {} t {}", g.player.as_ref().unwrap().state, g.player.as_ref().unwrap().time());
}
