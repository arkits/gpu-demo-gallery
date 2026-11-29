//! Print the WGSL for a vertex/pixel shader pair: `wgsl_pair VS.bin PS.bin`.
use supersonic_sled::shader::wgsl;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let vs = wgsl::load(&std::fs::read(&a[1]).unwrap()).unwrap();
    let ps = wgsl::load(&std::fs::read(&a[2]).unwrap()).unwrap();
    let l = wgsl::link(&vs, Some(&ps));
    println!(
        "{:#?}",
        l.varyings
            .iter()
            .map(|v| (&v.name, v.index, v.location))
            .collect::<Vec<_>>()
    );
    println!(
        "VS ISGN/OSGN {:?}",
        vs.osgn
            .iter()
            .map(|e| (&e.name, e.index, e.reg))
            .collect::<Vec<_>>()
    );
    println!(
        "PS ISGN {:?}",
        ps.isgn
            .iter()
            .map(|e| (&e.name, e.index, e.reg))
            .collect::<Vec<_>>()
    );
    let w = std::env::var("STAGE").unwrap_or("ps".into());
    let t = wgsl::translate(if w == "vs" { &vs } else { &ps }, &l, 0).unwrap();
    println!("{}", t.wgsl);
}
