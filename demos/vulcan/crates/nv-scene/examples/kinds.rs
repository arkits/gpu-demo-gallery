//! Counts node kinds in a scene and prints the first few of one: `kinds FILE VIEWER [KIND]`.
use std::collections::BTreeMap;

fn walk<'a>(n: &'a nv_scene::Node, out: &mut BTreeMap<String, usize>, kind: &str, shown: &mut usize) {
    *out.entry(n.kind.to_string()).or_default() += 1;
    if n.kind == kind && *shown < 3 {
        *shown += 1;
        println!("{:#?}", n.fields);
    }
    for (_, v) in &n.fields {
        if let nv_scene::Value::Many(cs) = v {
            for c in cs {
                walk(c, out, kind, shown);
            }
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let v = match a[1].as_str() {
        "vulcan" => nv_scene::Viewer::Vulcan,
        "tm" => nv_scene::Viewer::TimeMachine,
        "toys" => nv_scene::Viewer::Toys,
        _ => nv_scene::Viewer::GasStation,
    };
    let n = nv_scene::read(&std::fs::read(&a[0]).unwrap(), v).unwrap();
    let mut out = BTreeMap::new();
    let mut shown = 0;
    walk(&n, &mut out, a.get(2).map(String::as_str).unwrap_or(""), &mut shown);
    for (k, c) in out {
        println!("{k} {c}");
    }
}
