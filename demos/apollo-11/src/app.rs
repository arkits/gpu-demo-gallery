//! The demo: world, camera sequence (MatineeActor_1, played on level load)
//! and the renderer.

use glam::Vec3;

use crate::gpu::Gpu;
use crate::matinee::Matinee;
use crate::render::frame::Frame;
use crate::render::view::Camera;
use crate::scene::World;
use crate::ue::Assets;

pub struct Demo {
    pub assets: Assets,
    pub world: World,
    pub frame: Frame,
    pub matinee: Option<Matinee>,
    pub time: f32,
    pub paused: bool,
    /// (loop count, director cut) of the last frame, for camera cuts
    last_cut: Option<(u32, usize)>,
    /// output size; the view is letterboxed to the camera's aspect ratio
    pub window: (u32, u32),
}

impl Demo {
    pub fn new(assets: Assets, gpu: Gpu, size: (u32, u32), shadow_res: u32) -> Result<Demo, String> {
        let world = World::load(&assets).map_err(|e| e.0)?;
        let window = (size.0.max(1), size.1.max(1));
        let r = view_rect(window);
        let frame = Frame::new(gpu, &assets, &world, r[2], r[3], shadow_res)?;
        let matinee = world
            .objects
            .iter()
            .position(|o| o.class == "MatineeActor" && o.bool("bPlayOnLevelLoad") == Some(true))
            .and_then(|i| Matinee::load(&world, i));
        assets.drop_cache();
        Ok(Demo { assets, world, frame, matinee, time: 0.0, paused: false, window, last_cut: None })
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.window = (w.max(1), h.max(1));
        let r = view_rect(self.window);
        self.frame.resize(r[2], r[3]);
    }

    pub fn tick(&mut self, dt: f32) {
        if !self.paused {
            self.time += dt;
        }
    }

    /// Camera for the current time: the director's active camera group, its
    /// camera actor's FieldOfView (or a float track), the sequence looping.
    pub fn camera(&self) -> (Camera, f32) {
        let aspect = self.frame.targets.width as f32 / self.frame.targets.height as f32;
        // checks: APOLLO_CAM="x,y,z,pitch,yaw" (degrees)
        if let Some(v) = std::env::var("APOLLO_CAM").ok().map(|v| v.split(',').filter_map(|x| x.parse::<f32>().ok()).collect::<Vec<_>>()) {
            if v.len() == 5 {
                let rotation = crate::scene::rotator_quat([v[3], v[4], 0.0]);
                return (Camera { location: Vec3::new(v[0], v[1], v[2]), rotation, fov: 90.0, aspect, near: 1.0 }, 0.0);
            }
        }
        if let Some(m) = &self.matinee {
            let t = self.time % m.length;
            if let Some(s) = m.shot(t) {
                let fov = s.fov.unwrap_or_else(|| {
                    s.actor
                        .and_then(|a| self.world.components(a).find(|&c| self.world.objects[c].class == "CameraComponent"))
                        .and_then(|c| self.world.objects[c].f32("FieldOfView"))
                        .unwrap_or(90.0)
                });
                return (Camera { location: s.location, rotation: s.rotation, fov, aspect, near: 1.0 }, s.fade);
            }
        }
        (Camera { location: Vec3::new(-28.0, 25.0, 21.0), rotation: glam::Quat::IDENTITY, fov: 74.0, aspect, near: 1.0 }, 0.0)
    }

    pub fn render(&mut self, out: &wgpu::TextureView, format: wgpu::TextureFormat) {
        let (cam, fade) = self.camera();
        if let Some(m) = &self.matinee {
            let lp = (self.time / m.length) as u32;
            let cut = m.shot(self.time % m.length).map(|s| s.cut).unwrap_or(0);
            if self.last_cut != Some((lp, cut)) {
                self.frame.camera_cut = true;
            }
            self.last_cut = Some((lp, cut));
        }
        let t = self.time;
        let r = view_rect(self.window);
        self.frame.render(&cam, t, fade, out, format, [r[0], r[1]]);
    }
}

/// The sequence's cameras are CameraActors, whose CameraComponent keeps
/// bConstrainAspectRatio (on) and AspectRatio 1.777778 from the class
/// defaults: the view is letterboxed or pillarboxed to 16:9 (x, y, w, h).
pub fn view_rect(window: (u32, u32)) -> [u32; 4] {
    const ASPECT: f32 = 1.777_778;
    let (ww, wh) = (window.0 as f32, window.1 as f32);
    let (w, h) = if ww / wh > ASPECT { ((wh * ASPECT).round(), wh) } else { (ww, (ww / ASPECT).round()) };
    let (w, h) = (w.max(1.0) as u32, h.max(1.0) as u32);
    [(window.0 - w.min(window.0)) / 2, (window.1 - h.min(window.1)) / 2, w, h]
}
