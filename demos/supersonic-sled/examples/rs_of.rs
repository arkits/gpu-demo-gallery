use std::collections::BTreeMap;
use supersonic_sled::scene::{DirFs, Scene};
fn main() {
    let fs = DirFs::new(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data"
    )));
    let s = Scene::load(&fs).unwrap();
    let mut by: BTreeMap<String, (usize, String, String)> = BTreeMap::new();
    for top in s.list("shapes") {
        top.walk(&mut |n| {
            if n.kind == "Shape" {
                let rs = n.str("renderSettings").unwrap_or("").to_string();
                let vs = s
                    .find("renderSettings", &rs)
                    .and_then(|r| r.str("vertexShader"))
                    .unwrap_or("")
                    .to_string();
                let e = by.entry(rs.clone()).or_insert((0, vs, n.name.clone()));
                e.0 += 1;
            }
        });
    }
    for (rs, (n, vs, ex)) in by {
        println!("{n:5} {rs:40} {vs:30} e.g. {ex}");
    }
}
