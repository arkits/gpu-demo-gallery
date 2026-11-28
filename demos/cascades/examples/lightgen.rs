//! lightgen SEED VIVID: lights from 0x4239e0's port, as hex words.
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut r = cascades::rng::Rand(a[0].parse().unwrap());
    let (c, d) = cascades::random::lights(a[1] == "1", &mut r);
    let mut w: Vec<String> = Vec::new();
    for v in &d {
        w.extend(v.iter().map(|x| format!("{:08x}", x.to_bits())));
    }
    for v in &c {
        w.extend(v.iter().take(3).map(|x| format!("{:08x}", x.to_bits())));
    }
    println!("{}", w.join(" "));
}
