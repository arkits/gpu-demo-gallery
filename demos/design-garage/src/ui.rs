//! State and controls shared by the front ends, as JSON for the web page.

use crate::app::{App, Pick};
use crate::ptx;
use crate::render::Entry;

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push(' '),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn num(v: f32) -> String {
    if v.is_finite() {
        format!("{v}")
    } else {
        "0".into()
    }
}

pub fn catalog(app: &App) -> String {
    let c = &app.catalog;
    let scenes: Vec<String> = c
        .scenes
        .iter()
        .map(|s| {
            format!(
                "{{\"name\":{},\"thumb\":{}}}",
                esc(&s.name),
                esc(&s.thumbnail)
            )
        })
        .collect();
    let models = |v: &Vec<crate::app::ModelItem>| -> String {
        let items: Vec<String> = v
            .iter()
            .map(|m| {
                let styles: Vec<String> = m
                    .styles
                    .iter()
                    .map(|s| {
                        format!(
                            "{{\"name\":{},\"mf\":{},\"thumb\":{}}}",
                            esc(&s.name),
                            esc(&s.mf),
                            esc(&s.thumbnail)
                        )
                    })
                    .collect();
                format!(
                    "{{\"name\":{},\"thumb\":{},\"styles\":[{}]}}",
                    esc(&m.name),
                    esc(&m.thumbnail),
                    styles.join(",")
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    };
    format!(
        "{{\"scenes\":[{}],\"vehicles\":{},\"environments\":{}}}",
        scenes.join(","),
        models(&c.vehicles),
        models(&c.environments)
    )
}

/// Parse `float UIMin = 1.0f; ... string UILabel = "Gloss U";`.
pub fn parse_annotation(a: &str) -> (String, Option<f32>, Option<f32>, f32) {
    let mut label = String::new();
    let (mut lo, mut hi, mut steps) = (None, None, 1.0);
    for part in a.split(';') {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let key = k.split_whitespace().last().unwrap_or("");
        let v = v.trim();
        match key {
            "UILabel" => label = v.trim_matches('"').to_string(),
            "UIMin" => lo = v.trim_end_matches('f').parse().ok(),
            "UIMax" => hi = v.trim_end_matches('f').parse().ok(),
            "UIStepsPower" => steps = v.trim_end_matches('f').parse().unwrap_or(1.0),
            _ => {}
        }
    }
    (label, lo, hi, steps)
}

pub fn state(app: &mut App, annotations: &[Vec<(String, String)>]) -> String {
    let s = &app.session;
    let v = &s.view;
    let mut o = format!(
        "{{\"iteration\":{},\"photoreal\":{},\"hq\":{},\"rendering\":{},\"navigating\":{},\"scale\":{},\"scene\":{},\"vehicle\":{},\"environment\":{},\"style\":{},\
         \"dof\":{},\"fov\":{},\"bloom\":{},\"vignetting\":{},\"gamma\":{},\"exposure\":{},\"turbidity\":{},\"overcast\":{},\"sunPhi\":{},\"sunTheta\":{},\"pick\":{},\"cycle\":{}",
        app.iteration,
        app.entry == Entry::MonteCarlo,
        app.hq,
        app.rendering,
        app.navigating(),
        num(app.scale),
        app.scene_index.map(|i| i as i64).unwrap_or(-1),
        app.vehicle_index().map(|i| i as i64).unwrap_or(-1),
        app.environment_index().map(|i| i as i64).unwrap_or(-1),
        esc(&s.vehicle.as_ref().map(|v| v.mf.clone()).unwrap_or_default()),
        num(v.lens.f_number),
        num(v.lens.focal_length),
        num(s.tone.bloom),
        num(s.tone.vignetting),
        num(s.tone.gamma),
        num(s.tone.exposure),
        num(s.lighting.turbidity),
        num(s.lighting.overcast),
        num(s.lighting.sun_phi),
        num(s.lighting.sun_theta),
        esc(match app.pick {
            Pick::None => "",
            Pick::Material => "material",
            Pick::Focus => "focus",
            Pick::Pivot => "pivot",
        }),
        app.cycle
    );
    if let Some(m) = app.selected_material() {
        let mut params = Vec::new();
        for (name, ann) in &annotations[m.program] {
            let Some(vals) = m.params.get(name) else {
                continue;
            };
            let (label, lo, hi, steps) = parse_annotation(ann);
            let f: Vec<String> = vals.iter().map(|x| num(f32::from_bits(*x))).collect();
            let kind = if vals.len() >= 3 { "color" } else { "float" };
            params.push(format!(
                "{{\"name\":{},\"label\":{},\"kind\":\"{kind}\",\"min\":{},\"max\":{},\"steps\":{},\"value\":[{}]}}",
                esc(name),
                esc(&label),
                num(lo.unwrap_or(0.0)),
                num(hi.unwrap_or(1.0)),
                num(steps),
                f.join(",")
            ));
        }
        o.push_str(&format!(
            ",\"material\":{{\"name\":{},\"program\":{},\"params\":[{}]}}",
            esc(&m.name),
            esc(crate::shader::PROGRAMS[m.program]),
            params.join(",")
        ));
    }
    o.push('}');
    o
}

/// Slider / control setters by name (the QML property lists).
pub fn set(app: &mut App, name: &str, v: f32) {
    let s = &mut app.session;
    match name {
        "dof" => app.set_lens(|l| l.f_number = v),
        "fov" => app.set_lens(|l| l.focal_length = v),
        "bloom" => s.tone.bloom = v,
        "vignetting" => s.tone.vignetting = v,
        "gamma" => s.tone.gamma = v,
        "exposure" => s.tone.exposure = v,
        "turbidity" => {
            s.lighting.turbidity = v;
            app.restart();
        }
        "overcast" => {
            s.lighting.overcast = v;
            app.restart();
        }
        "sunPhi" => {
            s.lighting.sun_phi = v;
            app.restart();
        }
        "sunTheta" => {
            s.lighting.sun_theta = v;
            app.restart();
        }
        "scale" => {
            app.scale = v.clamp(0.1, 1.0);
            app.restart();
        }
        _ => {}
    }
}

pub fn set_material_param(app: &mut App, name: &str, values: &[f32]) {
    let Some(m) = app.selected_material() else {
        return;
    };
    if let Some(slot) = m.params.get_mut(name) {
        for (k, x) in values.iter().enumerate().take(slot.len()) {
            slot[k] = x.to_bits();
        }
    }
    app.materials_changed();
}

pub fn program_annotations(src: &crate::shader::Sources) -> Vec<Vec<(String, String)>> {
    src.materials.iter().map(ptx::annotations).collect()
}

fn f4(v: &[f32]) -> String {
    v.iter()
        .map(|x| format!("{x:.6}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn rtfx_entries(
    out: &mut String,
    mats: &[crate::scene::Material],
    annotations: &[Vec<(String, String)>],
) {
    for m in mats {
        let prog = crate::shader::PROGRAMS[m.program];
        out.push_str(&format!(
            "        <RTFx name=\"{}\" override=\"{prog}\">\n",
            m.name
        ));
        let mut names: Vec<&String> = annotations[m.program]
            .iter()
            .map(|(n, _)| n)
            .filter(|n| m.params.contains_key(*n))
            .collect();
        names.sort();
        for n in names {
            let v: Vec<f32> = m.params[n].iter().map(|x| f32::from_bits(*x)).collect();
            let ty = if v.len() >= 4 { "float4" } else { "float" };
            out.push_str(&format!(
                "            <parameter name=\"{n}\" type=\"{ty}\" value=\"{}\" />\n",
                f4(&v)
            ));
        }
        out.push_str("        </RTFx>\n");
    }
}

/// Save Scene (.sf) in the original's layout.
pub fn scene_file(app: &App, annotations: &[Vec<(String, String)>]) -> String {
    let s = &app.session;
    let sky = crate::scene::Sky::new(
        s.lighting.sun_phi,
        s.lighting.sun_theta,
        s.lighting.turbidity,
    );
    let v = &s.view;
    let mut o = String::from(
        "<?xml version=\"1.0\" ?>\n<scene>\n    <scenestate>\n        <RTFx name=\"RTFxSceneAttribute\">\n",
    );
    let p1 = |o: &mut String, n: &str, x: f32| {
        o.push_str(&format!(
            "            <parameter name=\"{n}\" type=\"float\" value=\"{x:.6}\" />\n"
        ))
    };
    let p3 = |o: &mut String, n: &str, x: &[f32]| {
        o.push_str(&format!(
            "            <parameter name=\"{n}\" type=\"float3\" value=\"{}\" />\n",
            f4(x)
        ))
    };
    p1(&mut o, "overcast", s.lighting.overcast);
    p1(&mut o, "exposure", s.tone.exposure);
    p1(&mut o, "BloomFrac", s.tone.bloom);
    p1(&mut o, "vignetting", s.tone.vignetting);
    p1(&mut o, "gamma", s.tone.gamma);
    p3(&mut o, "sunDirection", &sky.sun_direction());
    p3(&mut o, "sunColor", &sky.sun_color());
    p1(&mut o, "sunPhi", s.lighting.sun_phi);
    p1(&mut o, "sunTheta", s.lighting.sun_theta);
    p1(&mut o, "turbidity", s.lighting.turbidity);
    for (k, c) in sky.c.iter().enumerate() {
        p3(&mut o, &format!("c{k}"), c);
    }
    p3(&mut o, "inv_divisor_Yxy", &sky.inv_divisor_yxy);
    p1(&mut o, "camFocalDistance", v.lens.focus);
    p1(&mut o, "camLensRadius", v.lens.lens_radius());
    p1(&mut o, "camSensorDistance", v.lens.sensor_distance());
    o.push_str("        </RTFx>\n");
    for el in [s.env.as_ref(), s.vehicle.as_ref()].into_iter().flatten() {
        rtfx_entries(&mut o, &el.materials, annotations);
    }
    o.push_str("    </scenestate>\n    <elements>\n");
    let mp = |p: &str| p.replacen("res/models", "$models$", 1);
    if let Some(e) = &s.env {
        o.push_str(&format!(
            "        <element name=\"environment\" value=\"{}\" />\n",
            mp(&e.mf)
        ));
    }
    if let Some(e) = &s.vehicle {
        o.push_str(&format!(
            "        <element name=\"vehicle\" value=\"{}\" />\n",
            mp(&e.mf)
        ));
    }
    o.push_str("    </elements>\n    <cameras>\n");
    let mut cams = s.cameras.clone();
    if cams.is_empty() {
        cams.push(*v);
    }
    for c in &cams {
        let a = |x: glam::Vec3| format!("{:.6} {:.6} {:.6}", x.x, x.y, x.z);
        o.push_str(&format!(
            "        <camera direction=\"{}\" position=\"{}\" up=\"{}\" focusdist=\"{:.6}\" targetdist=\"{:.6}\" fov=\"{:.6}\" focalLength=\"{:.6}\" fNumber=\"{:.6}\" />\n",
            a(c.dir), a(c.eye), a(c.up), c.lens.focus, c.target_dist, c.lens.fov(4.0 / 3.0), c.lens.focal_length, c.lens.f_number
        ));
    }
    o.push_str("    </cameras>\n</scene>\n");
    o
}

/// Save Style (.mf) of the vehicle.
pub fn style_file(app: &App, annotations: &[Vec<(String, String)>]) -> String {
    let mut o = String::from("<?xml version=\"1.0\" ?>\n<scene>\n    <scenestate>\n");
    if let Some(v) = &app.session.vehicle {
        rtfx_entries(&mut o, &v.materials, annotations);
        o.push_str(&format!("    </scenestate>\n    <elements>\n        <element name=\"modelfile\" value=\"{}\" />\n    </elements>\n    <cameras />\n</scene>\n", v.sbf.replacen("res/models", "$models$", 1)));
    }
    o
}
