//! Reads the demo's own files. Needs the user's copy: `G400_DATA`, or `data/`.
use matrox_g400::data::Files;
use matrox_g400::scene::Scene;
use matrox_g400::{dk, image};

fn files() -> Files {
    let p = std::env::var("G400_DATA");
    let p = p.unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/data").into());
    Files::from_path(std::path::Path::new(&p)).expect("need the demo's files")
}

/// Every model, material, texture, shape, animation and picture reads.
#[test]
fn every_file_reads() {
    let f = files();
    let mut n = 0;
    for name in f.names() {
        let d = f.get(&name).unwrap();
        let ok = match name.rsplit('.').next().unwrap() {
            "hrc" => dk::hrc(d).is_ok(),
            "mtr" => dk::mtr(d).is_ok(),
            "txt" => dk::txt(d).is_ok(),
            "shp" => dk::shp(d).is_ok(),
            "ani" => dk::ani(d).is_ok(),
            "lig" => dk::lig(d).is_ok(),
            "cam" => dk::cam(d).is_ok(),
            "pic" | "iff" | "tga" => image::read(&name, d).is_ok(),
            _ => continue,
        };
        assert!(ok, "{name}");
        n += 1;
    }
    assert_eq!(n, 30 + 335 + 317 + 4 + 19 + 9 + 1 + 76 + 15 + 13);
}

/// The scene as the exe logs it: 940 models; four live lights; the camera rig.
#[test]
fn scene_matches_the_log() {
    let mut s = Scene::load(&files()).unwrap();
    assert_eq!(s.models.len(), 940);
    let lights: Vec<&str> = s.lights.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(
        lights,
        ["fairylight_1", "bumpchest_1", "bumpstone_1", "mushlight1_1"]
    );
    let name = |i: Option<usize>| s.models[i.unwrap()].name.clone();
    assert_eq!(name(s.camera.pos_model), "null2_1");
    assert_eq!(name(s.camera.int_model), "null3_1");
    assert_eq!(name(s.water), "water_w");
    // At 14 s the camera is at the well, as in frames of the original (docs/ENGINE.md).
    s.update(14.0);
    let e = s.camera.eye;
    assert!(
        (e[0] - 11.2).abs() < 0.1 && (e[2] - 1.15).abs() < 0.1,
        "{e:?}"
    );
}
