use supersonic_sled::scene::{DirFs, Scene};
use supersonic_sled::xform::Hierarchy;
fn main() {
    let a: Vec<f32> = std::env::args()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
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
    for x in w.statics_in(
        glam::Vec3::new(a[0], a[1], a[2]),
        glam::Vec3::new(a[3], a[4], a[5]),
    ) {
        println!("{x}");
    }
}
