//! Design Garage scene, style and model list files (.sf, .mf, .xml) and the parameters derived
//! from them on the CPU: materials, the Preetham sky (class `Sky`, 0x4333a0 / 0x4339c0) and the
//! thin-lens camera (`DOFCamera`, 0x407fc0 / 0x407d70).

use std::collections::HashMap;

use crate::ptx;
use crate::sbf;

#[derive(Debug, Clone)]
pub struct Tag {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub close: bool,
    pub empty: bool,
}

impl Tag {
    pub fn get(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(a, _)| a == k)
            .map(|(_, v)| v.as_str())
    }
}

/// Minimal tag scanner for the simple XML Design Garage writes (TinyXML).
pub fn tags(text: &str) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find('<') {
        let Some(j) = rest[i..].find('>') else { break };
        let inner = &rest[i + 1..i + j];
        rest = &rest[i + j + 1..];
        if inner.starts_with('?') || inner.starts_with('!') {
            continue;
        }
        let close = inner.starts_with('/');
        let empty = inner.ends_with('/');
        let inner = inner.trim_start_matches('/').trim_end_matches('/').trim();
        let (name, mut a) = match inner.find(char::is_whitespace) {
            Some(k) => (&inner[..k], &inner[k..]),
            None => (inner, ""),
        };
        let mut attrs = Vec::new();
        loop {
            a = a.trim_start();
            let Some(eq) = a.find('=') else { break };
            let key = a[..eq].trim().to_string();
            let after = a[eq + 1..].trim_start();
            let q = after.chars().next().unwrap_or('"');
            let after = &after[1..];
            let Some(end) = after.find(q) else { break };
            attrs.push((key, after[..end].to_string()));
            a = &after[end + 1..];
        }
        out.push(Tag {
            name: name.to_string(),
            attrs,
            close,
            empty,
        });
    }
    out
}

fn floats(s: &str) -> Vec<f32> {
    s.split(',')
        .filter_map(|v| v.trim().parse::<f32>().ok())
        .collect()
}

#[derive(Debug, Clone, Default)]
pub struct RtfxOverride {
    pub name: String,
    pub program: Option<String>,
    pub params: Vec<(String, Vec<f32>)>,
}

#[derive(Debug, Clone, Default)]
pub struct Camera {
    pub direction: [f32; 3],
    pub position: [f32; 3],
    pub up: [f32; 3],
    pub focus_dist: f32,
    pub target_dist: f32,
    pub fov: f32,
    pub focal_length: f32,
    pub f_number: f32,
}

/// Contents of a .sf or .mf file.
#[derive(Debug, Clone, Default)]
pub struct SceneFile {
    pub state: HashMap<String, Vec<f32>>,
    pub materials: Vec<RtfxOverride>,
    pub elements: Vec<(String, String)>,
    pub cameras: Vec<Camera>,
}

pub fn parse_scene(text: &str) -> SceneFile {
    let mut sf = SceneFile::default();
    let mut cur: Option<RtfxOverride> = None;
    let mut in_scene_attr = false;
    for t in tags(text) {
        match (t.name.as_str(), t.close) {
            ("RTFx", false) => {
                let name = t.get("name").unwrap_or("").to_string();
                if name == "RTFxSceneAttribute" {
                    in_scene_attr = true;
                } else {
                    cur = Some(RtfxOverride {
                        name,
                        program: t.get("override").map(str::to_string),
                        params: Vec::new(),
                    });
                }
                if t.empty {
                    if let Some(c) = cur.take() {
                        sf.materials.push(c);
                    }
                    in_scene_attr = false;
                }
            }
            ("RTFx", true) => {
                if let Some(c) = cur.take() {
                    sf.materials.push(c);
                }
                in_scene_attr = false;
            }
            ("parameter", false) => {
                let (n, v) = (
                    t.get("name").unwrap_or("").to_string(),
                    floats(t.get("value").unwrap_or("")),
                );
                if in_scene_attr {
                    sf.state.insert(n, v);
                } else if let Some(c) = cur.as_mut() {
                    c.params.push((n, v));
                }
            }
            ("element", false) => sf.elements.push((
                t.get("name").unwrap_or("").into(),
                t.get("value").unwrap_or("").into(),
            )),
            ("camera", false) => {
                let a3 = |k: &str| -> [f32; 3] {
                    let v: Vec<f32> = t
                        .get(k)
                        .map(|v| {
                            v.split(|c: char| c.is_whitespace() || c == ',')
                                .filter_map(|x| x.parse().ok())
                                .collect()
                        })
                        .unwrap_or_default();
                    [
                        v.first().copied().unwrap_or(0.0),
                        v.get(1).copied().unwrap_or(0.0),
                        v.get(2).copied().unwrap_or(0.0),
                    ]
                };
                let f1 = |k: &str| t.get(k).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0);
                sf.cameras.push(Camera {
                    direction: a3("direction"),
                    position: a3("position"),
                    up: a3("up"),
                    focus_dist: f1("focusdist"),
                    target_dist: f1("targetdist"),
                    fov: f1("fov"),
                    focal_length: f1("focalLength"),
                    f_number: f1("fNumber"),
                });
            }
            _ => {}
        }
    }
    sf
}

