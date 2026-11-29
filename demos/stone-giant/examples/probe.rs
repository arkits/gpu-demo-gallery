use glam::Mat4;
use stone_giant::res::bundle::kind;
use stone_giant::res::unit;
fn main() {
    let b = stone_giant::app::bundles_from_dir(std::path::Path::new("data")).unwrap();
    for n in stone_giant::app::LEVEL_UNITS {
        let u = unit::parse(b.get_named(kind::unit(), n).unwrap()).unwrap();
        let bb: Vec<_> = u.meshes.iter().map(|m| m.bounds).collect();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for x in &bb { for i in 0..3 { lo[i] = lo[i].min(x[i]); hi[i] = hi[i].max(x[3 + i]); } }
        println!("{n}: nodes {} meshes {} lo {lo:?} hi {hi:?} root {:?}", u.local.len(), u.meshes.len(), u.local.first().map(|m| m.w_axis));
        if n == "units/cave/cave" {
            let i = stone_giant::scene::Instance::new(std::rc::Rc::new(stone_giant::scene::UnitRes { name: n.into(), unit: u, meshes: vec![], batch_materials: vec![] }), Mat4::IDENTITY);
            let c = i.node("idle_camera_start").unwrap();
            println!("camera world {:?}", i.world[c]);
        }
    }
}
