//! Writes a texture's top mip as PNG (G8 and B8G8R8A8 only).
use apollo_11::ue::{Assets, PakFile};
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pak = PakFile::open(std::path::Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let a = Assets::new(Box::new(pak));
    let (p, i) = a.object(&args[1]).unwrap();
    let t = apollo_11::ue::tex::load(&p, i).unwrap();
    let m = &t.mips[0];
    println!("{:?} {}x{} bytes {}", t.format, m.width, m.height, m.data.len());
    let hist = m.data.iter().fold([0u32; 8], |mut h, &v| { h[(v >> 5) as usize] += 1; h });
    println!("histogram by 32s {hist:?}; corner {} centre {}", m.data[0], m.data[m.data.len() / 2 + m.width as usize / 2]);
}
