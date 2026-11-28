//! datcheck Matrox.dat FOLDER: the Rust unpacker against extracted files.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let list = mga_g200::dat::unpack(&std::fs::read(&a[1]).unwrap()).unwrap();
    let mut bad = 0;
    for (n, d) in &list {
        let want = std::fs::read(format!("{}/{n}", a[2])).unwrap();
        if &want != d {
            bad += 1;
            println!("{n} differs");
        }
    }
    println!("{} files, {bad} differ", list.len());
}
