use glam::Vec3;
use supersonic_sled::scene::{DirFs, Scene};
use supersonic_sled::xform::Hierarchy;
fn main() {
    let a: Vec<f32> = std::env::args()
        .skip(1)
        .filter_map(|s| s.parse().ok())
        .collect();
    let (p, r) = (Vec3::new(a[0], a[1], a[2]), a[3]);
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
    let mut c = std::collections::BTreeMap::new();
    for top in s.list("shapes") {
        top.walk(&mut |n| {
            if n.kind == "Shape" {
                let w = n.str("transform").map(|t| h.world(t)).unwrap_or_default();
                let cen = w.transform_point3(
                    n.vec::<3>("sphereCenter")
                        .map(Vec3::from)
                        .unwrap_or_default(),
                );
                if (cen - p).length() < r {
                    let key = format!("{} T={}", n.name, n.str("transform").unwrap_or(""));
                    *c.entry((key, n.str("renderSettings").unwrap_or("").to_string()))
                        .or_insert(0) += 1;
                }
            }
        });
    }
    for (k, v) in c {
        println!("{v:4} {:?}", k);
    }
}
