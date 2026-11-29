use design_garage::{
    content::{Dir, Files},
    native,
    session::Session,
};
/// Material dump for debugging: cargo test --release --test mats -- --ignored --nocapture
#[test]
#[ignore]
fn dump() {
    let files = Dir::open(std::path::Path::new("data")).unwrap();
    let src = native::sources(&files).unwrap();
    let mut s = Session::new(&src);
    s.load_scene(&files, "Default.sf", &mut |p| {
        native::load_model(&files, p).map(std::rc::Rc::new)
    })
    .unwrap();
    for el in [s.env.as_ref().unwrap(), s.vehicle.as_ref().unwrap()] {
        for (i, m) in el.materials.iter().enumerate().take(80) {
            let sb = &el.model.materials[i];
            let tex: Vec<String> = [
                "diffuseTexture",
                "specularTexture",
                "bumpTexture",
                "transparentTexture",
            ]
            .iter()
            .filter_map(|k| {
                m.params
                    .get(*k)
                    .filter(|v| v[0] != u32::MAX)
                    .map(|v| format!("{k}={}", v[0]))
            })
            .collect();
            println!(
                "{:28} ann={:20} prog={} cs={:?} diff={:?} tc={:?} {:?}",
                m.name,
                sb.annotation,
                m.program,
                m.params.get("componentState"),
                m.get_f("diffuseColor"),
                m.params.get("diffuseTexCoordID"),
                tex
            );
        }
    }
}
