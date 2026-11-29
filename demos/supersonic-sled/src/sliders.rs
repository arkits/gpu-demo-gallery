//! Slider files (`models/basesliders_*.txt`, `favsliders.txt`): `owner/param v0 v1 v2 v3`
//! or `nodeName v0 v1 v2 v3`, applied over the scene's FloatParams at start
//! (`NVGUISliderManager::LoadSliders`). `DEMO_PARAMS` holds the application's own tunables.

use crate::nma::{Item, Node};
use crate::scene::{Fs, Scene};
use std::collections::HashMap;

pub const FILES: &[&str] = &[
    "bin/../models/basesliders_GLOBAL_PARAMS.txt",
    "bin/../models/basesliders_VS_PARAMS.txt",
    "bin/../models/basesliders_FS_PARAMS.txt",
    "bin/../models/basesliders_SHAPE_PARAMS.txt",
    "bin/../models/basesliders_DEMO_PARAMS.txt",
    "bin/../models/favsliders.txt",
];

#[derive(Default, Clone)]
pub struct Sliders {
    pub values: HashMap<String, [f32; 4]>,
}

impl Sliders {
    pub fn load(fs: &dyn Fs) -> Sliders {
        let mut s = Sliders::default();
        for f in FILES {
            let p = f.replace("bin/../", "");
            let Some(b) = fs.read(&p) else { continue };
            for line in String::from_utf8_lossy(&b).lines() {
                let mut w = line.split_whitespace();
                let Some(k) = w.next() else { continue };
                let v: Vec<f32> = w.filter_map(|x| x.parse().ok()).collect();
                if v.is_empty() {
                    continue;
                }
                let mut a = [0.0; 4];
                for (i, x) in v.iter().take(4).enumerate() {
                    a[i] = *x;
                }
                s.values.insert(k.to_string(), a);
            }
        }
        s
    }

    pub fn get(&self, k: &str) -> [f32; 4] {
        self.values.get(k).copied().unwrap_or([0.0; 4])
    }

    pub fn f(&self, k: &str) -> f32 {
        self.get(k)[0]
    }

    /// Write the slider values into the scene's param nodes.
    pub fn apply(&self, scene: &mut Scene) -> usize {
        let mut by_owner: HashMap<&str, Vec<(&str, [f32; 4])>> = HashMap::new();
        let mut by_name: HashMap<&str, [f32; 4]> = HashMap::new();
        for (k, v) in &self.values {
            match k.split_once('/') {
                Some((o, p)) => by_owner.entry(o).or_default().push((p, *v)),
                None => {
                    by_name.insert(k, *v);
                }
            }
        }
        let mut n = 0;
        fn set_value(c: &mut Node, v: [f32; 4]) {
            let items = vec![
                Item::Num(v[0] as f64),
                Item::Num(v[1] as f64),
                Item::Num(v[2] as f64),
                Item::Num(v[3] as f64),
            ];
            match c.fields.iter_mut().find(|f| f.0 == "value") {
                Some(f) => f.1 = items,
                None => c.fields.push(("value".into(), items)),
            }
        }
        fn visit(
            n: &mut Node,
            owner: Option<&[(&str, [f32; 4])]>,
            by_owner: &HashMap<&str, Vec<(&str, [f32; 4])>>,
            by_name: &HashMap<&str, [f32; 4]>,
            count: &mut usize,
        ) {
            let mine = by_owner
                .get(n.name.as_str())
                .map(|v| v.as_slice())
                .or(owner);
            if matches!(n.kind.as_str(), "FloatParam" | "IntParam" | "UintParam") {
                if let Some(v) = by_name.get(n.name.as_str()) {
                    set_value(n, *v);
                    *count += 1;
                } else if let (Some(list), Some(pn)) =
                    (mine, n.str("paramName").map(str::to_string))
                {
                    if let Some((_, v)) = list.iter().find(|(p, _)| *p == pn) {
                        set_value(n, *v);
                        *count += 1;
                    }
                }
            }
            for (_, items) in &mut n.fields {
                visit_items(items, mine, by_owner, by_name, count);
            }
        }
        fn visit_items(
            items: &mut [Item],
            owner: Option<&[(&str, [f32; 4])]>,
            by_owner: &HashMap<&str, Vec<(&str, [f32; 4])>>,
            by_name: &HashMap<&str, [f32; 4]>,
            count: &mut usize,
        ) {
            for it in items {
                match it {
                    Item::Node(c) => visit(c, owner, by_owner, by_name, count),
                    Item::List(l) => {
                        for t in l {
                            visit_items(t, owner, by_owner, by_name, count);
                        }
                    }
                    _ => {}
                }
            }
        }
        for list in scene.lists.values_mut() {
            for node in list.iter_mut() {
                visit(node, None, &by_owner, &by_name, &mut n);
            }
        }
        n
    }

    /// COLOR_CORRECT_CB from `ColorCorrect_dataParams` (`0x46f0e0`, `0x46f630`).
    pub fn color_correct(&self) -> HashMap<String, [f32; 4]> {
        use glam::{Mat4, Vec3};
        let g = |k: &str| self.f(&format!("ColorCorrect_dataParams/{k}"));
        let (bright, contrast, sat, shift) = (
            g("Brightness"),
            g("Contrast"),
            g("Saturation"),
            g("ColorShift"),
        );
        let (in_b, in_g, in_w, out_b, out_w) = (
            g("inputBlack"),
            g("inputGamma"),
            g("inputWhite"),
            g("outputBlack"),
            g("outputWhite"),
        );
        // Rotate the grey axis onto z, hue-rotate and scale saturation there, rotate back;
        // contrast about 0.5, then brightness.
        let grey = Vec3::ONE.normalize();
        let to_z = Mat4::from_quat(glam::Quat::from_rotation_arc(grey, Vec3::Z));
        let hue = Mat4::from_rotation_z(shift * std::f32::consts::PI);
        let satm = Mat4::from_scale(Vec3::new(sat, sat, 1.0));
        let c = Mat4::from_translation(Vec3::splat(0.5))
            * Mat4::from_scale(Vec3::splat(contrast))
            * Mat4::from_translation(Vec3::splat(-0.5));
        let m = Mat4::from_scale(Vec3::splat(bright)) * c * to_z.inverse() * satm * hue * to_z;
        let rows = m.transpose();
        let mut out = HashMap::new();
        let row = |i: usize| rows.col(i).to_array();
        out.insert("COLOR_CORRECT_CB/colorMat_x".into(), row(0));
        out.insert("COLOR_CORRECT_CB/colorMat_y".into(), row(1));
        out.insert("COLOR_CORRECT_CB/colorMat_z".into(), row(2));
        out.insert(
            "COLOR_CORRECT_CB/outWmOutB".into(),
            [out_w - out_b, 0.0, 0.0, 0.0],
        );
        out.insert(
            "COLOR_CORRECT_CB/oneOverInWmInB".into(),
            [1.0 / (in_w - in_b), 0.0, 0.0, 0.0],
        );
        out.insert("COLOR_CORRECT_CB/inBlack".into(), [in_b, 0.0, 0.0, 0.0]);
        out.insert(
            "COLOR_CORRECT_CB/inGamma".into(),
            [1.0 / in_g, 0.0, 0.0, 0.0],
        );
        out.insert("COLOR_CORRECT_CB/outBlack".into(), [out_b, 0.0, 0.0, 0.0]);
        out
    }
}
