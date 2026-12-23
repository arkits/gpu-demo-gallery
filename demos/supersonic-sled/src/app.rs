//! The demo: scene, sliders, transforms, cameras, simulation and the renderer, one
//! `frame` per display refresh. Platform layers (native window, browser) feed input.

use crate::camera::{self, CameraManager, Follow};
use crate::render::{CamMats, FrameIn, Renderer, camera_mats, ortho};
use crate::scene::{Fs, Scene};
use crate::sliders::Sliders;
use crate::xform::Hierarchy;
use glam::{Mat4, Vec3};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Enter,
    Space,
    Char(char),
}

/// Files read after start-up (sounds, menus) that the content pack must carry.
pub const EXTRA_FILES: &[&str] = &[];

/// The rubble shapes the SledController hides at start and shows when the bridge starts
/// to go (`0x4a6270`: list `+0x3ac`, `0x4a7770`).
const RUBBLE_SHAPES: [&str; 6] = [
    "br_p:br:RubbleShape_br_p:br:bridge_I_beams_0",
    "br_p:br:Rubble136Shape_br_p:br:bridge_I_beams_0",
    "br_p:br:Rubble282Shape_br_p:br:bridge_I_beams_0",
    "br_p:br:RubbleShape_br_p:br:bridge_I_beams_1",
    "br_p:br:Rubble136Shape_br_p:br:bridge_I_beams_1",
    "br_p:br:Rubble282Shape_br_p:br:bridge_I_beams_1",
];

/// Sound files are read at start-up through the same file access.
pub fn sound_files() -> impl Iterator<Item = &'static str> {
    crate::audio::SOUNDS.iter().map(|d| d.file)
}

pub struct Demo {
    pub scene: Scene,
    pub sliders: Sliders,
    pub h: Hierarchy,
    pub r: Renderer,
    pub cams: CameraManager,
    pub time: f64,
    pub paused: bool,
    pub hidden: HashSet<String>,
    pub floats: HashMap<String, [f32; 4]>,
    pub sim: crate::sim::World,
    prev_cams: HashMap<String, CamMats>,
    depth: Option<(wgpu::Texture, wgpu::TextureView)>,
    pub held: HashSet<Key>,
    engine_on: f32,
    pub clips: HashMap<String, crate::nmb::Animation>,
    pub pilot: crate::anim::Pilot,
    pub arrays: HashMap<String, Vec<f32>>,
    launch_time: f64,
    pub audio: crate::audio::Mixer,
    /// Sound file contents by `audio::SOUNDS` index.
    pub sounds: Vec<Option<Vec<u8>>>,
    cam_pos: Vec3,
    pub particles: crate::particles::Particles,
    /// The CUDA smoke and dust (`0x4637f0`).
    pub smoke: crate::fluid::Smoke,
    pub debris: crate::debris::Debris,
    /// `+0x5f0`: thrust has been pressed since the reset.
    thrust_pressed: bool,
    /// `+0x350`: the explosion's fire has been started since the reset.
    explosion_shown: bool,
    /// The on-screen interface.
    pub gui: Option<crate::gui::Gui>,
    /// Run clock (`sled + 0x4f8`): starts past z = 0.5, stops at the finish line.
    pub run_time: f64,
    run_started: bool,
    run_finished: bool,
    disqualified: bool,
    /// A control held with the mouse (thrust or brake button).
    mouse_key: Option<Key>,
}

/// Shadow rigs (`0x424290`): joint and radius the sun's shadow map is fitted to.
pub fn shadow_rig(name: &str) -> Option<(&'static str, f32)> {
    Some(match name {
        "Dude" => ("pilot:tp_Spine3", 5.0),
        "Shack" => ("p_sk:shack:polySurface30", 50.0),
        "Bridge" => ("br_p:br:BridgeElement409_physX", 350.0),
        "Arch" => ("arch:ARCH_01", 500.0),
        _ => return None,
    })
}

