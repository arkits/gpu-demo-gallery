//! A Design Garage session: environment, vehicle, style, cameras, lighting and post settings,
//! loaded from .sf / .mf files like the original (Default.sf at start).

use std::collections::HashMap;
use std::rc::Rc;

use crate::Error;
use crate::content::Files;
use crate::model::GpuModel;
use crate::render::{Context, PostParams};
use crate::scene::{self, Camera, Lens, Material, SceneFile, Sky};
use crate::shader::Sources;

pub fn models_path(v: &str) -> String {
    v.replace("$models$", "res/models")
}

pub struct Element {
    /// Path of the .mf that selected this element.
    pub mf: String,
    pub sbf: String,
    pub model: Rc<GpuModel>,
    pub materials: Vec<Material>,
}

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: glam::Vec3,
    pub dir: glam::Vec3,
    pub up: glam::Vec3,
    pub target_dist: f32,
    pub lens: Lens,
}

impl View {
    pub fn from_camera(c: &Camera) -> View {
        View {
            eye: c.position.into(),
            dir: glam::Vec3::from(c.direction).normalize(),
            up: glam::Vec3::from(c.up).normalize(),
            target_dist: c.target_dist,
            lens: Lens {
                focal_length: c.focal_length,
                f_number: c.f_number,
                focus: c.focus_dist,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Lighting {
    pub sun_phi: f32,
    pub sun_theta: f32,
    pub turbidity: f32,
    pub overcast: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Tone {
    pub exposure: f32,
    pub bloom: f32,
    pub vignetting: f32,
    pub gamma: f32,
}

pub struct Session {
    pub defaults: Vec<HashMap<String, Vec<u32>>>,
    pub env: Option<Element>,
    pub vehicle: Option<Element>,
    pub cameras: Vec<View>,
    pub view: View,
    pub lighting: Lighting,
    pub tone: Tone,
    /// Material edits of the loaded scene (RTFx entries of the .sf).
    pub edits: Vec<scene::RtfxOverride>,
}

fn state1(sf: &SceneFile, k: &str, d: f32) -> f32 {
    sf.state
        .get(k)
        .and_then(|v| v.first().copied())
        .unwrap_or(d)
}

impl Session {
    pub fn new(src: &Sources) -> Session {
        let defaults = src.materials.iter().map(scene::program_defaults).collect();
        let cam = Camera {
            direction: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            focus_dist: 1.0,
            target_dist: 1.0,
            fov: 0.785398,
            focal_length: 4.0,
            f_number: 32.0,
            ..Default::default()
        };
        Session {
            defaults,
            env: None,
            vehicle: None,
            cameras: Vec::new(),
            view: View::from_camera(&cam),
            lighting: Lighting {
                sun_phi: 0.0,
                sun_theta: 0.0,
                turbidity: 2.0,
                overcast: 0.0,
            },
            tone: Tone {
                exposure: 2.2,
                bloom: 0.07,
                vignetting: 0.3,
                gamma: 2.2,
            },
            edits: Vec::new(),
        }
    }

    /// Load an element .mf (environment or vehicle) and its .sbf.
    pub fn load_element(
        &self,
        files: &dyn Files,
        mf: &str,
        cache: &mut dyn FnMut(&str) -> Result<Rc<GpuModel>, Error>,
    ) -> Result<Element, Error> {
        let text = String::from_utf8_lossy(&files.read(mf)?).into_owned();
        let sf = scene::parse_scene(&text);
        let sbf = sf
            .elements
            .iter()
            .find(|(n, _)| n == "modelfile")
            .map(|(_, v)| models_path(v))
            .ok_or_else(|| format!("{mf} names no model file"))?;
        let model = cache(&sbf)?;
        let mut el = Element {
            mf: mf.to_string(),
            sbf,
            model,
            materials: Vec::new(),
        };
        self.restyle(&mut el, &sf);
        Ok(el)
    }

    /// Materials from the SBF, then the style's RTFx entries (Load Style, 0x42add0).
    pub fn restyle(&self, el: &mut Element, style: &SceneFile) {
        // The style's `override` sets the RTFx annotation before the program swap, so SBF
        // parameters shared with the final program survive.
        el.materials = el
            .model
            .materials
            .iter()
            .map(|m| {
                let p = style
                    .materials
                    .iter()
                    .rev()
                    .chain(self.edits.iter().rev())
                    .find(|o| o.name == m.rtfx_name)
                    .and_then(|o| o.program.as_deref())
                    .map(scene::program_id);
                Material::from_sbf(m, &self.defaults, 0, p)
            })
            .collect();
        for o in &style.materials {
            for m in el.materials.iter_mut().filter(|m| m.name == o.name) {
                m.apply(o, &self.defaults);
            }
        }
    }

    /// Apply the RTFxSceneAttribute and cameras of a scene file (cameras[0] becomes the view).
    pub fn apply_scene_state(&mut self, sf: &SceneFile) {
        self.lighting = Lighting {
            sun_phi: state1(sf, "sunPhi", self.lighting.sun_phi),
            sun_theta: state1(sf, "sunTheta", self.lighting.sun_theta),
            turbidity: state1(sf, "turbidity", self.lighting.turbidity),
            overcast: state1(sf, "overcast", self.lighting.overcast),
        };
        self.tone = Tone {
            exposure: state1(sf, "exposure", self.tone.exposure),
            bloom: state1(sf, "BloomFrac", self.tone.bloom),
            vignetting: state1(sf, "vignetting", self.tone.vignetting),
            gamma: state1(sf, "gamma", self.tone.gamma),
        };
        if !sf.cameras.is_empty() {
            self.cameras = sf.cameras.iter().map(View::from_camera).collect();
            self.view = self.cameras[0];
        }
    }

    pub fn load_scene(
        &mut self,
        files: &dyn Files,
        sf_path: &str,
        cache: &mut dyn FnMut(&str) -> Result<Rc<GpuModel>, Error>,
    ) -> Result<(), Error> {
        let sf = scene::parse_scene(&String::from_utf8_lossy(&files.read(sf_path)?));
        let get = |n: &str| {
            sf.elements
                .iter()
                .find(|(k, _)| k == n)
                .map(|(_, v)| models_path(v))
        };
        self.edits = sf.materials.clone();
        if let Some(env) = get("environment") {
            self.env = Some(self.load_element(files, &env, cache)?);
        }
        if let Some(v) = get("vehicle") {
            self.vehicle = Some(self.load_element(files, &v, cache)?);
        }
        self.apply_edits();
        self.apply_scene_state(&sf);
        Ok(())
    }

    pub fn apply_edits(&mut self) {
        let edits = self.edits.clone();
        for el in [self.env.as_mut(), self.vehicle.as_mut()]
            .into_iter()
            .flatten()
        {
            for o in &edits {
                for m in el.materials.iter_mut().filter(|m| m.name == o.name) {
                    m.apply(o, &self.defaults);
                }
            }
        }
    }

    /// Material words for the GPU: environment materials, then vehicle materials with their
    /// texture indices moved past the environment's textures.
    pub fn material_words(&self) -> Vec<u32> {
        let mut out = Vec::new();
        let tex_base = self
            .env
            .as_ref()
            .map(|e| e.model.textures.len() as u32)
            .unwrap_or(0);
        for (el, base) in [(self.env.as_ref(), 0u32), (self.vehicle.as_ref(), tex_base)] {
            let Some(el) = el else { continue };
            for m in &el.materials {
                let mut w = m.words();
                for name in [
                    "diffuseTexture",
                    "specularTexture",
                    "bumpTexture",
                    "transparentTexture",
                ] {
                    let o = crate::ptx::slot(crate::ptx::MAT, name).unwrap();
                    if w[o] != 0xffff_ffff {
                        w[o] += base;
                    }
                }
                out.extend(w);
            }
        }
        if out.is_empty() {
            out.resize(crate::ptx::MAT_STRIDE, 0);
        }
        out
    }

    pub fn context(&self, aspect: f32, scene_radius: f32) -> Context {
        let mut c = Context::default();
        let v = &self.view;
        let right = v.dir.cross(v.up).normalize();
        let up = right.cross(v.dir).normalize();
        c.set_f("eye", &v.eye.to_array());
        c.set_f("U", &right.to_array());
        c.set_f("V", &up.to_array());
        c.set_f("W", &v.dir.to_array());
        c.set_f("camFocalDistance", &[v.lens.focus]);
        c.set_f("camLensRadius", &[v.lens.lens_radius()]);
        c.set_f("camSensorDistance", &[v.lens.sensor_distance()]);
        let _ = aspect;
        let sky = Sky::new(
            self.lighting.sun_phi,
            self.lighting.sun_theta,
            self.lighting.turbidity,
        );
        c.set_f("sunDirection", &sky.sun_direction());
        c.set_f("sunColor", &sky.sun_color());
        c.set_f("inv_divisor_Yxy", &sky.inv_divisor_yxy);
        for (k, name) in ["c0", "c1", "c2", "c3", "c4"].iter().enumerate() {
            c.set_f(name, &sky.c[k]);
        }
        c.set_f("overcast", &[self.lighting.overcast]);
        // RTTraverser: sceneEpsilon = 16 * FLT_EPSILON * bounding sphere radius; DesignGarage sets
        // both depths to 5 every frame (0x41bd60).
        c.set_f("sceneEpsilon", &[16.0 * 1.192_092_9e-7 * scene_radius]);
        c.set_u("maxReflectionDepth", 5);
        c.set_u("maxRefractionDepth", 5);
        c.set_u("stereoIndicator", 0);
        c
    }

    pub fn post(&self) -> PostParams {
        PostParams {
            exposure: 10f32.powf(self.tone.exposure - 2.2),
            bloom: self.tone.bloom,
            vignetting: self.tone.vignetting,
            inv_gamma: 1.0 / self.tone.gamma,
            tonemap: 1,
            ..Default::default()
        }
    }
}
