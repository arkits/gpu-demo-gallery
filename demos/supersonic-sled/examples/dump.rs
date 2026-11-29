use supersonic_sled::scene::{DirFs, Scene};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let fs = DirFs::new(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data"
    )));
    let s = Scene::load(&fs).unwrap();
    for n in s.list(&a[1]) {
        if a.len() < 3 || n.name.contains(&a[2]) {
            println!("{} {}", n.kind, n.name);
        }
    }
}
