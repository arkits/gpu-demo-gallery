//! Decodes the level's autoplay sounds (checks).
use apollo_11::scene::World;
use apollo_11::ue::{Assets, PakFile};
use rodio::Source;
fn main() {
    let pak = PakFile::open(std::path::Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let a = Assets::new(Box::new(pak));
    let w = World::load(&a).unwrap();
    for (i, o) in w.objects.iter().enumerate() {
        if o.class == "AudioComponent" && o.bool("bAutoActivate") != Some(false) && !o.owner.is_some_and(|x| apollo_11::render::HIDDEN_AT_BEGIN_PLAY.contains(&w.objects[x].class.as_str())) {
            let path = o.get("Sound").and_then(|v| w.ref_path(i, v)).unwrap();
            let (p, e) = a.object(&path).unwrap();
            let ogg = apollo_11::ue::sound::ogg(&p, e).unwrap();
            let d = rodio::Decoder::new(std::io::Cursor::new(ogg.clone())).unwrap();
            println!("{path}: {} bytes, {} ch {} Hz, duration {:?}", ogg.len(), d.channels(), d.sample_rate(), d.total_duration());
        }
    }
}
