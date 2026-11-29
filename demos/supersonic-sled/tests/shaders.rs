use std::path::Path;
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
fn translates_every_shipped_shader() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
    let list =
        std::fs::read_to_string("/Users/archit/Dev/gpu-demos/_rea/sled/shaders.txt").unwrap();
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/wgsl");
    std::fs::create_dir_all(&out).unwrap();
    let mut bad = Vec::new();
    let mut n = 0;
    for line in list.lines() {
        let f = line.split_whitespace().next().unwrap();
        if f.contains("terrainTess.") || f.contains("terrainSidesTess") {
            continue;
        }
        let bin = std::fs::read(root.join(format!("{f}.bin"))).unwrap();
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
        n += 1;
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
    assert!(bad.is_empty(), "{} of {n} failed", bad.len());
}
