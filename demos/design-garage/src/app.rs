//! The Design Garage player shared by the native and web front ends: what the `rtd` object of
//! the original QML UI does (scene/vehicle/environment/style selection, camera presets, lens,
//! post processing, sun and atmosphere, Get Material / Set Focus / Set Pivot, HQ) and the frame
//! scheduling of 0x41bd60 (Whitted while navigating or with HQ off, path tracing at rest).

use std::collections::HashMap;
use std::rc::Rc;

use glam::Vec3;

use crate::Error;
use crate::camera::{Drag, Manipulator};
use crate::content::Files;
use crate::model::GpuModel;
use crate::render::{Entry, Tracer};
use crate::scene::{self, Lens};
use crate::session::{self, Session, View};

#[derive(Clone, Debug)]
pub struct SceneItem {
    pub name: String,
    pub path: String,
    pub thumbnail: String,
}

#[derive(Clone, Debug)]
pub struct Style {
    pub name: String,
    pub mf: String,
    pub thumbnail: String,
}

#[derive(Clone, Debug)]
pub struct ModelItem {
    pub name: String,
    pub dir: String,
    pub mf: String,
    pub thumbnail: String,
    pub styles: Vec<Style>,
}

#[derive(Default, Debug)]
pub struct Catalog {
    pub scenes: Vec<SceneItem>,
    pub vehicles: Vec<ModelItem>,
    pub environments: Vec<ModelItem>,
}

/// User files over the content files.
struct Layered<'a> {
    user: &'a crate::content::Memory,
    base: &'a dyn Files,
}

impl Files for Layered<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>, Error> {
        self.user.read(path).or_else(|_| self.base.read(path))
    }
    fn list(&self, dir: &str) -> Vec<String> {
        self.base.list(dir)
    }
    fn paths(&self) -> Vec<String> {
        self.base.paths()
    }
}

