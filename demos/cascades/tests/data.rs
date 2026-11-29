//! Checks against the demo's own files (skipped when `data/` is absent).
use cascades::data::Files;
use cascades::{field, image, nma, preset};

fn files() -> Option<Files> {
    let p = std::env::var("CASCADES_DATA").unwrap_or_else(|_| "data".into());
    Files::from_path(std::path::Path::new(&p)).ok()
}

#[test]
fn everything_reads() {
    let Some(f) = files() else { return };
    for name in f.names() {
        let d = f.get(&name).unwrap();
        if name.ends_with(".nma") {
            nma::read_text(d).unwrap_or_else(|e| panic!("{name}: {e}"));
        } else if name.ends_with(".roc") {
            let p = preset::Preset::read(d).unwrap_or_else(|e| panic!("{name}: {e}"));
            let fl = field::Field::from_meta(96, &p.meta);
            assert!(
                fl.pillars() >= 0 && fl.pillars() <= 3,
                "{name}: {}",
                fl.pillars()
            );
        } else if name.ends_with(".tga") || name.ends_with(".dds") {
            image::read(&name, d).unwrap_or_else(|e| panic!("{name}: {e}"));
        } else if name.ends_with(".vol") {
            image::volume(&name, d).unwrap();
        }
    }
}
