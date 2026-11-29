//! Parses every package in the pak and reports what loads.
use apollo_11::ue::{self, Assets, PakFile};
use std::path::Path;

fn main() {
    let pak = PakFile::open(Path::new(
        "data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak",
    ))
    .unwrap();
    let mut paths: Vec<String> = pak.paths().cloned().collect();
    paths.sort();
    let a = Assets::new(Box::new(pak));
    let (mut tex, mut mesh, mut mat, mut shaders, mut bad) = (0, 0, 0, 0, 0);
    for path in paths
        .iter()
        .filter(|p| p.ends_with(".uasset") || p.ends_with(".umap"))
    {
        let p = match a.file(path) {
            Ok(p) => p,
            Err(e) => {
                println!("PKG {path}: {e}");
                bad += 1;
                continue;
            }
        };
        for (i, e) in p.exports.iter().enumerate() {
            let i = i as i32 + 1;
            let r = match p.class_name(e) {
                "Texture2D" | "TextureCube" => ue::tex::load(&p, i).map(|_| tex += 1),
                "StaticMesh" => ue::mesh::load(&p, i).map(|_| mesh += 1),
                "Material" | "MaterialInstanceConstant" if path.starts_with("Lunar/") => {
                    ue::mat::load(&p, i, path).map(|m| {
                        mat += 1;
                        shaders += m.shader_map.map(|s| s.shaders.len()).unwrap_or(0)
                    })
                }
                _ => p.read_props(i).map(|_| ()),
            };
            if let Err(e) = r {
                println!(
                    "{path} {} {}: {e}",
                    p.class_name(e_ref(&p, i)),
                    e_ref(&p, i).name
                );
                bad += 1;
            }
        }
        a.drop_cache();
    }
    println!("textures {tex} meshes {mesh} materials {mat} shaders {shaders} errors {bad}");
}
fn e_ref(p: &ue::Package, i: i32) -> &ue::pkg::Export {
    p.export(i)
}