impl Demo {
    pub fn new(
        fs: &dyn Fs,
        device: wgpu::Device,
        queue: wgpu::Queue,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> Demo {
        let mut scene = Scene::load(fs).expect("scene");
        let sliders = Sliders::load(fs);
        sliders.apply(&mut scene);
        let mut h = Hierarchy::default();
        for t in scene.list("transforms") {
            h.add_tree(t, None);
        }
        h.set_bind_pose();
        // The pilot rides in the seat (`0x4adf80`).
        h.reparent("DudeGroup", "s_p:sled:seat");
        let mut r = Renderer::new(device, queue, format, size);
        let ground_img = fs
            .read("textures/terrain/unifiedmainstrip.dds")
            .and_then(|b| crate::image::dds(&b).ok());
        let ground = ground_img
            .as_ref()
            .filter(|i| i.fmt == crate::image::Fmt::R32f)
            .map(|i| crate::debris::Ground {
                w: i.width as usize,
                h: i.height as usize,
                data: bytemuck::cast_slice(&i.data[0]).to_vec(),
            });
        let debris = crate::debris::Debris::new(&scene, &h, &sliders, ground);
        for (_, s) in &debris.systems {
            for k in 0..3 {
                r.add_stream(
                    &s.geometry,
                    &format!("instanceMatricesRow{k}"),
                    s.count() as u64 * 16,
                );
            }
        }
        r.build(fs, &scene, &h, false);
        let mut cams = CameraManager::default();
        if let Some(b) = fs.read("bin/camerapresets.txt") {
            cams.presets = camera::parse_presets(&String::from_utf8_lossy(&b));
        }
        if let Some(b) = fs.read("models/autocamsequences.txt") {
            for f in String::from_utf8_lossy(&b)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
            {
                if let Some(t) = fs.read(&format!("models/{}", f.to_ascii_lowercase())) {
                    cams.sequences
                        .push(camera::parse_events(&String::from_utf8_lossy(&t)));
                }
            }
        }
        cams.select_preset(0);
        cams.auto();
        let floats = sliders.color_correct();
        // Shapes owned by application systems: the bridge rubble (shown once the bridge
        // goes, `0x4a6270` / `0x4a7770`), billboard foliage (instanced from
        // models/*.txt), CUDA debris.
        let mut hidden = HashSet::new();
        hidden.extend(RUBBLE_SHAPES.iter().map(|s| s.to_string()));
        for top in scene.list("shapes") {
            top.walk(&mut |n| {
                if n.kind == "Shape" {
                    let rs = n.str("renderSettings").unwrap_or("");
                    let vs = scene
                        .find("renderSettings", rs)
                        .and_then(|r| r.str("vertexShader"))
                        .unwrap_or("");
                    if vs.starts_with("Debris") || vs.starts_with("FoliageBB") {
                        hidden.insert(n.name.clone());
                    }
                }
            });
        }
        hidden.extend(debris.hidden.iter().cloned());
        let mut sim = crate::sim::World::new(&scene, &h, &sliders);
        if let Some(img) = ground_img {
            let p = |k: &str| sliders.values.get(k).map(|v| v[0]);
            sim.terrain_from(
                &img,
                p("g_terrainParams/displaceScale").unwrap_or(1000.0),
                p("g_terrainParams/displaceOffset").unwrap_or(-877.0),
            );
        }
        let sliders_for_audio = sliders.clone();
        let clips: HashMap<String, crate::nmb::Animation> = scene
            .animations
            .iter()
            .map(|a| (a.name.clone(), a.clone()))
            .collect();
        let mut demo = Demo {
            scene,
            sliders,
            h,
            r,
            cams,
            time: 0.0,
            paused: false,
            hidden,
            debris,
            explosion_shown: false,
            thrust_pressed: false,
            floats,
            sim,
            prev_cams: HashMap::new(),
            depth: None,
            held: HashSet::new(),
            engine_on: 0.0,
            clips: HashMap::new(),
            pilot: crate::anim::Pilot::new(),
            arrays: HashMap::new(),
            launch_time: 0.0,
            audio: crate::audio::Mixer::new(&sliders_for_audio),
            sounds: sound_files().map(|f| fs.read(f)).collect(),
            cam_pos: Vec3::ZERO,
            gui: None,
            run_time: 0.0,
            run_started: false,
            run_finished: false,
            disqualified: false,
            mouse_key: None,
            smoke: crate::fluid::Smoke::new(
                &sliders_for_audio,
                (0, 0),
                glam::Vec2::ONE,
                glam::Vec2::ONE,
            ),
            particles: crate::particles::Particles::new(
                &sliders_for_audio,
                &fs.read("models/curves_thruster_fire.txt")
                    .map(|b| String::from_utf8_lossy(&b).into_owned())
                    .unwrap_or_default(),
            ),
        };
        demo.clips = clips;
        demo.smoke = demo.new_smoke();
        demo.gui = Some(crate::gui::Gui::new(
            fs,
            &demo.r.device,
            &demo.r.queue,
            format,
        ));
        demo
    }

    /// Smoke and dust with the life of styles 1 and 2 (`0x519360`: the emitter's `Life`).
    /// The debris systems: started by the breaking scenery (`0x4a7770`: the first shack
    /// piece resets the shack chips with the sled's velocity and starts them; the arch
    /// event and the bridge start theirs), stepped (`0x4d33d0`), and drawn instanced.
    fn update_debris(&mut self, dt: f32) {
        use crate::debris::Which;
        let d = &self.sim.destruct;
        let (shack, arch, bridge) = (d.shack_hit, d.arch_fall, d.bridge_debris);
        let now = self.time;
        if shack {
            let v = self.sim.sled_velocity();
            if let Some(s) = self.debris.get(Which::Shack) {
                if !s.active {
                    s.set_v1(v);
                    s.reset();
                    s.start(now);
                }
            }
        }
        if arch {
            if let Some(s) = self.debris.get(Which::Arch) {
                s.start(now);
            }
        }
        if bridge {
            if let Some(s) = self.debris.get(Which::Bridge) {
                s.start(-1.0);
            }
        }
        if dt > 0.0 {
            self.debris.update(dt, now, self.cam_pos);
        }
        for (_, s) in &self.debris.systems {
            if s.active {
                self.hidden.remove(&s.shape);
                for (k, rows) in s.rows.iter().enumerate() {
                    self.r.write_stream(
                        &s.geometry,
                        &format!("instanceMatricesRow{k}"),
                        bytemuck::cast_slice(rows),
                    );
                }
                self.r
                    .instance_counts
                    .insert(s.shape.clone(), s.count() as u32);
            } else {
                self.hidden.insert(s.shape.clone());
            }
        }
    }

    fn new_smoke(&self) -> crate::fluid::Smoke {
        let st = &self.particles.styles;
        let count = |i: usize| {
            self.scene
                .args
                .nums(i)
                .first()
                .copied()
                .unwrap_or(0.0)
                .max(0.0) as usize
        };
        use crate::scene::arg;
        crate::fluid::Smoke::new(
            &self.sliders,
            (
                count(arg::THRUST_SMOKE_PARTICLES),
                count(arg::SLED_DUST_PARTICLES),
            ),
            st[1].life.truncate().truncate(),
            st[2].life.truncate().truncate(),
        )
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        let _ = (w, h);
        // The browser frees nothing on drop.
        if let Some((t, _)) = self.depth.take() {
            t.destroy();
        }
    }

    pub fn release_input(&mut self) {
        self.held.clear();
        self.mouse_key = None;
    }

    fn control_held(&self, key: Key) -> bool {
        self.held.contains(&key) || self.mouse_key == Some(key)
    }

    // `0x46ae30`: the first thrust press starts the run clock (`+0x5f0` latch).
    fn start_thrust(&mut self) {
        if !self.thrust_pressed {
            self.thrust_pressed = true;
            if !self.run_finished {
                self.run_started = true;
            }
        }
    }

    pub fn key(&mut self, k: Key, down: bool) {
        if down {
            self.held.insert(k);
        } else {
            self.held.remove(&k);
            return;
        }
        match k {
            Key::Up => self.start_thrust(),
            Key::Right => self.cams.cycle(1),
            Key::Left => self.cams.cycle(-1),
            Key::Space => self.paused = !self.paused,
            Key::Char('m') => self.audio.muted = !self.audio.muted,
            Key::Char('b') => self.demolish_bridge(),
            Key::Enter => {
                self.sim.reset();
                self.explosion_shown = false;
                self.debris.reset();
                self.launch_time = 0.0;
                self.pilot = crate::anim::Pilot::new();
                self.audio.reset();
                self.particles.reset();
                self.smoke = self.new_smoke();
                self.engine_on = 0.0;
                self.time = 0.0;
                self.run_time = 0.0;
                self.run_started = false;
                self.run_finished = false;
                self.thrust_pressed = false;
                self.disqualified = false;
                if self.cams.sequence.is_some() {
                    self.cams.auto();
                }
            }
            _ => {}
        }
    }

    /// Press an interface button by its control id (tests).
    pub fn press(&mut self, id: &str) {
        if id == "!" {
            self.explode();
        }
    }

    /// The "!" button (`0x466b70`): the sled blows apart (`+0x524`), and the first time
    /// since the reset fire on the engine and chassis, sparks too above 200 m/s
    /// (`0x466ba0` → `0x52b840`, styles 13 to 15).
    fn explode(&mut self) {
        self.sim.destruct.explode = true;
        if self.explosion_shown {
            return;
        }
        self.explosion_shown = true;
        let n = self.scene.args.nums(crate::scene::arg::EXPLOSION_PARTICLES);
        let limit = n.first().copied().unwrap_or(0.0).max(0.0) as usize;
        let slots = n.get(1).copied().unwrap_or(0.0).max(0.0) as usize;
        let (engine, chassis) = ("s_p:sled:Mid_Engine", "s_p:sled:Chasis");
        let t = self.time;
        self.particles.trigger_on(13, engine, slots, limit, t);
        if self.sim.sled_velocity().length() > 200.0 {
            self.particles.trigger_on(14, engine, slots, limit, t);
        }
        self.particles.trigger_on(15, chassis, slots, limit, t);
    }

    /// The B key (`0x46a040`): the bridge camera, a demolition blast (`+0x4c4`), and the
    /// bridge debris started with a time limit and stepped once (`0x4cbe10`, `0x4d33d0`).
    fn demolish_bridge(&mut self) {
        if let Some(i) = self.cams.presets.iter().position(|c| c.name == "bridge") {
            if self.cams.sequence.is_some() || self.cams.preset != i {
                self.cams.select_preset(i);
            }
        }
        self.sim.destruct.demolish = true;
        let now = self.time;
        if let Some(s) = self.debris.get(crate::debris::Which::Bridge) {
            s.start(now);
        }
        self.debris.update(0.033, now, self.cam_pos);
    }

    /// A mouse button at `p` (pixels from the top left): the camera buttons pick a camera,
    /// thrust and brake act while held, reset restarts (`SSSGUI*PanelEventSink`).
    pub fn click(&mut self, p: Vec3, down: bool, size: (u32, u32)) {
        if !down {
            self.mouse_key = None;
            return;
        }
        let Some(gui) = &mut self.gui else { return };
        let Some(id) = gui.button_at(glam::Vec2::new(p.x, p.y), size) else {
            return;
        };
        match id.as_str() {
            "auto" => self.cams.auto(),
            "thrust" => {
                self.mouse_key = Some(Key::Up);
                self.start_thrust();
            }
            "brake" => self.mouse_key = Some(Key::Down),
            "reset" => self.key(Key::Enter, true),
            "!" => self.explode(),
            name => {
                if let Some(i) = self.cams.presets.iter().position(|c| c.name == name) {
                    self.cams.select_preset(i);
                }
            }
        }
    }

    /// Run clock and finish flags (`0x4a4f90`, `0x497300`): the clock starts with the
    /// first thrust press (`0x46ae30` → `0x466c20`) or once the chassis passes z = 0.5,
    /// and stops past z = 11276; it advances before the controller update.
    fn run_clock(&mut self, dt: f64) {
        if self.run_started && !self.run_finished {
            self.run_time += dt;
        }
    }

    fn run_flags(&mut self) {
        let z = self.h.world("s_p:sled:Chasis").w_axis.z;
        if 11276.0 < z {
            self.run_finished = true;
            self.run_started = false;
        }
        if !self.run_started && !self.run_finished && 0.5 < z {
            self.run_started = true;
        }
        if self.run_finished && 11858.5 < z {
            self.disqualified = true;
        }
    }

    /// Constant-buffer values the SledController sets each frame (`0x497300`, `0x4a4f90`).
    fn sled_params(&mut self) {
        let v = self.sim.sled_velocity();
        let s = &self.sim.sled;
        self.floats.insert(
            "g_Particle_CB/g_sledVelThrust".into(),
            [v.x, v.y, v.z, s.thrust],
        );
        self.floats.insert(
            "g_Particle_CB/g_isConeBrokenOff".into(),
            [1.0, 0.0, 0.0, 0.0],
        );
        // The engine lights 1.95 s into the run and stays lit (`0x4a4f90`).
        let on = ((self.time as f32 - 1.95) / 0.1).clamp(0.0, 1.0);
        self.engine_on = self.engine_on.max(on);
        self.floats.insert(
            "g_JetFlame_CB/isEngineOn".into(),
            [self.engine_on, 0.0, 0.0, 0.0],
        );
    }

    /// Particles and sound for this frame.
    fn effects(&mut self, dt: f32, brake: bool) {
        let speed = self.sim.sled.speed;
        // Brake sparks while the brakes hold the moving sled (`0x526d00`).
        for e in &mut self.particles.emitters {
            if e.style == crate::particles::BRAKE_SPARKS {
                e.on = brake && speed > 1.0;
            }
        }
        // Dust where breakable pieces go (`0x4a7770` → `0x52b520` bridge, `0x52b3e0`
        // shack, `0x52b2a0` arch), from the pools `args.txt` sizes.
        use crate::destruct::Piece;
        use crate::scene::arg;
        for &(piece, pos) in &self.sim.destruct.events {
            let (style, a) = match piece {
                Piece::Bridge => (8, arg::BRIDGE_PARTICLES),
                Piece::Shack => (9, arg::SHACK_PARTICLES),
                Piece::Arch => (10, arg::ARCH_PARTICLES),
                _ => continue,
            };
            let n = self.scene.args.nums(a);
            let limit = n.first().copied().unwrap_or(0.0).max(0.0) as usize;
            let slots = n.get(1).copied().unwrap_or(0.0).max(0.0) as usize;
            self.particles.trigger(style, pos, slots, limit, self.time);
        }
        let engine = self.h.world("s_p:sled:Mid_Engine");
        let h = &self.h;
        // Emitters sit at the node's pivot (`0x514b60`: world × local offset `+0x1d4`).
        let world = |n: &str| {
            h.get(n).map(|i| {
                let x = &h.xf[i];
                x.world * Mat4::from_translation(x.rotation_pivot)
            })
        };
        self.particles
            .update(dt, self.time, engine, self.engine_on, &world);
        // Smoke and dust: the sled is one rigid body here, so the engine, chassis and cone
        // actors share its velocity.
        let vel = self.sim.sled_velocity();
        let sled = crate::fluid::SledState {
            thrust: self.sim.sled.thrust,
            thrusting: self.control_held(Key::Up),
            since_reset: self.time as f32,
            engine_pos: engine.w_axis.truncate(),
            engine_vel: vel,
            chassis_pos: self.h.world("s_p:sled:Chasis").w_axis.truncate(),
            chassis_vel: vel,
            cone: self.h.world("s_p:sled:engine_cone"),
        };
        let st = &self.particles.styles;
        let sizes = (st[1].size.x, st[2].size.x);
        self.smoke.update(dt, &sled, self.cam_pos, sizes);
        let mut recs = Vec::new();
        self.smoke.records(&mut recs);
        self.particles.gather(self.cam_pos, &recs);
        if let Ok(st) = std::env::var("PTEST") {
            let mut c = self.h.world("s_p:sled:Chasis").w_axis;
            c.y += 6.0;
            if let Ok(v) = std::env::var("PTESTPOS") {
                let v: Vec<f32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                c = glam::Vec4::new(v[0], v[1], v[2], 1.0);
            }
            let p = &mut self.particles;
            p.pos = vec![[c.x, c.y, c.z, 3.0]];
            p.vel = vec![[0.0; 4]];
            p.rnd = vec![[0.5; 4]];
            p.var = vec![[st.parse().unwrap_or(0.0), 10.0, 0.5, 1.0]];
        }
        let p = &self.particles;
        let n = p.count();
        for (ch, v) in [
            ("particlePos", &p.pos),
            ("particleVel", &p.vel),
            ("particleRnd", &p.rnd),
            ("particleVar", &p.var),
        ] {
            self.r
                .write_stream("ParticlesMeshData", ch, bytemuck::cast_slice(v.as_slice()));
        }
        for s in [
            "ParticlesShape",
            "ParticlesShapeLowRes",
            "ParticlesWireframeShape",
        ] {
            self.r.instance_counts.insert(s.into(), n as u32);
        }
        for (k, v) in p.cb_arrays() {
            self.arrays.insert(k, v);
        }
        let s = &self.sim.sled;
        let chassis = self.h.world("s_p:sled:Chasis").w_axis.truncate();
        let st =
            crate::audio::State {
                engine_on: self.engine_on > 0.5,
                thrust_frac: if s.max_thrust > 0.0 {
                    (s.thrust / s.max_thrust).clamp(0.0, 1.0)
                } else {
                    0.0
                },
                speed,
                braking: brake,
                low_speed: s.low_speed,
                high_speed: s.high_speed,
                distance: (self.cam_pos - chassis).length(),
                bridge_fall: self.sim.destruct.bridge_fall.then(|| {
                    (self.cam_pos - glam::Vec3::from(crate::audio::BRIDGE_FALL_AT)).length()
                }),
            };
        self.audio.update(dt, &st);
    }

    fn follow_pos(&self, f: Follow) -> Vec3 {
        match f {
            Follow::Dude => self.h.world("pilot:tp_Spine3").w_axis.truncate(),
            Follow::Sled | Follow::SledOffset1 => self.h.world("s_p:sled:Chasis").w_axis.truncate(),
            Follow::Off => Vec3::ZERO,
        }
    }

    /// Advance and draw one frame.
    pub fn frame(&mut self, dt: f64, target: &wgpu::TextureView, size: (u32, u32)) {
        let dt = if self.paused { 0.0 } else { dt.min(0.1) };
        self.time += dt;
        self.h.store_prev();
        // Simulation (sled, pilot) writes transform overrides.
        self.run_clock(dt);
        let input = crate::sim::Input {
            thrust: self.control_held(Key::Up),
            brake: self.control_held(Key::Down),
            run_time: self.run_time,
        };
        self.sim.step(dt as f32, &input, &mut self.h);
        self.update_debris(dt as f32);
        for s in RUBBLE_SHAPES {
            if self.sim.destruct.bridge_broken {
                self.hidden.remove(s);
            } else {
                self.hidden.insert(s.to_string());
            }
        }
        self.sled_params();
        if input.thrust || self.launch_time > 0.0 {
            self.launch_time += dt;
        }
        let speed = self.sim.sled.speed;
        self.pilot.update(
            dt,
            speed,
            self.launch_time > 0.0,
            &self.clips,
            &mut self.h,
            &mut self.arrays,
        );
        self.h.update();
        // Cameras.
        let track = self.h.world("s_p:sled:Chasis").w_axis.z;
        let fp = [Follow::Off, Follow::Dude, Follow::Sled, Follow::SledOffset1]
            .map(|f| (f, self.follow_pos(f)));
        let targets = move |f: Follow| {
            fp.iter()
                .find(|x| x.0 == f)
                .map(|x| x.1)
                .unwrap_or_default()
        };
        self.cams.update(dt as f32, track, &targets);
        if let Some(i) = self.h.get("MainCamShape") {
            self.h.xf[i].override_world = Some(self.cams.nav.matrix());
        }
        self.cam_pos = self.cams.nav.matrix().w_axis.truncate();
        // The sun's shadow camera looks along the light (ShadowLight's orientation).
        let light = self.h.world("ShadowLight");
        let (_, lr, _) = light.to_scale_rotation_translation();
        let light_rot = Mat4::from_quat(lr);
        if let Some(i) = self.h.get("ShadowCam") {
            self.h.xf[i].override_world = Some(light_rot);
        }
        self.h.update();
        self.effects(dt as f32, input.brake);
        self.run_flags();
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let mut cm = HashMap::new();
        for c in self.scene.list("cameras") {
            let mut m = camera_mats(c, &self.h, aspect);
            if c.name == "ShadowCamShape" {
                let rig =
                    shadow_rig(&self.cams.target.shadow_rig).unwrap_or(("pilot:tp_Spine3", 5.0));
                let center = self.h.world(rig.0).w_axis.truncate();
                let (_, b) = camera::fit_shadow(m.view, center, rig.1, 1.0);
                m.proj = ortho(b[0], b[1], b[2], b[3], b[4], b[5]);
                m.near = b[4];
                m.far = b[5];
            }
            if let Some(p) = self.prev_cams.get(&c.name) {
                m.view_prev = p.view;
                m.proj_prev = p.proj;
            }
            cm.insert(c.name.clone(), m);
        }
        if self
            .depth
            .as_ref()
            .map(|d| (d.0.width(), d.0.height()) != size)
            .unwrap_or(true)
        {
            let t = self.r.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("present depth"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth24PlusStencil8,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let v = t.create_view(&Default::default());
            self.depth = Some((t, v));
        }
        let fr = FrameIn {
            h: &self.h,
            time: self.time,
            cams: &cm,
            hidden: &self.hidden,
            floats: &self.floats,
            arrays: &self.arrays,
        };
        self.r.render(&fr, target, &self.depth.as_ref().unwrap().1);
        let mut hilite = vec![if self.cams.sequence.is_some() {
            "auto".to_string()
        } else {
            self.cams
                .presets
                .get(self.cams.preset)
                .map(|p| p.name.clone())
                .unwrap_or_default()
        }];
        if self.control_held(Key::Up) {
            hilite.push("thrust".into());
        }
        if self.control_held(Key::Down) {
            hilite.push("brake".into());
        }
        let st = crate::gui::State {
            speed: self.sim.sled.speed,
            thrust: self.sim.sled.thrust,
            brake: self.sim.sled.brake,
            time: self.run_time,
            disqualified: self.disqualified,
            hilite,
        };
        if let Some(g) = &mut self.gui {
            g.draw(&self.r.device, &self.r.queue, target, size, &st);
        }
        self.prev_cams = cm;
    }
}
