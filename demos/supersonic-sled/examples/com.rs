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
    let ss = s
        .list("simScenes")
        .iter()
        .find(|n| n.name == "sled_SimScene")
        .unwrap();
    for c in ss.nodes("constraints") {
        if c.kind == "DistanceConstraint" {
            println!(
                "{} {:?} min {:?} max {:?}",
                c.name,
                w.com_distance(c.str("actor0").unwrap(), c.str("actor1").unwrap()),
                c.num("minDistance"),
                c.num("maxDistance")
            );
        }
    }
}
