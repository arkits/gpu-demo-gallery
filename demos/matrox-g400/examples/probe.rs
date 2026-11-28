//! Reads every file of the demo: `probe DATA`.
use matrox_g400::{Error, data::Files, dk, dsc, image};

fn main() -> Result<(), Error> {
    let data = std::env::args().nth(1).ok_or("usage: probe DATA")?;
    let files = Files::from_path(std::path::Path::new(&data))?;
    let mut counts = std::collections::BTreeMap::<String, (usize, usize)>::new();
    for name in files.names() {
        let d = files.get(&name)?;
        let ext = name.rsplit('.').next().unwrap_or("").to_string();
        let r: Result<String, Error> = match ext.as_str() {
            "hrc" => dk::hrc(d).map(|m| format!("{} children {}", m.name, m.children.len())),
            "mtr" => dk::mtr(d).map(|m| format!("{} tex {}", m.name, m.textures.len())),
            "txt" => dk::txt(d).map(|t| format!("{} blend {}", t.picture, t.blend)),
            "shp" => dk::shp(d).map(|s| format!("{} keys", s.len())),
            "lig" => dk::lig(d).map(|l| format!("{l:?}")),
            "cam" => dk::cam(d).map(|c| format!("{c:?}")),
            "ani" => dk::ani(d).map(|a| format!("{} {} curves", a.kind, a.curves.len())),
            "dsc" => dsc::Scene::read(&String::from_utf8_lossy(d)).map(|s| {
                format!(
                    "{} chapters {} relation lists",
                    s.chapters.len(),
                    s.relations.len()
                )
            }),
            "pic" | "iff" | "tga" => {
                image::read(&name, d).map(|i| format!("{}x{}", i.width, i.height))
            }
            _ => continue,
        };
        let e = counts.entry(ext).or_default();
        match r {
            Ok(s) => {
                e.0 += 1;
                if std::env::var_os("VERBOSE").is_some()
                    || matches!(name.rsplit('.').next(), Some("lig" | "cam"))
                {
                    println!("{name}: {s}");
                }
            }
            Err(err) => {
                e.1 += 1;
                println!("FAIL {name}: {err}");
            }
        }
    }
    println!("{counts:?}");
    Ok(())
}
