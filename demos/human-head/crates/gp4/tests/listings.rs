//! Translates every listing the demo's programs compile to (data/asm, from tools/hh_compile.py)
//! and validates the WGSL.
use std::path::PathBuf;

#[test]
fn all_listings_translate_and_validate() {
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/asm"));
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut n = 0;
    for e in rd {
        let p = e.unwrap().path();
        if p.extension().is_none_or(|x| x != "asm") {
            continue;
        }
        let text = std::fs::read_to_string(&p).unwrap();
        let prog = gp4::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        for flip in [false, true] {
            let (src, _) = gp4::wgsl(&prog, &gp4::Options { flip_y: flip }).unwrap();
            let m = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{}: {}\n{src}", p.display(), e.emit_to_string(&src)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&m)
            .unwrap_or_else(|e| panic!("{}: {e:?}\n{src}", p.display()));
        }
        n += 1;
    }
    assert_eq!(n, 29);
}
