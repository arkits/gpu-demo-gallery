//! Loads the scene and prints its state: `scene DATA [TIMES...]`.
use matrox_g400::{Error, data::Files, scene::Scene};

fn main() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let files = Files::from_path(std::path::Path::new(&args[0]))?;
    let t0 = std::time::Instant::now();
    let mut s = Scene::load(&files)?;
    println!(
        "loaded in {:?}: {} models, {} materials, {} textures, {} lights",
        t0.elapsed(),
        s.models.len(),
        s.materials.len(),
        s.textures.len(),
        s.lights.len()
    );
    let tri: usize = s
        .models
        .iter()
        .filter_map(|m| m.mesh.as_ref())
        .map(|m| m.groups.iter().map(|g| g.1.len() / 3).sum::<usize>())
        .sum();
    println!(
        "triangles {tri}; hidden {:?}",
        s.models
            .iter()
            .filter(|m| m.flags & 1 != 0 && m.spline.is_none())
            .map(|m| &m.name)
            .collect::<Vec<_>>()
    );
    println!(
        "paths {:?}",
        s.models
            .iter()
            .filter_map(|m| m.path.map(|p| (&m.name, &s.models[p].name)))
            .collect::<Vec<_>>()
    );
    println!(
        "uv anim {:?}",
        s.models
            .iter()
            .filter_map(|m| m.uv_texture.map(|t| (&m.name, &s.textures[t].name)))
            .collect::<Vec<_>>()
    );
    println!(
        "shapes {:?}",
        s.models
            .iter()
            .filter(|m| !m.shapes.is_empty())
            .map(|m| (&m.name, m.shapes.len(), m.anim.shape.is_some()))
            .collect::<Vec<_>>()
    );
    println!(
        "water {:?} fairy {:?} expanimnull {:?}",
        s.water.map(|i| &s.models[i].name),
        s.fairy.map(|i| &s.models[i].name),
        s.expanimnull.map(|i| &s.models[i].name)
    );
    println!(
        "camera pos {:?} int {:?}",
        s.camera.pos_model.map(|i| &s.models[i].name),
        s.camera.int_model.map(|i| &s.models[i].name)
    );
    for l in &s.lights {
        println!(
            "light {} follow {:?} r {} {}",
            l.name,
            l.follow.map(|i| &s.models[i].name),
            l.inner,
            l.outer
        );
    }
    let mats: Vec<_> = s
        .materials
        .iter()
        .filter(|m| m.flags != 0)
        .map(|m| (&m.name, m.flags))
        .collect();
    println!("material flags {mats:?}");
    for n in ["spline10_1", "spline13", "spline11_1"] {
        if let Some(m) = s.models.iter().find(|m| m.name == n) {
            let sp = m.spline.as_ref().unwrap();
            println!(
                "{n}: keys {} segs {} len {} k0 {:?} p(0.5) {:?} world {:?}",
                sp.keys.len(),
                sp.segments,
                sp.length,
                sp.keys[0],
                sp.point(0.5),
                m.world
            );
        } else {
            println!("{n} missing spline")
        }
    }
    for n in ["cube4_1_1", "cube1_1_1_1_1_3"] {
        let m = s.models.iter().find(|m| m.name == n).unwrap();
        let c = m.anim.path.as_ref().unwrap();
        println!(
            "{n} path keys {:?}",
            c.keys.iter().map(|k| (k.time, k.value)).collect::<Vec<_>>()
        );
    }
    for t in args[1..].iter().map(|t| t.parse::<f32>().unwrap()) {
        s.update(t);
        let c = &s.camera;
        println!("t={t}: eye {:?} at {:?} fov {}", c.eye, c.at, c.fov);
        for n in [
            "cube1_1_1_1_1_3",
            "cube1_1_1_1_1_1",
            "null2_1",
            "null3_1",
            "cube4_1_1",
            "expanimnull",
            "plotrecube_1",
            "mlogga_at_1",
        ] {
            if let Some(m) = s.models.iter().find(|m| m.name == n) {
                println!(
                    "   {n}: {:?} local {:?} rot {:?}",
                    m.world[3], m.trans, m.rot
                );
            }
        }
    }
    Ok(())
}
#[allow(dead_code)]
fn unused() {}
