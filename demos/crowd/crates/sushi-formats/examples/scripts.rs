//! Writes the archive's scripts into a folder: `scripts <Sushi.ati> <out>`.
use sushi_formats::archive::Archive;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a = Archive::open(&std::fs::read(&args[0]).unwrap()).unwrap();
    for n in a
        .names()
        .filter(|n| n.to_ascii_lowercase().starts_with("scripts/"))
    {
        let out = std::path::Path::new(&args[1]).join(n);
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        std::fs::write(&out, a.get(n).unwrap()).unwrap();
    }
}
