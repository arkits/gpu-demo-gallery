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
    let w = supersonic_sled::sim::World::new(&s, &h, &sl);
    let r = w.mass_report();
    let total: f32 = r.iter().map(|x| x.1).sum();
    for (n, m) in r.iter().filter(|x| x.1 < 0.2) {
        println!("{m:8.1} {n}");
    }
    println!("total {total} over {}", r.len());
}
