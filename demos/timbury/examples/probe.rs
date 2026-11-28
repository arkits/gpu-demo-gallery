//! Where shapes land over time: `probe DATA PART [SECONDS...]` prints the world
//! centre of every main-pass shape whose name contains PART (debugging).
use timbury::{anim::Animation, data::Files, demo, model::Model, tree};

fn main() -> Result<(), timbury::Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data, part, times @ ..] = args.as_slice() else {
        return Err("usage: probe DATA PART [SECONDS...]".into());
    };
    let files = Files::from_dir(std::path::Path::new(data))?;
    let read = |name: &str| tree::read_binary(files.get(name)?);
    if std::env::var_os("PROBE_SWARM").is_some() {
        let text = String::from_utf8_lossy(files.get(demo::SWARMBUG)?).into_owned();
        let swarm = Model::new(&tree::read_text(&text)?, &files)?;
        let w = swarm.pose(None, &[]);
        for s in &swarm.shapes {
            let bones = swarm.bones(s, &w);
            if let timbury::model::Geometry::Mesh(m) | timbury::model::Geometry::Plain(m) =
                &s.geometry
            {
                let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
                for v in &m.moving {
                    let p = bones[0].transform_point3(glam::Vec3::from(v.position));
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
                println!("{} world box {lo:?} .. {hi:?}", s.name);
            }
        }
        return Ok(());
    }
    let mut model = Model::new(&read(demo::TIMBURY)?, &files)?;
    let anim = read(demo::ANIMATION)?;
    if let Ok(node) = std::env::var("PROBE_KEYS") {
        for c in anim.nodes("animations")[0].nodes("channels") {
            if c.text("targetNode") != node {
                continue;
            }
            for axis in ["xCurve", "yCurve", "zCurve"] {
                let Some(curve) = c.node(axis) else { continue };
                let keys: Vec<String> = curve
                    .floats("keyframes")
                    .chunks_exact(8)
                    .scan(f32::NAN, |last, k| {
                        let changed = (k[1] - *last).abs() > 0.05 || last.is_nan();
                        *last = k[1];
                        Some(changed.then(|| format!("{:.2}:{:.2}", k[0], k[1])))
                    })
                    .flatten()
                    .collect();
                println!(
                    "{} {axis} {}: {}",
                    c.text("targetField"),
                    keys.len(),
                    keys.join(" ")
                );
            }
        }
    }
    model.add_animation(Animation::read(&anim.nodes("animations")[0])?);
    model.stage();
    let dance = &model.animations[0];
    let times: Vec<f64> = match times.is_empty() {
        true => vec![0.0, 5.0, 20.0, 36.0],
        false => times.iter().map(|t| t.parse()).collect::<Result<_, _>>()?,
    };
    let head = model.find("BL_Head_J").ok_or("no head")?;
    if std::env::var_os("PROBE_TANGENT").is_some() {
        for s in model
            .shapes
            .iter()
            .filter(|s| s.name.contains("nvPrimary"))
            .take(60)
        {
            let timbury::model::Geometry::Mesh(m) = &s.geometry else {
                continue;
            };
            let (mut du_dot, mut dv_dot, mut n) = (0.0f32, 0.0f32, 0);
            for t in m.indices.chunks_exact(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| i as usize);
                let p = |i: usize| glam::Vec3::from(m.moving[i].position);
                let uv = |i: usize| glam::Vec2::from(m.fixed[i].uv);
                let (e1, e2, d1, d2) = (p(b) - p(a), p(c) - p(a), uv(b) - uv(a), uv(c) - uv(a));
                let det = d1.x * d2.y - d2.x * d1.y;
                if det.abs() < 1e-9 {
                    continue;
                }
                let du = ((e1 * d2.y - e2 * d1.y) / det).normalize_or_zero();
                let dv = ((e2 * d1.x - e1 * d2.x) / det).normalize_or_zero();
                let tan = glam::Vec4::from(m.fixed[a].tangent)
                    .truncate()
                    .normalize_or_zero();
                du_dot += tan.dot(du);
                dv_dot += tan.dot(dv);
                n += 1;
            }
            if n > 0 {
                println!(
                    "{:60} du {:+.2} dv {:+.2} w {}",
                    s.name,
                    du_dot / n as f32,
                    dv_dot / n as f32,
                    m.fixed[0].tangent[3]
                );
            }
        }
        return Ok(());
    }
    if std::env::var_os("PROBE_HEAD").is_some() {
        let rest = model.pose(None, &[]);
        let inv = rest[head].inverse();
        for s in model
            .shapes
            .iter()
            .filter(|s| s.name.contains("headMesh") && s.name.contains("nvPrimary"))
        {
            if let timbury::model::Geometry::Mesh(m) | timbury::model::Geometry::Plain(m) =
                &s.geometry
            {
                let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
                for v in &m.moving {
                    let p = inv.transform_point3(glam::Vec3::from(v.position));
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
                println!("{} head-local box {lo:?} .. {hi:?}", s.name);
            }
        }
    }
    for &t in &times {
        let world = model.pose(Some((dance, t)), &[]);
        println!("t={t} head {:?}", world[head].w_axis.truncate());
        for name in std::env::var("PROBE_NODES")
            .unwrap_or_default()
            .split(',')
            .filter(|n| !n.is_empty())
        {
            if let Some(at) = model.find(name) {
                let m = world[at];
                println!(
                    "  {name:20} at {:?} looks {:?}",
                    m.w_axis.truncate(),
                    -m.z_axis.truncate().normalize()
                );
            }
        }
        for (k, s) in model.shapes.iter().enumerate() {
            if !s.name.contains(part.as_str()) || !s.name.contains("nvPrimary") {
                continue;
            }
            let bones = model.bones(s, &world);
            let c = bones[0].transform_point3(s.center);
            let names: Vec<_> = s.bones.iter().map(|b| model.transform_name(b.0)).collect();
            println!(
                "  {k:4} {:60} {:8.1} {:8.1} {:8.1}  {:?}",
                s.name.replace("ShapeShape_nvPrimaryRenderPass", ""),
                c.x,
                c.y,
                c.z,
                &names[..names.len().min(3)]
            );
        }
    }
    Ok(())
}
