use supersonic_sled::scene::{DirFs, Scene};
fn main() {
    let fs = DirFs::new(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data"
    )));
    let s = Scene::load(&fs).unwrap();
    for ss in s.list("simScenes") {
        let actors = ss.nodes("actors");
        let en = actors
            .iter()
            .filter(|a| a.num("enabled").unwrap_or(1.0) != 0.0)
            .count();
        let st = actors
            .iter()
            .filter(|a| a.num("isStatic").unwrap_or(0.0) != 0.0)
            .count();
        let mut kinds = std::collections::BTreeMap::new();
        for c in ss.nodes("constraints") {
            *kinds.entry(c.kind.clone()).or_insert(0) += 1;
        }
        let mut sk = std::collections::BTreeMap::new();
        for a in &actors {
            for sh in a.nodes("shapes") {
                *sk.entry(sh.kind.clone()).or_insert(0) += 1;
            }
        }
        println!(
            "{}: actors {} enabled {} static {} constraints {:?} shapes {:?}",
            ss.name,
            actors.len(),
            en,
            st,
            kinds,
            sk
        );
    }
    if let Some(ss) = s
        .list("simScenes")
        .iter()
        .find(|n| n.name == "sled_SimScene")
    {
        for a in ss.nodes("actors") {
            if a.num("enabled").unwrap_or(1.0) != 0.0 {
                println!("  enabled: {} static={:?}", a.name, a.num("isStatic"));
            }
        }
        for c in ss.nodes("constraints").iter().take(6) {
            println!(
                "{} {} {:?}",
                c.kind,
                c.name,
                c.fields.iter().map(|f| f.0.clone()).collect::<Vec<_>>()
            );
        }
    }
}
