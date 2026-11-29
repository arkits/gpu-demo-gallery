//! Lists the Cg programs of the demo's scenes, one JSON object a line, for tools/hh_compile.py:
//! `{"filename": "..\\shaders\\x.fp30", "entry": "main", "profile": "gp4fp"}`.
//! The profile is the latest one of the program's stage (HumanHead.exe 0x496290, 0x4975a0).
use std::path::Path;

fn profile(p: u32) -> &'static str {
    match p {
        1..=6 => "gp4vp",
        7 | 8 => "gp4gp",
        _ => "gp4fp",
    }
}

fn word_profile(w: &str) -> u32 {
    // 0x4ff210
    [
        "", "vs_1_1", "vs_2_0", "vs_2_a", "vs_3_0", "vs_4_0", "", "gs_4_0", "", "ps_1_1", "ps_1_2",
        "ps_1_3", "ps_1_4", "ps_2_0", "ps_2_a", "ps_2_b", "ps_3_0", "ps_4_0",
    ]
    .iter()
    .position(|x| *x == w)
    .unwrap_or(0) as u32
}

fn main() {
    let dir = std::env::args().nth(1).expect("demo folder");
    let d = Path::new(&dir);
    let scene = nv_scene::read(&std::fs::read(d.join("models/skin1.nmb")).unwrap()).unwrap();
    let menu =
        nv_scene::nma::read(&std::fs::read_to_string(d.join("models/menu.nma")).unwrap()).unwrap();
    for s in scene.many("shaders").iter().chain(menu.many("shaders")) {
        let p = s
            .int("profile")
            .unwrap_or_else(|| word_profile(s.word("profile").unwrap_or("")));
        let e = s.str("entryFunc").unwrap_or("");
        println!(
            "{{\"filename\": {:?}, \"entry\": {:?}, \"profile\": {:?}}}",
            s.str("filename").unwrap(),
            if e.is_empty() { "main" } else { e },
            profile(p)
        );
    }
}
