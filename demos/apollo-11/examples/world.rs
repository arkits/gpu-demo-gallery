//! Lists the world's mesh components with world transforms.
use apollo_11::scene::World;
use apollo_11::ue::{Assets, PakFile};
use std::path::Path;

fn main() {
    let pak = PakFile::open(Path::new(
        "data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak",
    ))
    .unwrap();
    let a = Assets::new(Box::new(pak));
    let w = World::load(&a).unwrap();
    println!("{} objects in {} levels", w.objects.len(), w.levels.len());
    let none = |_: usize, _: &str| None;
    for (i, o) in w.objects.iter().enumerate() {
        if !o.class.ends_with("Component") {
            continue;
        }
        let mesh = o.get("StaticMesh").and_then(|v| w.ref_path(i, v));
        if mesh.is_none() && !o.class.contains("Light") && !o.class.contains("Camera") {
            continue;
        }
        let t = w.component_world(i, &none);
        println!(
            "{:28} {:60} {:?} pos {:7.1} {:7.1} {:7.1} scale {:.2} vis {:?} mob {:?}",
            o.class,
            o.path.split(".PersistentLevel.").nth(1).unwrap_or(""),
            mesh.as_deref().map(|m| m.rsplit('.').next().unwrap()),
            t.translation.x,
            t.translation.y,
            t.translation.z,
            t.scale.x,
            o.bool("bVisible"),
            o.enm("Mobility")
        );
    }
}
