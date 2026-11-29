//! Lists the dynamic actors of each SimScene with their transform's world position.
use supersonic_sled::scene::{DirFs, Scene};
use supersonic_sled::xform::Hierarchy;
fn main() {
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
    for ss in s.list("simScenes") {
        for a in ss.nodes("actors") {
            let st = a.num("isStatic").unwrap_or(0.0);
            let t = a.str("animTransform").unwrap_or("");
            let p = h.get(t).map(|i| h.xf[i].world.w_axis);
            println!(
                "{} {} {} {:?}",
                ss.name,
                st,
                a.name,
                p.map(|p| (p.x as i32, p.y as i32, p.z as i32))
            );
        }
    }
}