/// `<model name filename thumbnail><style name filename/>...</model>` (vehicle and
/// environment lists).
#[derive(Debug, Clone, Default)]
pub struct ModelList {
    pub name: String,
    pub filename: String,
    pub thumbnail: String,
    pub styles: Vec<(String, String)>,
}

pub fn parse_model_list(text: &str) -> ModelList {
    let mut m = ModelList::default();
    for t in tags(text) {
        match t.name.as_str() {
            "model" if !t.close => {
                m.name = t.get("name").unwrap_or("").into();
                m.filename = t.get("filename").unwrap_or("").into();
                m.thumbnail = t.get("thumbnail").unwrap_or("").into();
            }
            "style" => m.styles.push((
                t.get("name").unwrap_or("").into(),
                t.get("filename").unwrap_or("").into(),
            )),
            _ => {}
        }
    }
    m
}

/// Default parameter words of a translated program (its PTX global initializers).
pub fn program_defaults(m: &ptx::Module) -> HashMap<String, Vec<u32>> {
    let mut out = HashMap::new();
    for g in &m.globals {
        if g.space != "global" || ptx::slot(ptx::MAT, &g.name).is_none() {
            continue;
        }
        let words = g.size.div_ceil(4).max(1);
        let mut v = vec![0u32; words];
        if let Some(b) = &g.init {
            for (k, c) in b.chunks(4).enumerate().take(words) {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                v[k] = u32::from_le_bytes(w);
            }
        }
        out.insert(g.name.clone(), v);
    }
    // Textures declared by the program.
    for g in &m.globals {
        if g.space == "tex" && ptx::slot(ptx::MAT, &g.name).is_some() {
            out.insert(g.name.clone(), vec![0xffff_ffff]);
        }
    }
    out
}

pub fn program_id(name: &str) -> usize {
    crate::shader::PROGRAMS
        .iter()
        .position(|p| *p == name)
        .unwrap_or(0)
}

/// Final material: program and its parameter block.
#[derive(Debug, Clone)]
pub struct Material {
    pub name: String,
    pub program: usize,
    pub params: HashMap<String, Vec<u32>>,
}

impl Material {
    /// 0x42add0 / 0x42a9b0: the RTFx program is chosen by the annotation ("override NAME",
    /// otherwise "default" = rtd_uber); parameters the new program shares keep their SBF values,
    /// new ones take the program defaults, texture parameters are always kept.
    pub fn from_sbf(
        m: &sbf::Material,
        defaults: &[HashMap<String, Vec<u32>>],
        tex_base: u32,
        program: Option<usize>,
    ) -> Material {
        let mut toks = m.annotation.split_whitespace();
        let program = program.unwrap_or(match (toks.next(), toks.next()) {
            (Some("override"), Some(p)) => program_id(p),
            _ => 0,
        });
        let mut mat = Material {
            name: m.rtfx_name.clone(),
            program,
            params: HashMap::new(),
        };
        mat.set_program(program, defaults);
        for p in &m.params {
            let v: Vec<u32> = match &p.value {
                sbf::Value::Floats(f) => f.iter().map(|x| x.to_bits()).collect(),
                sbf::Value::Uints(u) => u.clone(),
                sbf::Value::Texture(t) => {
                    vec![t.map(|t| t as u32 + tex_base).unwrap_or(0xffff_ffff)]
                }
            };
            let is_tex = matches!(p.value, sbf::Value::Texture(_));
            if is_tex || mat.params.contains_key(&p.name) {
                mat.params.insert(p.name.clone(), v);
            }
        }
        mat
    }

