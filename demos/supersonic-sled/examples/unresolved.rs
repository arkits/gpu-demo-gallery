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
    let mut c = std::collections::BTreeMap::new();
    for top in s.list("shapes") {
        top.walk(&mut |n| {
            if n.kind == "Shape" {
                if let Some(t) = n.str("transform") {
                    if h.get(t).is_none() {
                        *c.entry(t.split(':').take(2).collect::<Vec<_>>().join(":"))
                            .or_insert(0) += 1;
                    }
                }
            }
        });
    }
    println!("{c:?}");
}
