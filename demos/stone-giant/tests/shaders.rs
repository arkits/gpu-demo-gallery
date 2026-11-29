//! Translates every shader of the demo's libraries and validates the WGSL.
use std::path::PathBuf;

use stone_giant::res::bundle::{Bundles, kind};
use stone_giant::res::shaderlib;
use stone_giant::shader::{dxbc, wgsl};

fn bundles() -> Option<Bundles> {
    let dir = std::env::var_os("STONE_GIANT_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| "data".into());
    let mut b = Bundles::default();
    for e in std::fs::read_dir(dir.join("bundle")).ok()? {
        let p = e.ok()?.path();
        if p.extension().is_none() {
            b.add(std::fs::read(&p).ok()?);
        }
    }
    Some(b)
}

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
fn translate_all() {
    let Some(b) = bundles() else {
        eprintln!("no data; skipped");
        return;
    };
    let mut n = 0;
    let mut failures = Vec::new();
    for name in b.names_of(kind::shader_library()) {
        let lib = shaderlib::parse(b.get(kind::shader_library(), name).unwrap()).unwrap();
        for (ti, progs) in lib.programs.iter().enumerate() {
            for p in progs {
                let parsed: Vec<Option<dxbc::Shader>> = p
                    .stages
                    .iter()
                    .map(|s| (!s.code.is_empty()).then(|| dxbc::parse(&s.code).unwrap()))
                    .collect();
                let vs = parsed[0].as_ref();
                let hs = parsed[2].as_ref();
                let ds = parsed[1].as_ref();
                let ps = parsed[4].as_ref();
                let mut link = wgsl::Link::default();
                if let Some(ps) = ps {
                    link.varyings = wgsl::fragment_varyings(ps);
                }
                if let Some(vs) = vs {
                    link.cp = wgsl::cp_layout(vs);
                }
                if let Some(hs) = hs {
                    link.pc = wgsl::pc_layout(hs);
                }
                let mut jobs = Vec::new();
                if let Some(vs) = vs {
                    jobs.push((
                        vs,
                        if ds.is_some() {
                            wgsl::Mode::VertexToBuffer
                        } else {
                            wgsl::Mode::Vertex
                        },
                    ));
                }
                if let Some(hs) = hs {
                    jobs.push((hs, wgsl::Mode::Hull));
                }
                if let Some(ds) = ds {
                    jobs.push((ds, wgsl::Mode::Domain));
                }
                if let Some(ps) = ps {
                    jobs.push((ps, wgsl::Mode::Fragment));
                }
                if let Some(cs) = parsed[5].as_ref() {
                    jobs.push((cs, wgsl::Mode::Compute));
                }
                for (sh, mode) in jobs {
                    n += 1;
                    match wgsl::translate(sh, mode, &link) {
                        Ok(out) => {
                            if let Err(e) = validate(&out.wgsl) {
                                if failures.len() < 3 {
                                    std::fs::write(
                                        format!("target/fail{}.wgsl", failures.len()),
                                        &out.wgsl,
                                    )
                                    .ok();
                                }
                                failures.push(format!(
                                    "{name:016x}/{ti} {mode:?}: {}",
                                    e.lines().take(8).collect::<Vec<_>>().join("\n")
                                ));
                            }
                        }
                        Err(e) => {
                            failures.push(format!("{name:016x}/{ti} {mode:?}: translate: {e}"))
                        }
                    }
                }
            }
        }
    }
    eprintln!("{n} shaders, {} failed", failures.len());
    for f in failures.iter().take(6) {
        eprintln!("{f}\n");
    }
    assert!(failures.is_empty());
}