    pub fn set_program(&mut self, program: usize, defaults: &[HashMap<String, Vec<u32>>]) {
        self.program = program;
        let d = &defaults[program];
        self.params
            .retain(|k, _| d.contains_key(k) || k.ends_with("Texture"));
        for (k, v) in d {
            self.params.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }

    pub fn apply(&mut self, o: &RtfxOverride, defaults: &[HashMap<String, Vec<u32>>]) {
        if let Some(p) = &o.program {
            let id = program_id(p);
            if id != self.program {
                self.set_program(id, defaults);
            }
        }
        for (k, v) in &o.params {
            if let Some(slot) = self.params.get_mut(k) {
                let is_int = matches!(k.as_str(), "componentState") || k.ends_with("TexCoordID");
                for (i, x) in v.iter().enumerate().take(slot.len()) {
                    slot[i] = if is_int { *x as u32 } else { x.to_bits() };
                }
            }
        }
    }

    pub fn words(&self) -> [u32; ptx::MAT_STRIDE] {
        let mut w = [0u32; ptx::MAT_STRIDE];
        for (name, words) in ptx::MAT {
            let o = ptx::slot(ptx::MAT, name).unwrap();
            if *name == "__program" {
                w[o] = self.program as u32;
                continue;
            }
            let v = self.params.get(*name);
            for k in 0..*words {
                w[o + k] =
                    v.and_then(|v| v.get(k).copied())
                        .unwrap_or(if name.ends_with("Texture") {
                            0xffff_ffff
                        } else {
                            0
                        });
            }
        }
        w
    }

    pub fn get_f(&self, k: &str) -> Vec<f32> {
        self.params
            .get(k)
            .map(|v| v.iter().map(|x| f32::from_bits(*x)).collect())
            .unwrap_or_default()
    }
}

/// Preetham sun/sky (Sky, 0x4333a0) in f32 like the original x87 code with float stores.
#[derive(Debug, Clone, Copy)]
pub struct Sky {
    pub phi: f32,
    pub theta: f32,
    pub turbidity: f32,
    pub c: [[f32; 3]; 5],
    pub inv_divisor_yxy: [f32; 3],
}

impl Sky {
    pub fn new(phi: f32, theta: f32, turbidity: f32) -> Sky {
        let t = turbidity;
        let c = [
            [
                t * 0.1787 - 1.463,
                t * -0.0193 - 0.2592,
                t * -0.0167 - 0.2608,
            ],
            [0.4275 - t * 0.3554, 0.0008 - t * 0.0665, 0.0092 - t * 0.095],
            [
                5.3251 - t * 0.0227,
                0.2125 - t * 0.0004,
                0.2102 - t * 0.0079,
            ],
            [
                t * 0.1206 - 2.5771,
                t * -0.0641 - 0.8989,
                t * -0.0441 - 1.6537,
            ],
            [0.3703 - t * 0.067, 0.0452 - t * 0.0033, 0.0529 - t * 0.0109],
        ];
        let th = theta;
        let (th2, th3) = (th * th, th * th * th);
        let pi = std::f32::consts::PI;
        let xi = (4.0 / 9.0 - t / 120.0) * (pi - 2.0 * th);
        let cos_t = th.cos();
        // divisor = (1 + c0*exp(c1)) * (1 + c2*exp(c3*theta_s) + c4*cos^2(theta_s))
        let div = |k: usize| {
            (1.0 + c[0][k] * c[1][k].exp())
                * (1.0 + c[2][k] * (c[3][k] * th).exp() + c[4][k] * cos_t * cos_t)
        };
        let zy = ((t * 4.0453 - 4.971) * xi.tan() - t * 0.2155 + 2.4192) * 1000.0;
        let zx = th * 0.06052
            + (th3 * 0.11693 - th2 * 0.21196)
            + 0.25886
            + (th * 0.00209 + (th3 * 0.00166 - th2 * 0.00375)) * t * t
            + (((th2 * 0.06377 - th3 * 0.02903) - th * 0.03202) + 0.00394) * t;
        let zz = th * 0.0667
            + (th3 * 0.15346 - th2 * 0.26756)
            + 0.26688
            + (((th2 * 0.0897 - th3 * 0.04214) - th * 0.04153) + 0.00516) * t
            + (th * 0.00317 + (th3 * 0.00275 - th2 * 0.0061)) * t * t;
        Sky {
            phi,
            theta,
            turbidity,
            c,
            inv_divisor_yxy: [zy / div(0), zx / div(1), zz / div(2)],
        }
    }

    /// Sky::sunDirection as written by 0x419590.
    pub fn sun_direction(&self) -> [f32; 3] {
        [
            self.theta.sin() * self.phi.sin(),
            self.theta.cos(),
            self.theta.sin() * self.phi.cos(),
        ]
    }

