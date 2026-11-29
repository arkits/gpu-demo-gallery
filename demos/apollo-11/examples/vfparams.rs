//! VF parameter bytes of a material's instanced vertex shader record.
use apollo_11::ue::{Assets, PakFile};
fn main() {
    let pak = PakFile::open(std::path::Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let a = Assets::new(Box::new(pak));
    let (p, i) = a.object("/Game/moon/moonRocks_Mtl.moonRocks_Mtl").unwrap();
    let m = apollo_11::ue::mat::load(&p, i, &p.path).unwrap();
    let sm = m.shader_map.unwrap();
    for s in &sm.shaders {
        if s.vertex_factory.as_deref() == Some("FInstancedStaticMeshVertexFactory") && s.ty.starts_with("TBasePassVSFNoLight") {
            let (a, b) = (s.vf_params_start.unwrap(), s.params_start.unwrap());
            println!("{} vf params {}..{}: {:02x?}", s.ty, a, b, &s.record[a..b]);
        }
    }
}
