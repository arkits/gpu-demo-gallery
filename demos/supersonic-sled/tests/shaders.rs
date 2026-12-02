use std::collections::BTreeSet;
use std::path::Path;
use supersonic_sled::scene::{self, DirFs, Fs, Scene};
use supersonic_sled::shader::wgsl;

fn validate(src: &str) -> Result<(), String> {
    let m = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&m)
    .map_err(|e| format!("{e:?}"))?;
    Ok(())
}

#[test]
fn translates_scene_shaders() {
    let fs = DirFs::new(&scene::installed_data_path());
    let scene = Scene::load(&fs).unwrap();
    let paths: BTreeSet<_> = scene
        .list("shaders")
        .iter()
        .filter(|shader| {
            shader
                .str("profile")
                .is_some_and(|p| p.starts_with("vs_") || p.starts_with("ps_"))
        })
        .filter_map(|shader| shader.str("filename"))
        .map(scene::norm)
        // The port draws untessellated terrain.
        .filter(|path| {
            !path.ends_with("/terraintess.vsh") && !path.ends_with("/terrainsidestess.vsh")
        })
        .collect();
    assert!(paths.len() > 100, "only {} scene shaders", paths.len());
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/wgsl");
    std::fs::create_dir_all(&out).unwrap();
    let mut bad = Vec::new();
    for f in &paths {
        let bin = fs
            .read(&format!("{f}.bin"))
            .unwrap_or_else(|| panic!("missing {f}.bin"));
        let sh = wgsl::load(&bin).unwrap();
        let link = match sh.prog {
            supersonic_sled::shader::dxbc::Prog::Vs => wgsl::link(&sh, None),
            _ => {
                // Pretend a vertex shader wrote exactly these inputs.
                let mut fake = sh.clone();
                fake.osgn = sh.isgn.clone();
                wgsl::link(&fake, Some(&sh))
            }
        };
        match wgsl::translate(&sh, &link, 0) {
            Ok(t) => {
                std::fs::write(out.join(f.replace('/', "_") + ".wgsl"), &t.wgsl).unwrap();
                if let Err(e) = validate(&t.wgsl) {
                    bad.push(format!(
                        "{f}: {}",
                        e.lines().take(12).collect::<Vec<_>>().join("\n")
                    ));
                }
            }
            Err(e) => bad.push(format!("{f}: translate: {e}")),
        }
    }
    for b in &bad {
        eprintln!("{b}\n");
    }
    assert!(bad.is_empty(), "{} of {} failed", bad.len(), paths.len());
}
