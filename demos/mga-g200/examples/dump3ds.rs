//! Prints what a 3DS file holds as the exe reads it.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let d = std::fs::read(&a[1]).unwrap();
    let f = mga_g200::tds::load(&d).unwrap();
    println!("frames {} fog {:?} on {}", f.frames, f.fog, f.fog_on);
    for m in &f.materials {
        println!("mtl {:?} diff {:?} sh {} fl {} t1 {:?} t2 {:?}", m.name, m.diffuse, m.shading, m.flags, m.tex1, m.tex2);
    }
    for m in &f.meshes {
        println!("mesh {:?} v {} f {} uv {} origin {:?}", m.name, m.verts.len(), m.faces.len(), m.uvs.len(), m.pivot_origin);
    }
    for c in &f.cameras {
        println!("cam {:?} lens {} far {} pos {:?} tgt {:?}", c.name, c.lens, c.far, c.pos, c.target);
    }
    for l in &f.lights {
        println!("light {:?} pos {:?} col {:?} range {} mult {}", l.name, l.pos, l.color, l.range, l.mult);
    }
    for r in &f.recs {
        println!("rec {:?} {:?} id {} parent {} target {} listed {} pos {} rot {} fov {} roll {}", r.name, r.obj, r.id, r.parent, r.target, r.listed,
            r.pos.as_ref().map_or(0, |t| t.keys.len()), r.rot.as_ref().map_or(0, |t| t.keys.len()),
            r.fov.as_ref().map_or(0, |t| t.keys.len()), r.roll.as_ref().map_or(0, |t| t.keys.len()));
    }
}
