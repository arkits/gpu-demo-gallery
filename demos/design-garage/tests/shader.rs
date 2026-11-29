//! Translates the RTFx programs of data/DesignGarage.exe and validates the WGSL with naga.
use design_garage::{
    content::{self, Files},
    shader,
};

#[test]
fn translated_programs_validate() {
    let Ok(files) = content::Dir::open(std::path::Path::new("data")) else {
        eprintln!("skipped: data/ does not hold the Design Garage files");
        return;
    };
    let r = content::resources(&files.read("DesignGarage.exe").unwrap()).unwrap();
    let src = shader::Sources::parse(
        &r.raygen,
        &[&r.uber, &r.phong, &r.metal, &r.glass, &r.carpaint],
    )
    .unwrap();
    let wgsl = shader::build(&src).unwrap();
    let module = naga::front::wgsl::parse_str(&wgsl)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
    let mut v = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    if let Err(e) = v.validate(&module) {
        panic!("{}", e.emit_to_string(&wgsl));
    }
}
