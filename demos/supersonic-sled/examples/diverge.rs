use supersonic_sled::scene::{DirFs, Scene};
use supersonic_sled::xform::Hierarchy;
fn main() {
    let fs = DirFs::new(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data"
    )));
    let s = Scene::load(&fs).unwrap();
    let sl = supersonic_sled::sliders::Sliders::load(&fs);
    let mut h = Hierarchy::default();
    for t in s.list("transforms") {
        h.add_tree(t, None);
    }
    h.set_bind_pose();
    let mut w = supersonic_sled::sim::World::new(&s, &h, &sl);
    for i in 0..240 {
        w.step(supersonic_sled::sim::STEP, &Default::default(), &mut h);
        let f = w.fastest();
        if i % 10 == 0 || f.1 > 20.0 {
            println!("{i:4} {:8.2} {}", f.1, f.0);
        }
        if f.1 > 100.0 {
            break;
        }
    }
}
