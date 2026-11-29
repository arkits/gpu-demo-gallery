//! Prints decoded parameters of a material shader or a global shader.
use apollo_11::ue::{self, Assets, PakFile, Source, global::GlobalShaders, shrec};
use std::path::Path;
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pak = PakFile::open(Path::new(
        "data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak",
    ))
    .unwrap();
    if args[1] == "global" {
        let g = GlobalShaders::parse(&pak.read("Engine/GlobalShaderCache-PCD3D_SM5.bin").unwrap())
            .unwrap();
        let s = g.get(&args[2]).unwrap();
        for p in shrec::params(&s.ty, &s.record, 0).unwrap() {
            if p.bound() {
                println!("{p:?}");
            }
        }
        println!("ubs {:?}", shrec::uniform_buffers(&s.record));
        return;
    }
    let a = Assets::new(Box::new(pak));
    let (p, i) = a.object(&args[1]).unwrap();
    let m = ue::mat::load(&p, i, &args[1]).unwrap();
    for s in &m.shader_map.unwrap().shaders {
        if !s.ty.contains(&args[2]) {
            continue;
        }
        println!("{} start {:?}", s.ty, s.params_start);
        if let Some(st) = s.params_start {
            for p in shrec::params(&s.ty, &s.record, st).unwrap_or_default() {
                if p.bound() {
                    println!("   {p:?}");
                }
            }
        }
    }
}
