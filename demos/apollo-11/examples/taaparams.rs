//! Prints the bound parameters (slot, size) of a global shader's record.
use apollo_11::ue::{PakFile, Source, global::GlobalShaders, shrec};
fn main() {
    let name = std::env::args().nth(1).unwrap_or("FPostProcessTemporalAAPS10".into());
    let pak = PakFile::open(std::path::Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let g = GlobalShaders::parse(&pak.read("Engine/GlobalShaderCache-PCD3D_SM5.bin").unwrap()).unwrap();
    let s = g.get(&name).unwrap();
    for p in shrec::params(&name, &s.record, 0).unwrap_or_default() {
        if p.bound() {
            println!("{} {} slot {} size {} buf {}", p.kind, p.name, p.slot, p.size, p.buffer);
        }
    }
}
