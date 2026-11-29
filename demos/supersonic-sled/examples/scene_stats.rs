use supersonic_sled::scene::{DirFs, Scene};
fn main() {
    let fs = DirFs::new(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data"
    )));
    let t = std::time::Instant::now();
    let s = Scene::load(&fs).unwrap();
    eprintln!("loaded in {:?}", t.elapsed());
    let mut keys: Vec<_> = s.lists.keys().collect();
    keys.sort();
    for k in keys {
        println!("{k}: {}", s.lists[k].len());
    }
    println!(
        "meshes {} animations {}",
        s.meshes.len(),
        s.animations.len()
    );
    for p in s.list("renderPasses") {
        println!(
            "pass {} active={:?} targets={:?} depth={:?} shapes={:?} cam={:?}",
            p.name,
            p.num("active"),
            p.strs("colorTargets"),
            p.strs("depthTarget"),
            p.strs("shapes"),
            p.str("camera")
        );
    }
}
