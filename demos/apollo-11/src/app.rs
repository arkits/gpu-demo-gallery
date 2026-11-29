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
}

impl Demo {
    pub fn new(assets: Assets, gpu: Gpu, size: (u32, u32), shadow_res: u32) -> Result<Demo, String> {
        let world = World::load(&assets).map_err(|e| e.0)?;
        let frame = Frame::new(gpu, &assets, &world, size.0.max(1), size.1.max(1), shadow_res)?;
        let matinee = world
            .objects
            .iter()
            .position(|o| o.class == "MatineeActor" && o.bool("bPlayOnLevelLoad") == Some(true))
            .and_then(|i| Matinee::load(&world, i));
        Ok(Demo { assets, world, frame, matinee, time: 0.0, paused: false })
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.frame.resize(w.max(1), h.max(1));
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
        let t = self.time;
        self.frame.render(&cam, t, fade, out, format);
    }
}
