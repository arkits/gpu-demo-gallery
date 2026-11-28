//! Vulcan's own code: setup (`0x406b00`, `0x40d8c0`), reset (`0x40c920`) and the frame
//! (`0x40d0a0`). See `docs/VULCAN.md`.

use nv_engine::viewer::{Hooks, Viewer};
use nv_engine::world::{Named, ShapeRef, State};

pub struct Demo {
    pub scene_pass: Option<usize>,
    pub blur_x: Option<usize>,
    pub blur_y: Option<usize>,
    pub fire_pass: Option<usize>,
    pub primary: Option<usize>,
    /// `Vulcan_cam_1Shape`, `cameraShape1`, `spotLightShape1_cam`.
    pub movie_camera: Option<usize>,
    pub free_camera: Option<usize>,
    pub light_camera: Option<usize>,
    /// The animation playing and its clock (+0x258).
    pub anim: Option<usize>,
    pub movie_time: f64,
    pub paused: bool,
    last: Option<f64>,
    /// The flicker's two phases (`0x5ad660`, `0x5ad664`).
    flicker: [f32; 2],
}

fn pass(v: &Viewer, name: &str) -> Option<usize> {
    match v.world.find(name) {
        Some(Named::Pass(i)) => Some(i),
        _ => None,
    }
}

fn shape(v: &Viewer, name: &str) -> Option<usize> {
    match v.world.find(name) {
        Some(Named::Shape(i)) => Some(i),
        _ => None,
    }
}

impl Demo {
    pub fn new(v: &mut Viewer) -> Demo {
        // Cameras (0x406b00): dynamic near and far off (the engine has none), fixed planes.
        let cam = |v: &mut Viewer, name: &str, near: f32, far: f32| {
            let c = v.world.camera(name)?;
            let k = &mut v.world.cameras[c];
            k.near = near;
            k.far = far;
            Some(c)
        };
        let movie_camera = cam(v, "Vulcan_cam_1Shape", 0.1, 1e6);
        let free_camera = cam(v, "cameraShape1", 0.1, 1e6);
        let light_camera = cam(v, "spotLightShape1_cam", 500.0, 3000.0);
        let mut d = Demo {
            scene_pass: pass(v, "SceneRenderPass"),
            blur_x: pass(v, "BlurXRenderPass"),
            blur_y: pass(v, "BlurYRenderPass"),
            fire_pass: pass(v, "FireRenderPass"),
            primary: pass(v, "nvPrimaryRenderPass"),
            movie_camera,
            free_camera,
            light_camera,
            anim: None,
            movie_time: 0.0,
            paused: false,
            last: None,
            flicker: [0.0; 2],
        };
        d.passes(v);
        d.reset(v);
        d
    }

    /// `0x40d8c0`.
    fn passes(&mut self, v: &mut Viewer) {
        let flames = shape(v, "FlamesShape");
        let fireflies = shape(v, "FFshape");
        // The Maya firefly plane gives up its geometry to the demo's own (0x40d7a0).
        if let Some(p) = shape(v, "FireflyPlaneShapeShape_SceneRenderPass") {
            if !v.world.shapes[p].geometries.is_empty() {
                v.world.shapes[p].geometries.remove(0);
            }
        }
        let blend_add = v.world.states.iter().position(|s| s.0 == "BlendAdd");
        if let (Some(fp), Some(f)) = (self.fire_pass, flames) {
            v.world.passes[fp].shapes.push(ShapeRef::Shape(f));
            if let Some(b) = blend_add {
                if let State::Blend(bl) = &mut v.world.states[b].1 {
                    bl.mask[3] = true;
                }
            }
        }
        if let Some(sp) = self.scene_pass {
            v.world.passes[sp].clear_color = [0.0; 4];
            v.world.passes[sp].clears_color = true;
            if self.fire_pass.is_none() {
                if let Some(f) = flames {
                    v.world.passes[sp].shapes.push(ShapeRef::Shape(f));
                }
                if let Some(b) = blend_add {
                    if let State::Blend(bl) = &mut v.world.states[b].1 {
                        bl.mask[3] = false;
                    }
                }
            }
            if let Some(f) = fireflies {
                v.world.passes[sp].shapes.push(ShapeRef::Shape(f));
            }
        }
        if let Some(pp) = self.primary {
            if self.scene_pass.is_some() {
                v.world.passes[pp].clears_color = false;
                v.world.passes[pp].clear_depth = 1.0;
                if let Some(c) = shape(v, "FinalComposeShape") {
                    v.world.passes[pp].shapes.push(ShapeRef::Shape(c));
                }
            } else {
                v.world.passes[pp].clears_color = true;
                v.world.passes[pp].clear_depth = 1.0;
                if let Some(f) = flames {
                    v.world.passes[pp].shapes.push(ShapeRef::Shape(f));
                }
            }
        }
    }

    /// `0x40c920` (partly).
    pub fn reset(&mut self, v: &mut Viewer) {
        self.paused = false;
        self.start_anim(v, 0);
        // The animated camera on the primary, scene, fire and heat passes (0x406570).
        for p in [self.primary, self.scene_pass, self.fire_pass].into_iter().flatten() {
            v.world.passes[p].camera = self.movie_camera;
        }
    }

    /// `0x40c880`.
    pub fn start_anim(&mut self, v: &mut Viewer, i: usize) {
        self.paused = false;
        if i < v.world.animations.len() {
            self.movie_time = 0.0;
            self.anim = Some(i);
            v.world.animations[i].start = 0.0;
        }
    }

    /// One frame at clock time `now` (`0x40d0a0`).
    pub fn frame(&mut self, v: &mut Viewer, now: f64) {
        let dt = match self.last {
            Some(l) => now - l,
            None => 0.0,
        };
        self.last = Some(now);
        if !self.paused {
            self.flicker(v, dt as f32);
            self.movie_time += dt;
        }
        if let Some(a) = self.anim {
            v.animate(a, self.movie_time);
        }
        v.time = now;
        v.update_transforms();
        if self.movie_time > 76.0 {
            self.start_anim(v, 0);
        }
    }
}

impl Demo {
    /// Firelight on the figure and the floor (`0x404fd0`): two sines at 13 and 50 radians a
    /// second.
    fn flicker(&mut self, v: &mut Viewer, dt: f32) {
        self.flicker[1] = dt * 50.0 + self.flicker[1];
        self.flicker[0] = dt * 13.0 + self.flicker[0];
        let s = (((self.flicker[0] as f64).sin() + (self.flicker[1] as f64).sin()) * 0.5).abs() as f32;
        let f = (1.0 - s as f64 * 0.3) as f32;
        let c = [f * 0.658585012, f * 0.160549998, f * 0.0, 0.0];
        v.set_shader_constant("vul_phong_f", "g_flicker", c);
        v.set_shader_constant("vul_armor_f", "g_flicker", c);
        v.set_shader_constant("vul_leather_f", "g_flicker", c);
        let g = (1.0 - s as f64 * 0.15) as f32;
        v.set_shader_constant("vul_ground_f", "g_flicker", [0.39138943 * g, 0.01953125 * g, g * 0.0, 1.0]);
    }
}

impl Hooks for Demo {}
