//! Translates every material shader of the demo and validates the WGSL.
//!   cargo run --release --example shaders [filter]
use apollo_11::shader::{dxbc, wgsl};
use apollo_11::ue::{self, Assets, PakFile};
use std::collections::BTreeMap;
use std::path::Path;

fn mode(p: &dxbc::Prog) -> wgsl::Mode {
    match p {
        dxbc::Prog::Vs => wgsl::Mode::Vertex,
        dxbc::Prog::Ps => wgsl::Mode::Fragment,
        dxbc::Prog::Hs => wgsl::Mode::Hull,
        dxbc::Prog::Ds => wgsl::Mode::Domain,
        dxbc::Prog::Cs => wgsl::Mode::Compute,
        _ => wgsl::Mode::Vertex,
    }
}

fn main() {
    let filter = std::env::args().nth(1).unwrap_or_default();
    let pak = PakFile::open(Path::new(
        "data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak",
    ))
    .unwrap();
    let mut paths: Vec<String> = pak
        .paths()
        .filter(|p| p.starts_with("Lunar/") && p.ends_with(".uasset"))
        .cloned()
        .collect();
    paths.sort();
    let a = Assets::new(Box::new(pak));
    let mut errs: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let (mut ok, mut total) = (0, 0);
    for path in &paths {
        let p = a.file(path).unwrap();
        for i in 1..=p.exports.len() as i32 {
            if !matches!(
                p.class_name(p.export(i)),
                "Material" | "MaterialInstanceConstant"
            ) {
                continue;
            }
            let Ok(m) = ue::mat::load(&p, i, path) else {
                continue;
            };
            let Some(sm) = m.shader_map else { continue };
            for s in &sm.shaders {
                if !s.ty.contains(filter.as_str()) {
                    continue;
                }
                total += 1;
                if let Ok(d) = std::env::var("SAVE") {
                    let dir = format!("{d}/{}", sm.friendly);
                    std::fs::create_dir_all(&dir).ok();
                    std::fs::write(
                        format!(
                            "{dir}/{}__{}.dxbc",
                            s.vertex_factory.as_deref().unwrap_or("mat"),
                            s.ty
                        ),
                        &s.dxbc,
                    )
                    .ok();
                }
                let r = dxbc::parse(&s.dxbc).and_then(|sh| {
                    let md = mode(&sh.prog);
                    if matches!(sh.prog, dxbc::Prog::Gs) {
                        return Err("geometry shader".into());
                    }
                    // control points as the HS reads and writes them
                    let sig_layout = |sig: &[dxbc::SigElem]| wgsl::CpLayout {
                        elems: sig.iter().map(|e| (e.name.to_ascii_uppercase(), e.index, e.reg, e.mask.trailing_zeros())).collect(),
                        regs: sig.iter().map(|e| e.reg + 1).max().unwrap_or(0),
                    };
                    let (cp, hcp, in_cps, out_cps) = match md {
                        wgsl::Mode::Hull => {
                            let (i, o) = wgsl::hs_counts(&sh);
                            (sig_layout(&sh.isgn), sig_layout(&sh.osgn), i, o)
                        }
                        wgsl::Mode::Domain => (Default::default(), sig_layout(&sh.isgn), 12, 3),
                        _ => Default::default(),
                    };
                    let pc = if matches!(md, wgsl::Mode::Hull | wgsl::Mode::Domain) { wgsl::pc_layout(&sh) } else { Default::default() };
                    let link = wgsl::Link {
                        cp,
                        hcp,
                        pc,
                        in_cps,
                        out_cps,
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
                        if std::env::var("DUMP").is_ok() {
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
                    Ok(()) => ok += 1,
                    Err(e) => {
                        let key: String = e.chars().take(120).collect();
                        let ent = errs
                            .entry(key)
                            .or_insert((0, format!("{} {}", sm.friendly, s.ty)));
                        ent.0 += 1;
                    }
                }
            }
        }
    }
    for (e, (n, ex)) in &errs {
        println!("{n:5} {e}   [{ex}]");
    }
    println!("{ok}/{total} shaders translate and validate");
}
#[allow(dead_code)]
pub fn dump_one() {}