    /// 0x4339c0: spectral sun radiance (0x433120) integrated against the CIE table. The
    /// unrolled loop pairs X with the next wavelength's samples; kept as in the original.
    pub fn sun_color(&self) -> [f32; 3] {
        let mut spec = [0f32; 39];
        for (i, s) in SUN_TABLE.iter().enumerate() {
            let r = sun_radiance(self.theta, s[0], self.turbidity, s[2], s[3]);
            let amp = ((s[1] as f64 * 10000.0) / 1000.0) as f32;
            spec[i] = r * amp;
        }
        let (mut x, mut y, mut z) = (0f32, 0f32, 0f32);
        // CIE rows: [lambda, x, y, z] for 380..760 nm; row 38 is past the table end
        // (reads the next constant, 10000.0 as two floats).
        let cie = |r: usize, k: usize| -> f32 {
            if r < CIE_TABLE.len() {
                CIE_TABLE[r][k]
            } else {
                [0.0, 6.110_351_6, 0.38, 1655.9][k]
            }
        };
        for k in 0..19 {
            let (a, b) = (1 + 2 * k, 2 + 2 * k);
            x = ((cie(b, 1) * spec[b]) as f64 * 10.0) as f32 + x;
            x = ((cie(a, 1) * spec[a]) as f64 * 10.0) as f32 + x;
            y = ((cie(2 * k, 2) * spec[2 * k]) as f64 * 10.0) as f32 + y;
            y = ((cie(a, 2) * spec[a]) as f64 * 10.0) as f32 + y;
            z = ((cie(2 * k, 3) * spec[2 * k]) as f64 * 10.0) as f32 + z;
            z = ((cie(a, 3) * spec[a]) as f64 * 10.0) as f32 + z;
        }
        let (x, y, z) = (x * 683.0, y * 683.0, z * 683.0);
        let r = ((x * 3.241 + 0.0) - y * 1.5374) - z * 0.4986;
        let g = z * 0.0416 + y * 1.876 + (0.0 - x * 0.9692);
        let b = z * 1.057 + ((x * 0.0556 + 0.0) - y * 0.204);
        [r / 1000.0, g / 1000.0, b / 1000.0]
    }
}

/// 0x433120: sun radiance attenuation at one wavelength (micrometres).
fn sun_radiance(theta: f32, lambda: f32, turbidity: f32, k_o: f32, k_wa: f32) -> f32 {
    let deg = theta * 57.295_78;
    let p = (93.885_f32 - deg).powf(-1.253);
    let m = 1.0 / (theta.cos() + (p as f64 * 0.15) as f32);
    let tau_r = (lambda.powf(-4.08) * (m * -0.008735)).exp();
    let beta = turbidity * 0.04608 - 0.04586;
    let tau_a = (-beta * m * lambda.powf(-1.3)).exp();
    let tau_o = if k_o > 0.0 {
        (-k_o * 0.35 * m).exp()
    } else {
        1.0
    };
    let tau_wa = if k_wa > 0.0 {
        let a = -0.2385 * k_wa as f64 * 2.0 * m as f64;
        let d = ((20.07 * k_wa as f64 * 2.0 * m as f64 + 1.0) as f32).powf(0.45);
        ((a / d as f64) as f32).exp()
    } else {
        1.0
    };
    tau_a * tau_r * tau_o * tau_wa
}

/// DesignGarage.exe 0x471038: {lambda um, solar amplitude, k_o, k_wa} (-1 = none).
pub const SUN_TABLE: [[f32; 4]; 38] = [
    [0.38, 1655.9, -1.0, -1.0],
    [0.39, 1623.37, -1.0, -1.0],
    [0.40, 2112.75, -1.0, -1.0],
    [0.41, 2588.82, -1.0, -1.0],
    [0.42, 2582.91, -1.0, -1.0],
    [0.43, 2423.23, -1.0, -1.0],
    [0.44, 2676.05, -1.0, -1.0],
    [0.45, 2965.83, 0.003, -1.0],
    [0.46, 3054.54, 0.006, -1.0],
    [0.47, 3005.75, 0.009, -1.0],
    [0.48, 3066.37, 0.014, -1.0],
    [0.49, 2883.04, 0.021, -1.0],
    [0.50, 2871.21, 0.03, -1.0],
    [0.51, 2782.5, 0.04, -1.0],
    [0.52, 2710.06, 0.048, -1.0],
    [0.53, 2723.36, 0.063, -1.0],
    [0.54, 2636.13, 0.075, -1.0],
    [0.55, 2550.38, 0.085, -1.0],
    [0.56, 2506.02, 0.103, -1.0],
    [0.57, 2531.16, 0.12, -1.0],
    [0.58, 2535.59, 0.12, -1.0],
    [0.59, 2513.42, 0.115, -1.0],
    [0.60, 2463.15, 0.125, -1.0],
    [0.61, 2417.32, 0.12, -1.0],
    [0.62, 2368.53, 0.105, -1.0],
    [0.63, 2321.21, 0.09, -1.0],
    [0.64, 2282.77, 0.079, -1.0],
    [0.65, 2233.98, 0.067, -1.0],
    [0.66, 2197.02, 0.057, -1.0],
    [0.67, 2152.67, 0.048, -1.0],
    [0.68, 2109.79, 0.036, -1.0],
    [0.69, 2072.83, 0.028, 0.028],
    [0.70, 2024.04, 0.023, 0.023],
    [0.71, 1987.08, 0.018, 0.018],
    [0.72, 1942.72, 0.014, 0.014],
    [0.73, 1907.24, 0.011, 0.011],
    [0.74, 1862.89, 0.01, 0.01],
    [0.75, 1825.92, 0.009, 0.009],
];

/// DesignGarage.exe 0x470dd0: {lambda nm, x, y, z}.
pub const CIE_TABLE: [[f32; 4]; 38] = [
    [380.0, 0.0002, 0.0, 0.0007],
    [390.0, 0.0024, 0.0003, 0.0105],
    [400.0, 0.0191, 0.002, 0.086],
    [410.0, 0.0847, 0.0088, 0.3894],
    [420.0, 0.2045, 0.0214, 0.9725],
    [430.0, 0.3147, 0.0387, 1.5535],
    [440.0, 0.3837, 0.0621, 1.9673],
    [450.0, 0.3707, 0.0895, 1.9948],
    [460.0, 0.3023, 0.1282, 1.7454],
    [470.0, 0.1956, 0.1852, 1.3176],
    [480.0, 0.0805, 0.2536, 0.7721],
    [490.0, 0.0162, 0.3391, 0.4153],
    [500.0, 0.0038, 0.4608, 0.2185],
    [510.0, 0.0375, 0.6067, 0.112],
    [520.0, 0.1177, 0.7618, 0.0607],
    [530.0, 0.2365, 0.8752, 0.0305],
    [540.0, 0.3768, 0.962, 0.0137],
    [550.0, 0.5298, 0.9918, 0.004],
    [560.0, 0.7052, 0.9973, 0.0],
    [570.0, 0.8787, 0.9556, 0.0],
    [580.0, 1.0142, 0.8689, 0.0],
    [590.0, 1.1185, 0.7774, 0.0],
    [600.0, 1.124, 0.6583, 0.0],
    [610.0, 1.0305, 0.528, 0.0],
    [620.0, 0.8563, 0.3981, 0.0],
    [630.0, 0.6475, 0.2835, 0.0],
    [640.0, 0.4316, 0.1798, 0.0],
    [650.0, 0.2683, 0.1076, 0.0],
    [660.0, 0.1526, 0.0603, 0.0],
    [670.0, 0.0813, 0.0318, 0.0],
    [680.0, 0.0409, 0.0159, 0.0],
    [690.0, 0.0199, 0.0077, 0.0],
    [700.0, 0.0096, 0.0037, 0.0],
    [710.0, 0.0046, 0.0018, 0.0],
    [720.0, 0.0022, 0.0008, 0.0],
    [730.0, 0.001, 0.0004, 0.0],
    [740.0, 0.0005, 0.0002, 0.0],
    [750.0, 0.0003, 0.0001, 0.0],
];

/// DOFCamera (0x407e00): focal length (default 4), f-number (default 48), focus distance.
#[derive(Debug, Clone, Copy)]
pub struct Lens {
    pub focal_length: f32,
    pub f_number: f32,
    pub focus: f32,
}

impl Lens {
    /// 0x407fc0: sensor distance from the thin lens equation (focus clamped to >= 2f).
    pub fn sensor_distance(&self) -> f32 {
        let f = self.focal_length;
        let d = if f + f <= self.focus {
            self.focus
        } else {
            f + f
        };
        1.0 / (1.0 / f - 1.0 / d)
    }
    /// Vertical field of view for an aspect ratio (width / height); the sensor is 3.5 wide.
    pub fn fov(&self, aspect: f32) -> f32 {
        2.0 * ((1.75 / aspect) / self.sensor_distance()).atan()
    }
    /// 0x407d70.
    pub fn lens_radius(&self) -> f32 {
        if self.f_number > 64.0 {
            return 0.0;
        }
        let t = (self.f_number - 0.95) / 64.05;
        let x = t * t * 64.05 + 0.95;
        self.focal_length / (x + x)
    }
}
