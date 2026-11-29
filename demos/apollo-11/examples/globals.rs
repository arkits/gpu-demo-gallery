//! Translates every global shader (and the VXGI DLL's) and validates the WGSL.
use apollo_11::shader::{dxbc, wgsl};
use apollo_11::ue::{PakFile, Source, global::GlobalShaders};
use std::collections::BTreeMap;
use std::path::Path;

fn check(name: &str, code: &[u8], errs: &mut BTreeMap<String, (usize, String)>) -> bool {
    let r = dxbc::parse(code).and_then(|sh| {
        let md = match sh.prog {
            dxbc::Prog::Vs => wgsl::Mode::Vertex,
            dxbc::Prog::Ps => wgsl::Mode::Fragment,
            dxbc::Prog::Hs => wgsl::Mode::Hull,
            dxbc::Prog::Ds => wgsl::Mode::Domain,
            dxbc::Prog::Cs => wgsl::Mode::Compute,
            dxbc::Prog::Gs => return Err("geometry shader".into()),
        };
        let link = wgsl::Link {
            varyings: if md == wgsl::Mode::Vertex || md == wgsl::Mode::Domain {
                sh.osgn
                    .iter()
                    .map(|e| wgsl::Varying {
                        name: e.name.to_ascii_uppercase(),
                        index: e.index,
                        interp: "@interpolate(perspective, center)",
                    })
                    .collect()
            } else {
                Vec::new()
            },
            ..Default::default()
        };
        let out = wgsl::translate(&sh, md, &link)?;
        let module = naga::front::wgsl::parse_str(&out.wgsl).map_err(|e| {
            if std::env::var("DUMP").as_deref() == Ok(name) {
                std::fs::write("target/bad.wgsl", &out.wgsl).ok();
                std::fs::write("target/bad.txt", e.emit_to_string(&out.wgsl)).ok();
            }
            format!("parse: {}", e.message())
        })?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .map_err(|e| format!("validate: {}", e.as_inner()))?;
        Ok(())
    });
    match r {
        Ok(()) => true,
        Err(e) => {
            let key: String = e.chars().take(110).collect();
            let ent = errs.entry(key).or_insert((0, name.to_string()));
            ent.0 += 1;
            false
        }
    }
}

fn main() {
    let pak = PakFile::open(Path::new(
        "data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak",
    ))
    .unwrap();
    let g =
        GlobalShaders::parse(&pak.read("Engine/GlobalShaderCache-PCD3D_SM5.bin").unwrap()).unwrap();
    let filter = std::env::args().nth(1).unwrap_or_default();
    let mut errs = BTreeMap::new();
    let (mut ok, mut n) = (0, 0);
    for s in &g.shaders {
        if !s.ty.contains(filter.as_str()) {
            continue;
        }
        n += 1;
        if check(&s.ty, &s.dxbc, &mut errs) {
            ok += 1;
        }
    }
    if let Ok(dir) = std::fs::read_dir("/Users/archit/Dev/gpu-demos/_rea/apollo11/dec/vxgi_dxbc") {
        let mut v: Vec<_> = dir.flatten().map(|e| e.path()).collect();
        v.sort();
        for p in v {
            let d = std::fs::read(&p).unwrap();
            if &d[..4] != b"DXBC" || filter != "" {
                continue;
            }
            n += 1;
            if check(
                &format!("vxgi {}", p.file_name().unwrap().to_string_lossy()),
                &d,
                &mut errs,
            ) {
                ok += 1;
            }
        }
    }
    for (e, (k, ex)) in &errs {
        println!("{k:5} {e}   [{ex}]");
    }
    println!("{ok}/{n} translate and validate");
}