fn dir_of(p: &str) -> &str {
    p.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

impl Catalog {
    pub fn scan(files: &dyn Files) -> Catalog {
        let mut c = Catalog::default();
        for p in files.list("") {
            if let Some(name) = p.strip_suffix(".sf") {
                if !p.contains('/') {
                    c.scenes.push(SceneItem {
                        name: name.to_string(),
                        path: p.clone(),
                        thumbnail: format!("{name}.png"),
                    });
                }
            }
        }
        // Scene list order: Default first, then by name (QDir sorting).
        c.scenes.sort_by(|a, b| {
            (a.name != "Default", natural(&a.name)).cmp(&(b.name != "Default", natural(&b.name)))
        });
        for (kind, out) in [
            ("vehicles", &mut c.vehicles),
            ("environments", &mut c.environments),
        ] {
            let mut xmls: Vec<String> = files
                .paths()
                .into_iter()
                .filter(|p| p.starts_with(&format!("res/models/{kind}/")) && p.ends_with(".xml"))
                .collect();
            xmls.sort_by_key(|p| natural(p));
            for x in xmls {
                let Ok(b) = files.read(&x) else { continue };
                let m = scene::parse_model_list(&String::from_utf8_lossy(&b));
                if m.filename.is_empty() {
                    continue;
                }
                let d = dir_of(&x).to_string();
                let styles = m
                    .styles
                    .iter()
                    .map(|(n, f)| Style {
                        name: n.clone(),
                        mf: format!("{d}/{f}"),
                        thumbnail: format!("{d}/{}", f.replace(".mf", ".png")),
                    })
                    .collect();
                out.push(ModelItem {
                    name: m.name,
                    mf: format!("{d}/{}", m.filename),
                    thumbnail: format!("{d}/{}", m.thumbnail),
                    dir: d,
                    styles,
                });
            }
        }
        c
    }
}

fn natural(s: &str) -> (String, u32) {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    (
        s.chars()
            .filter(|c| !c.is_ascii_digit())
            .collect::<String>()
            .to_ascii_lowercase(),
        digits.parse().unwrap_or(0),
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    None,
    Material,
    Focus,
    Pivot,
}

pub type Loader = Box<dyn FnMut(&dyn Files, &str) -> Result<Rc<GpuModel>, Error>>;

pub struct App {
    pub tracer: Tracer,
    pub session: Session,
    pub files: Box<dyn Files>,
    user: crate::content::Memory,
    loader: Loader,
    cache: HashMap<String, Rc<GpuModel>>,
    pub catalog: Catalog,
    manip: Manipulator,
    wheel_until: f64,
    pub hq: bool,
    pub rendering: bool,
    pub scale: f32,
    pub iteration: u32,
    pub entry: Entry,
    restart: bool,
    scene_dirty: bool,
    materials_dirty: bool,
    pub pick: Pick,
    /// (element 0 env / 1 vehicle, material index) chosen with Get Material.
    pub selected: Option<(usize, usize)>,
    pub scene_index: Option<usize>,
    pub cycle: bool,
    cycle_at: f64,
    cycle_cam: usize,
    pub started: f64,
    pub now: f64,
}

impl App {
    pub fn new(tracer: Tracer, session: Session, files: Box<dyn Files>, loader: Loader) -> App {
        let catalog = Catalog::scan(files.as_ref());
        App {
            tracer,
            session,
            files,
            user: crate::content::Memory::default(),
            loader,
            cache: HashMap::new(),
            catalog,
            manip: Manipulator::default(),
            wheel_until: 0.0,
            hq: true,
            rendering: true,
            scale: 1.0,
            iteration: 0,
            entry: Entry::Whitted,
            restart: true,
            scene_dirty: true,
            materials_dirty: true,
            pick: Pick::None,
            selected: None,
            scene_index: None,
            cycle: false,
            cycle_at: 0.0,
            cycle_cam: 0,
            started: 0.0,
            now: 0.0,
        }
    }

    fn model(&mut self, path: &str) -> Result<Rc<GpuModel>, Error> {
        let key = crate::content::norm(path);
        if let Some(m) = self.cache.get(&key) {
            return Ok(m.clone());
        }
        let m = (self.loader)(self.files.as_ref(), path)?;
        // Keep at most a handful of models alive (each can be hundreds of MB).
        if self.cache.len() >= 4 {
            let keep: Vec<String> = [self.session.env.as_ref(), self.session.vehicle.as_ref()]
                .into_iter()
                .flatten()
                .map(|e| crate::content::norm(&e.sbf))
                .collect();
            self.cache.retain(|k, _| keep.contains(k));
        }
        self.cache.insert(key, m.clone());
        Ok(m)
    }

    /// Model files a scene / element needs (the web front end fetches them first).
    pub fn models_of_scene(&self, sf: &str) -> Vec<String> {
        let Ok(b) = self.layered().read(sf) else {
            return Vec::new();
        };
        let s = scene::parse_scene(&String::from_utf8_lossy(&b));
        s.elements
            .iter()
            .filter(|(n, _)| n == "environment" || n == "vehicle")
            .flat_map(|(_, v)| self.models_of_element(&session::models_path(v)))
            .collect()
    }

    pub fn models_of_element(&self, mf: &str) -> Vec<String> {
        let Ok(b) = self.layered().read(mf) else {
            return Vec::new();
        };
        let s = scene::parse_scene(&String::from_utf8_lossy(&b));
        s.elements
            .iter()
            .filter(|(n, _)| n == "modelfile")
            .map(|(_, v)| session::models_path(v))
            .collect()
    }

    pub fn is_cached(&self, path: &str) -> bool {
        self.cache.contains_key(&crate::content::norm(path))
    }

    pub fn insert_model(&mut self, path: &str, m: GpuModel) {
        self.cache.insert(crate::content::norm(path), Rc::new(m));
    }

    pub fn load_scene(&mut self, index: usize) -> Result<(), Error> {
        let item = self
            .catalog
            .scenes
            .get(index)
            .ok_or("no such scene")?
            .clone();
        self.load_scene_path(&item.path)?;
        self.scene_index = Some(index);
        Ok(())
    }

    /// Load a scene file by path (Load Scene of a user file goes through `Memory`).
    pub fn load_scene_path(&mut self, path: &str) -> Result<(), Error> {
        let item = SceneItem {
            name: String::new(),
            path: path.to_string(),
            thumbnail: String::new(),
        };
        let mut models: HashMap<String, Rc<GpuModel>> = HashMap::new();
        for p in self.models_of_scene(&item.path) {
            models.insert(crate::content::norm(&p), self.model(&p)?);
        }
        let files = std::mem::replace(&mut self.files, Box::new(crate::content::Memory::default()));
        let user = std::mem::take(&mut self.user);
        let layered = Layered {
            user: &user,
            base: files.as_ref(),
        };
        let r = self.session.load_scene(&layered, &item.path, &mut |p| {
            models
                .get(&crate::content::norm(p))
                .cloned()
                .ok_or_else(|| format!("model {p} not loaded").into())
        });
        self.files = files;
        self.user = user;
        r?;
        self.scene_index = None;
        self.selected = None;
        self.cycle_cam = 0;
        self.scene_dirty = true;
        self.restart = true;
        Ok(())
    }

    fn load_element(&mut self, mf: &str) -> Result<session::Element, Error> {
        let mut models: HashMap<String, Rc<GpuModel>> = HashMap::new();
        for p in self.models_of_element(mf) {
            models.insert(crate::content::norm(&p), self.model(&p)?);
        }
        self.session
            .load_element(self.files.as_ref(), mf, &mut |p| {
                models
                    .get(&crate::content::norm(p))
                    .cloned()
                    .ok_or_else(|| format!("model {p} not loaded").into())
            })
    }

    pub fn set_vehicle(&mut self, index: usize) -> Result<(), Error> {
        let mf = self
            .catalog
            .vehicles
            .get(index)
            .ok_or("no such vehicle")?
            .mf
            .clone();
        let el = self.load_element(&mf)?;
        self.session.vehicle = Some(el);
        self.after_element_change();
        Ok(())
    }

    pub fn set_environment(&mut self, index: usize) -> Result<(), Error> {
        let mf = self
            .catalog
            .environments
            .get(index)
            .ok_or("no such environment")?
            .mf
            .clone();
        let el = self.load_element(&mf)?;
        self.session.env = Some(el);
        self.after_element_change();
        Ok(())
    }

    fn after_element_change(&mut self) {
        self.selected = None;
        self.scene_dirty = true;
        self.restart = true;
    }

    /// rtd.vehicle.setParametersFromFile: restyle the current vehicle.
    pub fn set_style(&mut self, mf: &str) -> Result<(), Error> {
        let text = String::from_utf8_lossy(&self.layered().read(mf)?).into_owned();
        let sf = scene::parse_scene(&text);
        let mut v = self.session.vehicle.take().ok_or("no vehicle")?;
        self.session.edits.clear();
        self.session.restyle(&mut v, &sf);
        v.mf = mf.to_string();
        self.session.vehicle = Some(v);
        self.materials_dirty = true;
        self.restart = true;
        Ok(())
    }

    pub fn vehicle_index(&self) -> Option<usize> {
        let v = self.session.vehicle.as_ref()?;
        let d = crate::content::norm(dir_of(&v.mf));
        self.catalog
            .vehicles
            .iter()
            .position(|m| crate::content::norm(&m.dir) == d)
    }

    pub fn environment_index(&self) -> Option<usize> {
        let v = self.session.env.as_ref()?;
        let s = crate::content::norm(&v.sbf);
        self.catalog.environments.iter().position(|m| {
            self.models_of_element(&m.mf)
                .iter()
                .any(|p| crate::content::norm(p) == s)
        })
    }

    fn layered(&self) -> Layered<'_> {
        Layered {
            user: &self.user,
            base: self.files.as_ref(),
        }
    }

    /// Files the user opened (Load Scene / Load Style of a local file).
    pub fn add_user_file(&mut self, path: &str, data: Vec<u8>) {
        self.user.insert(path, data);
    }

    pub fn restart(&mut self) {
        self.restart = true;
    }

    pub fn materials_changed(&mut self) {
        self.materials_dirty = true;
        self.restart = true;
    }

    /// 1..4: recall a preset (setCameraPosition); with Ctrl store the current view.
    pub fn camera_preset(&mut self, i: usize, store: bool) {
        self.cycle = false;
        if store {
            while self.session.cameras.len() <= i {
                self.session.cameras.push(self.session.view);
            }
            self.session.cameras[i] = self.session.view;
        } else if let Some(c) = self.session.cameras.get(i).copied() {
            self.session.view = c;
            self.restart = true;
        }
    }

    pub fn models(&self) -> Vec<&GpuModel> {
        [self.session.env.as_ref(), self.session.vehicle.as_ref()]
            .into_iter()
            .flatten()
            .map(|e| e.model.as_ref())
            .collect()
    }

    fn bounds(&self) -> (Vec3, f32) {
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for m in self.models() {
            lo = lo.min(m.lo.into());
            hi = hi.max(m.hi.into());
        }
        ((lo + hi) * 0.5, (hi - lo).length() * 0.5)
    }

    /// Zoom All (A): back away along the view until the scene's bounding sphere fits.
    pub fn zoom_all(&mut self, aspect: f32) {
        let (c, r) = self.bounds();
        let v = &mut self.session.view;
        let half = (v.lens.fov(aspect) * 0.5).min(v.lens.fov(aspect) * 0.5 * aspect.min(1.0));
        let d = r / half.sin();
        v.eye = c - v.dir * d;
        v.target_dist = d;
        self.restart = true;
    }

    /// Ray through window pixel (x, y) like the original pick (centre of the lens).
    pub fn pick_ray(&self, x: f32, y: f32, w: f32, h: f32) -> (Vec3, Vec3) {
        let v = &self.session.view;
        let s = v.lens.sensor_distance();
        let sx = (x / w - 0.5) * 3.5;
        let sy = (0.5 - y / h) * 3.5 * h / w;
        let d = (v.right() * sx + v.up * sy + v.dir * s).normalize();
        (v.eye, d)
    }

    pub fn click_pick(&mut self, x: f32, y: f32, w: f32, h: f32, mode: Pick) -> bool {
        let (o, d) = self.pick_ray(x, y, w, h);
        let models: Vec<&GpuModel> = self.models();
        let Some(hit) = crate::pick::cast(&models, o, d) else {
            return false;
        };
        match mode {
            Pick::Material => self.selected = Some((hit.element, hit.material)),
            Pick::Focus => {
                let v = &mut self.session.view;
                let f = v.lens.focal_length;
                v.lens.focus = (hit.t * d.dot(v.dir)).max(f + f);
                self.restart = true;
            }
            Pick::Pivot => {
                let v = &mut self.session.view;
                let p = o + d * hit.t;
                let up = v.up;
                v.dir = (p - v.eye).normalize();
                let right = v.dir.cross(up).normalize();
                v.up = right.cross(v.dir).normalize();
                v.target_dist = hit.t;
                self.restart = true;
            }
            Pick::None => {}
        }
        true
    }

    pub fn selected_material(&mut self) -> Option<&mut scene::Material> {
        let (e, m) = self.selected?;
        let el = if e == 0 {
            self.session.env.as_mut()?
        } else {
            self.session.vehicle.as_mut()?
        };
        el.materials.get_mut(m)
    }

    // --- input ---------------------------------------------------------------------------

    pub fn begin_drag(&mut self, drag: Drag, x: f32, y: f32) {
        self.manip.drag = Some(drag);
        self.manip.last = (x, y);
        self.cycle = false;
    }

    pub fn end_drag(&mut self) {
        self.manip.drag = None;
    }

    pub fn dragging(&self) -> bool {
        self.manip.drag.is_some()
    }

    pub fn motion(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if self.manip.motion(&mut self.session.view, x, y, w, h) {
            self.restart = true;
        }
    }

    pub fn wheel(&mut self, notches: f32, shift: bool, ctrl: bool) {
        self.manip
            .wheel(&mut self.session.view, notches, shift, ctrl);
        self.wheel_until = self.now + 250.0;
        self.cycle = false;
        self.restart = true;
    }

    /// W / S: double or halve the dolly and pan speed.
    pub fn speed(&mut self, faster: bool) {
        if faster {
            self.manip.speed *= crate::camera::SPEED_FACTOR;
        } else {
            self.manip.speed /= crate::camera::SPEED_FACTOR;
        }
    }

    pub fn set_lens(&mut self, f: impl FnOnce(&mut Lens)) {
        f(&mut self.session.view.lens);
        self.restart = true;
    }

    pub fn view(&self) -> View {
        self.session.view
    }

    pub fn navigating(&self) -> bool {
        self.manip.drag.is_some() || self.now < self.wheel_until
    }

    pub fn render_size(&self, w: u32, h: u32) -> (u32, u32) {
        (
            ((w as f32 * self.scale).round() as u32).max(1),
            ((h as f32 * self.scale).round() as u32).max(1),
        )
    }

    /// One frame: launch (when rendering is on) and present to `out`.
    pub fn frame(&mut self, now: f64, out: &wgpu::TextureView, w: u32, h: u32) {
        self.now = now;
        if self.started == 0.0 {
            self.started = now;
        }
        if self.cycle && now >= self.cycle_at && !self.session.cameras.is_empty() {
            // F2 camera cycle: advance through the scene's presets.
            self.cycle_cam = (self.cycle_cam + 1) % self.session.cameras.len().min(4).max(1);
            self.session.view = self.session.cameras[self.cycle_cam];
            self.cycle_at = now + 10_000.0;
            self.restart = true;
        }
        let want = if self.navigating() || !self.hq {
            Entry::Whitted
        } else {
            Entry::MonteCarlo
        };
        if want != self.entry {
            self.entry = want;
            self.restart = true;
        }
        if self.scene_dirty {
            if let (Some(e), Some(v)) = (&self.session.env, &self.session.vehicle) {
                self.tracer.set_scene(&e.model, &v.model);
            }
            self.scene_dirty = false;
            self.materials_dirty = true;
        }
        if self.materials_dirty {
            let words = self.session.material_words();
            self.tracer.set_materials(&words);
            self.materials_dirty = false;
        }
        if self.restart {
            self.iteration = 0;
            self.restart = false;
            self.started = now;
        }
        let (rw, rh) = self.render_size(w, h);
        let mut enc = self
            .tracer
            .device
            .create_command_encoder(&Default::default());
        if self.rendering && self.tracer.scene().is_some() {
            let radius = self.tracer.scene().map(|s| s.radius).unwrap_or(1.0);
            let ctx = self.session.context(rw as f32 / rh as f32, radius);
            self.tracer
                .launch(self.entry, &ctx, rw, rh, self.iteration, &mut enc);
            self.iteration += 1;
        }
        let post = self.session.post();
        self.tracer.present(&mut enc, self.entry, &post, out, w, h);
        self.tracer.queue.submit([enc.finish()]);
        self.tracer.submitted();
    }

    pub fn start_cycle(&mut self, on: bool) {
        self.cycle = on;
        self.cycle_at = self.now;
    }
}
