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
    for _ in 0..(std::env::var("STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(240))
    {
        w.step(
            supersonic_sled::sim::STEP,
            &supersonic_sled::sim::Input {
                thrust: true,
                brake: false,
                run_time: 10.0,
            },
            &mut h,
        );
    }
    for (a, b, d) in w.penetrations(&mut h) {
        println!("{d:7.3} {a} <-> {b}");
    }
}
