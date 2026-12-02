use supersonic_sled::scene::{MemFs, Scene, installed_data_path};

#[test]
fn reports_truncated_args() {
    let mut fs = MemFs::default();
    fs.files.insert("bin/args.txt".into(), b"true\n".to_vec());
    match Scene::load(&fs) {
        Ok(_) => panic!("accepted truncated args.txt"),
        Err(error) => assert!(error.to_string().contains("sled model list"), "{error}"),
    }
}

#[test]
fn parses_every_text_scene() {
    let root = installed_data_path();
    let mut bad = Vec::new();
    let mut n = 0;
    for dir in ["models", "ui", "util/models", "util/models/helpers"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap() {
            let p = e.unwrap().path();
            if p.extension().map(|x| x == "nma").unwrap_or(false) {
                n += 1;
                let t = String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into_owned();
                if let Err(e) = supersonic_sled::nma::parse(&t) {
                    bad.push(format!("{}: {e}", p.display()));
                }
            }
        }
    }
    for b in &bad {
        eprintln!("{b}");
    }
    assert!(bad.is_empty(), "{} of {n}", bad.len());
}

#[test]
fn reads_every_geometry_and_animation_file() {
    let root = installed_data_path().join("models");
    let mut n = 0;
    for e in std::fs::read_dir(&root).unwrap() {
        let p = e.unwrap().path();
        let s = p.file_name().unwrap().to_string_lossy().into_owned();
        if !s.ends_with(".nmb.gz") {
            continue;
        }
        // Scene files are read from their text twins.
        let stem = s.trim_end_matches(".nmb.gz");
        if root.join(format!("{stem}.nma")).exists() {
            continue;
        }
        n += 1;
        let f = supersonic_sled::nmb::parse(&std::fs::read(&p).unwrap())
            .unwrap_or_else(|e| panic!("{s}: {e}"));
        assert!(!f.meshes.is_empty() || !f.animations.is_empty(), "{s}");
    }
    assert!(n > 40, "{n}");
}
