use design_garage::shader;

fn ptx(name: &str) -> String {
    std::fs::read_to_string(format!("../../../_rea/designgarage/qrc/{name}")).unwrap()
}

#[test]
fn translated_programs_validate() {
    let src = shader::Sources::parse(
        &ptx("r005_7cb24.ptx"),
        &[
            &ptx("r008_94085.ptx"),
            &ptx("r006_841af.ptx"),
            &ptx("r002_749f2.ptx"),
            &ptx("r007_8d145.ptx"),
            &ptx("r009_99cbc.ptx"),
        ],
    )
    .unwrap();
    let wgsl = shader::build(&src).unwrap();
    std::fs::write("target/trace.wgsl", &wgsl).unwrap();
    println!("{} lines", wgsl.lines().count());
    let module = match naga::front::wgsl::parse_str(&wgsl) {
        Ok(m) => m,
        Err(e) => panic!("{}", e.emit_to_string(&wgsl)),
    };
    let mut v = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    if let Err(e) = v.validate(&module) {
        panic!("{}", e.emit_to_string(&wgsl));
    }
}
