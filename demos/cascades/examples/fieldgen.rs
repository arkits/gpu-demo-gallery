//! fieldgen SEED: the struct 0x4780a0 makes, from 0x24 to 0x124, as hex words;
//! and pillar centres of slices 0..4 (for comparing with the emulated original).
fn main() {
    let seed: u32 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut r = cascades::rng::Rand(seed);
    let f = cascades::field::Field::random(96, &mut r);
    let w: Vec<String> = (0x24..0x524)
        .step_by(4)
        .map(|o| format!("{:08x}", f.at(o).to_bits()))
        .collect();
    println!("{}", w.join(" "));
    for s in [-300, 0, 1, 2, 77] {
        let p = f.pillar_centres(s);
        let v: Vec<String> = p
            .iter()
            .flat_map(|c| c.iter().map(|x| format!("{:08x}", x.to_bits())))
            .collect();
        println!("{s} {}", v.join(" "));
    }
}
