//! Prints a shader's translated WGSL: `cargo run --example wgsl -- NAME [context] [pass]`.
use std::path::PathBuf;

use stone_giant::res::bundle::{Bundles, kind};
use stone_giant::res::hash::h32;
use stone_giant::res::shaderlib;
use stone_giant::shader::{dxbc, wgsl};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::env::var_os("STONE_GIANT_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| "data".into());
    let mut b = Bundles::default();
    for e in std::fs::read_dir(dir.join("bundle")).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_none() {
            b.add(std::fs::read(&p).unwrap());
        }
    }
    let want = if let Some(x) = a[0].strip_prefix("#") {
        u32::from_str_radix(x, 16).unwrap()
    } else {
        h32(&a[0])
    };
    let ctx = h32(a.get(1).map_or("default", |s| s));
    let pass: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let stage_filter = a.get(3).cloned();
    for name in b.names_of(kind::shader_library()) {
        let lib = shaderlib::parse(b.get(kind::shader_library(), name).unwrap()).unwrap();
        for s in lib.shaders.iter().filter(|s| s.name == want) {
            let passes = &s.contexts.iter().find(|c| c.0 == ctx).unwrap().1;
            let t = passes[pass].template;
            let ti = lib.templates.iter().position(|x| x.name == t).unwrap();
            let p = &lib.programs[ti][0];
            println!("// states {:?}\n// samplers {:?}", p.states, p.samplers);
            let parsed: Vec<Option<dxbc::Shader>> = p
                .stages
                .iter()
                .map(|s| (!s.code.is_empty()).then(|| dxbc::parse(&s.code).unwrap()))
                .collect();
            let mut link = wgsl::Link::default();
            if let Some(ps) = &parsed[4] {
                link.varyings = wgsl::fragment_varyings(ps);
            }
            if let Some(vs) = &parsed[0] {
                link.cp = wgsl::cp_layout(vs);
            }
            if let Some(hs) = &parsed[2] {
                link.pc = wgsl::pc_layout(hs);
            }
            for (i, sh) in parsed.iter().enumerate() {
                let Some(sh) = sh else { continue };
                let names = ["vs", "ds", "hs", "gs", "ps", "cs"];
                if stage_filter.as_deref().is_some_and(|f| f != names[i]) {
                    continue;
                }
                let mode = match i {
                    0 if parsed[1].is_some() => wgsl::Mode::VertexToBuffer,
                    0 => wgsl::Mode::Vertex,
                    2 => wgsl::Mode::Hull,
                    1 => wgsl::Mode::Domain,
                    4 => wgsl::Mode::Fragment,
                    _ => wgsl::Mode::Compute,
                };
                println!(
                    "// ===== {} isgn {:?}\n// osgn {:?}",
                    names[i],
                    sh.isgn
                        .iter()
                        .map(|e| (&e.name, e.index, e.reg, e.mask))
                        .collect::<Vec<_>>(),
                    sh.osgn
                        .iter()
                        .map(|e| (&e.name, e.index, e.reg, e.mask))
                        .collect::<Vec<_>>()
                );
                for cb in &sh.rdef.cbs {
                    println!(
                        "// cb {} {:?}",
                        cb.name,
                        cb.vars
                            .iter()
                            .map(|v| (&v.name, v.offset))
                            .collect::<Vec<_>>()
                    );
                }
                println!(
                    "// binds {:?}",
                    sh.rdef
                        .binds
                        .iter()
                        .map(|b| (&b.name, b.ty, b.slot))
                        .collect::<Vec<_>>()
                );
                println!("{}", wgsl::translate(sh, mode, &link).unwrap().wgsl);
            }
        }
    }
}
