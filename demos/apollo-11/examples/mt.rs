use apollo_11::matinee::Matinee;
use apollo_11::scene::World;
use apollo_11::ue::{Assets, PakFile};
fn main() {
    let pak = PakFile::open(std::path::Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let a = Assets::new(Box::new(pak));
    let w = World::load(&a).unwrap();
    for (i, o) in w.objects.iter().enumerate() {
        if o.class == "MatineeActor" {
            println!("{} play {:?} data {:?}", o.name, o.bool("bPlayOnLevelLoad"), o.get("MatineeData").map(|v| w.obj_ref(i, v)));
            if let Some(m) = Matinee::load(&w, i) {
                println!("  len {} groups {:?} cuts {:?}", m.length, m.groups.iter().map(|g| (g.name.clone(), g.pos.points.len(), g.actor)).collect::<Vec<_>>(), m.cuts.iter().map(|c| (c.time, c.group.clone())).collect::<Vec<_>>());
                for t in [0.0f32, 3.0, 17.0] { println!("  {t}: {:?}", m.shot(t)); }
            }
        }
    }
}
