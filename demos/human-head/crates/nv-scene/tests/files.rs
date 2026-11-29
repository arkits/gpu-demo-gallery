//! Reads the demo's scene files (from `data/`, the installed demo's folder) to their last byte.
use std::path::PathBuf;

fn data() -> Option<PathBuf> {
    let d = PathBuf::from(
        std::env::var("HUMAN_HEAD_DATA")
            .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../data").into()),
    );
    d.join("models").is_dir().then_some(d)
}

#[test]
fn binary_scenes_read_to_the_end() {
    let Some(d) = data() else { return };
    for f in ["skin1.nmb", "geo_Skin1.nmb"] {
        let b = std::fs::read(d.join("models").join(f)).unwrap();
        let n = nv_scene::read(&b).unwrap_or_else(|e| panic!("{f}: {e}"));
        assert_eq!(n.kind, "Scene");
    }
}

#[test]
fn menu_reads() {
    let Some(d) = data() else { return };
    let t = std::fs::read_to_string(d.join("models/menu.nma")).unwrap();
    let n = nv_scene::nma::read(&t).unwrap();
    assert_eq!(n.many("textures").len(), 24);
    assert_eq!(n.many("menus").len(), 1);
}
