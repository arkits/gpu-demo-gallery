use supersonic_sled::scene::{DirFs, Scene};
use supersonic_sled::xform::Hierarchy;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let fs = DirFs::new(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data"
    )));
    let s = Scene::load(&fs).unwrap();
    let mut h = Hierarchy::default();
    for t in s.list("transforms") {
        h.add_tree(t, None);
    }
    h.set_bind_pose();
    for x in &h.xf {
        if a.iter().skip(1).any(|p| x.name.contains(p.as_str())) {
            let p = x.world.w_axis;
            println!(
                "{} parent={:?} pos=({:.2},{:.2},{:.2})",
                x.name,
                x.parent.map(|p| h.xf[p].name.clone()),
                p.x,
                p.y,
                p.z
            );
        }
    }
}
