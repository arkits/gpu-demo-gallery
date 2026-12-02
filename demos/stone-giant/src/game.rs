//! The demo's Lua scripts (bundle `packages/script`, decompiled with unluac),
//! ported state by state: Load0–Load3 (logos, loading crystal), Idle (free
//! flight, idle drones), Play (the cinematic) and Pause (debug only). Engine
//! calls the scripts make are implemented here on top of `World`.

use std::collections::HashMap;
use std::rc::Rc;

use glam::{Mat3, Mat4, Quat, Vec2, Vec3};

use crate::camanim::CameraAnimation;
use crate::gpu::Gpu;
use crate::particles::{self, System};
use crate::physics::Physics;
use crate::render::frame::{GuiRect, Light, ParticleDraw, Scene, View};
use crate::res::bundle::kind;
use crate::res::hash::{h32, h64};
use crate::scene::{Instance, MaterialRes, Resources};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    W,
    A,
    S,
    D,
    Q,
    E,
    Space,
    Enter,
    F1,
    F2,
    F3,
    F4,
    P,
    O,
    M,
    PageUp,
    PageDown,
}

#[derive(Default, Clone)]
pub struct Input {
    pub held: std::collections::HashSet<Key>,
    pub pressed: std::collections::HashSet<Key>,
    /// Mouse movement this frame in pixels (x right, y down as Windows reports).
    pub mouse: Vec2,
    pub wheel: f32,
}

impl Input {
    pub fn pressed(&self, k: Key) -> bool {
        self.pressed.contains(&k)
    }
    pub fn button(&self, k: Key) -> f32 {
        if self.held.contains(&k) { 1.0 } else { 0.0 }
    }
}

/// A sound request for the audio backend.
#[derive(Clone, Debug)]
pub enum SoundCmd {
    Play {
        id: u32,
        name: String,
        looping: bool,
        volume: Option<f32>,
        pos: Option<Vec3>,
    },
    Stop {
        id: u32,
    },
}

struct Effect {
    sys: System,
    link: Option<(usize, usize)>,
    material_unit: String,
}

/// Quaternion.look (0x4d83e0): y = forward, z = up made orthogonal, x = y × z.
pub fn quat_look(dir: Vec3, up: Vec3) -> Quat {
    let y = if dir.length() >= 0.0001 {
        dir.normalize()
    } else {
        Vec3::ZERO
    };
    let z0 = up - y * up.dot(y);
    let z = if z0.length() >= 0.0001 {
        z0.normalize()
    } else {
        Vec3::ZERO
    };
    let x = y.cross(z);
    Quat::from_mat3(&Mat3::from_cols(x, y, z))
}

/// Quaternion.lerp (0x4d8b60): component lerp on the shortest side, normalized.
pub fn quat_lerp(a: Quat, b: Quat, t: f32) -> Quat {
    let (a, b) = (glam::Vec4::from(a), glam::Vec4::from(b));
    let v = if a.dot(b) >= 0.0 {
        a + (b - a) * t
    } else {
        (b + a) * t - a
    };
    let l = v.length();
    if l == 0.0 {
        Quat::IDENTITY
    } else {
        Quat::from_vec4(v / l)
    }
}

/// The engine world the scripts drive.
pub struct World {
    pub units: Vec<Option<Instance>>,
    effects: Vec<Option<Effect>>,
    pub sounds: Vec<SoundCmd>,
    next_sound: u32,
    pub listener: Mat4,
    pub time: f32,
    physics: Rc<Physics>,
    /// Unit data per unit (custom fields scripts set).
    data: HashMap<(usize, &'static str), DataValue>,
    rng: u32,
}

#[derive(Clone, Copy, Debug)]
enum DataValue {
    V(Vec3),
    Q(Quat),
    N(f32),
    U(usize),
    S(&'static str),
    C(char),
}

impl World {
    fn new(physics: Rc<Physics>) -> World {
        World {
            units: Vec::new(),
            effects: Vec::new(),
            sounds: Vec::new(),
            next_sound: 1,
            listener: Mat4::IDENTITY,
            time: 0.0,
            physics,
            data: HashMap::new(),
            rng: 12345,
        }
    }

    pub fn spawn_unit(
        &mut self,
        gpu: &Gpu,
        res: &mut Resources,
        name: &str,
        pose: Mat4,
    ) -> Option<usize> {
        let u = res.unit(gpu, name)?;
        let mut i = Instance::new(u, pose);
        i.start_animation();
        // The spawn frame's pose.
        i.animate(0.0);
        let id = self
            .units
            .iter()
            .position(|u| u.is_none())
            .unwrap_or(self.units.len());
        if id == self.units.len() {
            self.units.push(Some(i));
        } else {
            self.units[id] = Some(i);
        }
        Some(id)
    }

    pub fn destroy_unit(&mut self, id: usize) {
        if let Some(u) = self.units.get_mut(id) {
            *u = None;
        }
        self.data.retain(|k, _| k.0 != id);
        // Particles linked with the "destroy" policy go with the unit.
        for e in self.effects.iter_mut() {
            if e.as_ref()
                .is_some_and(|e| e.link.is_some_and(|l| l.0 == id))
            {
                *e = None;
            }
        }
    }

    pub fn unit(&self, id: usize) -> Option<&Instance> {
        self.units.get(id)?.as_ref()
    }
    fn unit_mut(&mut self, id: usize) -> Option<&mut Instance> {
        self.units.get_mut(id)?.as_mut()
    }

    pub fn node_world(&self, id: usize, node: &str) -> Mat4 {
        self.unit(id)
            .and_then(|u| u.node(node).map(|n| u.world[n]))
            .unwrap_or(Mat4::IDENTITY)
    }

    fn animation_event(&mut self, id: usize, ev: &str) {
        if let Some(p) = self.unit_mut(id).and_then(|u| u.player.as_mut()) {
            p.event(h32(ev));
        }
    }

    pub fn create_particles(&mut self, res: &Resources, name: &str, pose: Mat4) -> Option<usize> {
        let d = res.bundles.get_named(kind::particles(), name)?;
        let e = particles::parse(d)?;
        self.rng = self.rng.wrapping_mul(0x19660d).wrapping_add(0x3c6e_f35f);
        let sys = System::new(Rc::new(e), h64(name), pose, self.rng);
        let id = self
            .effects
            .iter()
            .position(|e| e.is_none())
            .unwrap_or(self.effects.len());
        let eff = Effect {
            sys,
            link: None,
            material_unit: name.to_string(),
        };
        if id == self.effects.len() {
            self.effects.push(Some(eff));
        } else {
            self.effects[id] = Some(eff);
        }
        Some(id)
    }

    pub fn create_particles_and_link(
        &mut self,
        res: &Resources,
        name: &str,
        unit: usize,
        node: &str,
    ) -> Option<usize> {
        let id = self.create_particles(res, name, Mat4::IDENTITY)?;
        let n = self.unit(unit).and_then(|u| u.node(node)).unwrap_or(0);
        if let Some(Some(e)) = self.effects.get_mut(id) {
            e.link = Some((unit, n));
            if let Some(u) = self.units.get(unit).and_then(|u| u.as_ref()) {
                e.sys.pose = u.world[n];
            }
        }
        Some(id)
    }

    pub fn destroy_particles(&mut self, id: usize) {
        if let Some(e) = self.effects.get_mut(id) {
            *e = None;
        }
    }

    pub fn play_sound(
        &mut self,
        name: &str,
        looping: bool,
        volume: Option<f32>,
        pos: Option<Vec3>,
    ) -> u32 {
        let id = self.next_sound;
        self.next_sound += 1;
        self.sounds.push(SoundCmd::Play {
            id,
            name: name.to_string(),
            looping,
            volume,
            pos,
        });
        id
    }

    pub fn stop_sound(&mut self, id: u32) {
        self.sounds.push(SoundCmd::Stop { id });
    }

    fn raycast_down(&self, from: Vec3, dir: Vec3, len: f32) -> Option<(Vec3, f32, Vec3)> {
        self.physics.raycast(from, dir, len)
    }

    /// World.update: animate units, run their marker callbacks, update particles.
    pub fn update(&mut self, dt: f32) -> Vec<(usize, &'static str, &'static str)> {
        self.time += dt;
        let mut calls = Vec::new();
        for (id, u) in self.units.iter_mut().enumerate() {
            let Some(u) = u else { continue };
            u.animate(dt);
            if let Some(p) = &mut u.player {
                for ev in p.fired.drain(..) {
                    if let Some((_, class, func)) = u.res.unit.data.iter().find(|d| d.0 == ev)
                        && let (Some(c), Some(f)) = (intern(class), intern(func))
                    {
                        calls.push((id, c, f));
                    }
                }
            }
        }
        let physics = self.physics.clone();
        let ground = move |p: Vec3| {
            physics
                .raycast(p + Vec3::Z * 20.0, -Vec3::Z, 200.0)
                .map(|h| (h.0.z, h.2))
        };
        for slot in self.effects.iter_mut() {
            let Some(e) = slot else { continue };
            if let Some((u, n)) = e.link {
                match self.units.get(u).and_then(|u| u.as_ref()) {
                    Some(unit) => e.sys.pose = unit.world[n],
                    None => {
                        *slot = None;
                        continue;
                    }
                }
            }
            e.sys.update(dt, &ground);
            if e.sys.finished() {
                *slot = None;
            }
        }
        calls
    }

    fn get(&self, id: usize, k: &'static str) -> Option<DataValue> {
        self.data.get(&(id, k)).copied()
    }
    fn set(&mut self, id: usize, k: &'static str, v: DataValue) {
        self.data.insert((id, k), v);
    }
}

/// Unit data strings live in the resources; map the known ones to statics.
fn intern(b: &[u8]) -> Option<&'static str> {
    const ALL: [&str; 40] = [
        "AnimationCallbacks",
        "CinematicGiant",
        "CinematicDrone",
        "IdleDrone",
        "cb_cinematic_end",
        "cb_long_fade_to_black",
        "cb_long_fade_from_black",
        "cb_short_fade_to_black",
        "cb_short_fade_from_black",
        "cb_cut_to_black",
        "cb_spawn_mass_drones_path_1",
        "cb_spawn_mass_drones_path_2",
        "cb_spawn_mass_drones_path_3",
        "cb_spawn_mass_drones_path_4",
        "cb_spawn_mass_drones_path_5",
        "cb_show_crystal",
        "cb_hide_crystal",
        "cb_hammer_impact_ground",
        "cb_crystal_smoke",
        "cb_dust_armpit_left",
        "cb_dust_armpit_right",
        "cb_dust_elbow_left",
        "cb_dust_elbow_right",
        "cb_dust_hip_left",
        "cb_dust_hip_right",
        "cb_dust_knee_left",
        "cb_dust_knee_right",
        "cb_left_hand_lift_bug",
        "cb_wake_up",
        "cb_show",
        "cb_hide",
        "cb_squeeze",
        "cb_smack",
        "cb_taunt",
        "cb_land",
        "cb_roof_dust",
        "cb_agr_idle_end",
        "cb_taunt_end",
        "",
        "",
    ];
    ALL.iter()
        .copied()
        .find(|s| !s.is_empty() && s.as_bytes() == b)
}

/// FadeToBlack (assets/script/fade_to_black.lua).
#[derive(Clone)]
pub struct Fade {
    layer: f32,
    t: f32,
    done: bool,
    alpha: f32,
    from: f32,
    to: f32,
    duration: f32,
}

impl Fade {
    fn new(layer: f32) -> Fade {
        Fade {
            layer,
            t: 0.0,
            done: true,
            alpha: 0.0,
            from: 0.0,
            to: 0.0,
            duration: 1.0,
        }
    }
    pub fn ramp(&mut self, alpha: f32, duration: f32) {
        if duration == 0.0 {
            self.alpha = alpha;
        } else {
            self.t = 0.0;
            self.done = false;
            self.from = self.alpha;
            self.to = alpha;
            self.duration = duration;
        }
    }
    fn update(&mut self, dt: f32, gui: &mut Vec<GuiRect>, size: Vec2) {
        if !self.done {
            let p = (self.t / self.duration).min(1.0);
            self.alpha = lerp(self.from, self.to, p);
            self.done = (self.alpha - self.to).abs() <= 0.001;
            self.t += dt;
        }
        if self.alpha > 0.0 {
            gui.push(GuiRect {
                material: None,
                pos: [0.0, 0.0],
                size: [size.x, size.y],
                color: [self.alpha, 0.0, 0.0, 0.0],
                uv: [0.0, 0.0, 1.0, 1.0],
                layer: self.layer,
            });
        }
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Load0,
    Load1,
    Load2,
    Load3,
    Idle,
    Play,
    Pause,
}

struct FreeFlight {
    pose: Mat4,
    speed: f32,
}

impl FreeFlight {
    /// FreeFlightCamera:update. The mover only tracks the position (no collision
    /// in the camera_mover's actor-less setup).
    fn update(&mut self, dt: f32, input: &Input, focus: bool) {
        let tcs = self.speed * 0.1;
        self.speed += input.wheel * tcs;
        if self.speed < 0.001 {
            self.speed = 0.001;
        }
        let mut t = self.pose;
        let mouse = if focus { input.mouse } else { Vec2::ZERO };
        let rs = 0.003;
        // Mouse.axis("mouse") is (dx, -dy): BitSquid's y goes up.
        let (mx, my) = (mouse.x, -mouse.y);
        let q1 = Quat::from_axis_angle(Vec3::Z, -mx * rs);
        let q2 = Quat::from_axis_angle(t.x_axis.truncate().normalize_or_zero(), -my * rs);
        let q = q1 * q2;
        // Matrix4x4.multiply(transform, from_quaternion(q)): row-vector, so the
        // rotation applies after the camera's own.
        let pos = t.w_axis.truncate();
        let r = Mat4::from_quat(q) * Mat4::from_mat3(Mat3::from_mat4(t));
        t = Mat4::from_cols(r.x_axis, r.y_axis, r.z_axis, pos.extend(1.0));
        let mut off = Vec3::ZERO;
        let s = self.speed * dt;
        let (x, y, z) = (
            t.x_axis.truncate(),
            t.y_axis.truncate(),
            t.z_axis.truncate(),
        );
        if input.button(Key::W) > 0.0 {
            off += y * s;
        }
        if input.button(Key::S) > 0.0 {
            off += y * -s;
        }
        if input.button(Key::A) > 0.0 {
            off += x * -s;
        }
        if input.button(Key::D) > 0.0 {
            off += x * s;
        }
        if input.button(Key::Q) > 0.0 {
            off += z * -s;
        }
        if input.button(Key::E) > 0.0 {
            off += z * s;
        }
        t.w_axis = (pos + off).extend(1.0);
        self.pose = t;
    }
}

struct MassDrone {
    unit: usize,
    marked: bool,
}

struct Spawner {
    path: u32,
    rate: f32,
    max: u32,
    t: f32,
    active: bool,
    spawned: u32,
}

pub struct Game {
    pub state: State,
    next: Option<State>,
    entered: std::collections::HashSet<State>,
    t: f32,
    pub world: World,
    fade: Fade,
    /// Loading screen: (material, logo, alpha) shown on the screen gui.
    logo: Option<(Rc<MaterialRes>, [f32; 2], [f32; 2], f32)>,
    logos: Vec<Rc<MaterialRes>>,
    /// assets/gui/arial and the "arial" material of assets/gui/test.
    font: Option<(Rc<crate::res::font::Font>, Rc<MaterialRes>)>,
    camera: Mat4,
    fov: f32,
    near: f32,
    far: f32,
    level: Option<Level>,
    free: Option<FreeFlight>,
    pause_cam: Option<FreeFlight>,
    paused: bool,
    anim_cam: Option<Rc<CameraAnimation>>,
    anim_t: f32,
    speed: f32,
    pub show_fps: bool,
    pub mouse_focus: bool,
    pub wireframe: bool,
    pub tessellation: bool,
    pub nv_dof: bool,
    pub dof: bool,
    pub env_values: HashMap<(u32, u32), Vec<f32>>,
    pub fps: f32,
    stats: Stats,
    size: Vec2,
    rng: u32,
    pub debug: bool,
    colliders: HashMap<usize, Vec<usize>>,
}

#[derive(Default)]
struct Stats {
    fps: f32,
    total: f32,
    frames: u32,
    min: f32,
    max: f32,
    runs: Vec<f32>,
}

impl Stats {
    fn reset(&mut self) {
        self.fps = 0.0;
        self.total = 0.0;
        self.frames = 0;
        self.min = 1000.0;
        self.max = 0.0;
    }
    fn update(&mut self, dt: f32) {
        let f = 1.0 / dt.max(1e-6);
        self.fps = f;
        self.total += f;
        self.frames += 1;
        self.min = self.min.min(f);
        self.max = self.max.max(f);
    }
    fn average(&self) -> f32 {
        if self.frames == 0 {
            0.0
        } else {
            self.total / self.frames as f32
        }
    }
}

struct Level {
    cave: usize,
    giant: usize,
    cinematic: [Option<usize>; 3],
    idle: [Option<usize>; 5],
    spawners: Vec<Spawner>,
    drones: Vec<MassDrone>,
    sounds: Vec<u32>,
    tree_fx: Option<usize>,
    atmosphere_fx: Option<usize>,
}

impl Game {
    pub fn new(debug: bool) -> Game {
        Game {
            state: State::Load0,
            next: Some(State::Load0),
            entered: Default::default(),
            t: 0.0,
            world: World::new(Rc::new(Physics::default())),
            fade: Fade::new(1.0),
            logo: None,
            logos: Vec::new(),
            font: None,
            camera: Mat4::IDENTITY,
            fov: std::f32::consts::FRAC_PI_4,
            near: 0.1,
            far: 10000.0,
            level: None,
            free: None,
            pause_cam: None,
            paused: true,
            anim_cam: None,
            anim_t: 0.0,
            speed: 1.0,
            show_fps: false,
            mouse_focus: true,
            wireframe: false,
            tessellation: true,
            nv_dof: false,
            dof: false,
            env_values: HashMap::new(),
            fps: 0.0,
            stats: Stats {
                min: 1000.0,
                ..Default::default()
            },
            size: Vec2::new(1280.0, 720.0),
            rng: 1,
            debug,
            colliders: HashMap::new(),
        }
    }

    fn switch(&mut self, s: State) {
        self.next = Some(s);
    }

    /// Lua's math.random() (msvcrt rand() / RAND_MAX in Lua 5.1).
    fn random(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(214013).wrapping_add(2531011);
        ((self.rng >> 16) & 0x7fff) as f32 / 32767.0
    }

    /// Boot's update: one frame.
    pub fn update(
        &mut self,
        gpu: &Gpu,
        res: &mut Resources,
        dt: f32,
        input: &Input,
        size: Vec2,
    ) -> Vec<GuiRect> {
        self.size = size;
        let mut gui = Vec::new();
        // GameStateManager:update
        if let Some(n) = self.next.take() {
            // Debug pause suspends the current benchmark run. Preserve its camera
            // time, level and statistics until the cinematic actually ends.
            let resuming = self.state == State::Pause && n == State::Play;
            if n != State::Pause {
                self.exit_state(gpu, res);
            }
            self.state = n;
            if !self.entered.contains(&n) {
                self.entered.insert(n);
                self.enter_once(gpu, res);
            }
            if !resuming {
                self.enter(gpu, res);
            }
        }
        match self.state {
            State::Load0 | State::Load1 | State::Load2 | State::Load3 => {
                self.update_load(gpu, res, dt, &mut gui)
            }
            State::Idle => self.update_idle(gpu, res, dt, input, &mut gui),
            State::Play => self.update_play(gpu, res, dt, input, &mut gui),
            State::Pause => {
                if input.pressed(Key::P) {
                    self.switch(State::Play);
                }
                if input.pressed(Key::O) {
                    self.paused = !self.paused;
                }
                if let Some(c) = &mut self.pause_cam {
                    c.update(dt, input, self.mouse_focus);
                    self.camera = c.pose;
                }
                let d = if self.paused { 0.0 } else { dt };
                self.world_update(gpu, res, d);
            }
        }
        // Boot.update
        if input.pressed(Key::Space) {
            self.mouse_focus = !self.mouse_focus;
        }
        if input.pressed(Key::F1) {
            self.wireframe = !self.wireframe;
        }
        if input.pressed(Key::F2) {
            self.tessellation = !self.tessellation;
        }
        if input.pressed(Key::F3) {
            self.nv_dof = !self.nv_dof;
        }
        gui
    }

    fn enter_once(&mut self, gpu: &Gpu, res: &mut Resources) {
        let (w, h) = (self.size.x, self.size.y);
        match self.state {
            State::Load0 => {
                self.t = 0.0;
                self.world = World::new(Rc::new(Physics::default()));
                // Global.camera: core/units/camera at the origin.
                self.camera = Mat4::IDENTITY;
                self.fov = std::f32::consts::FRAC_PI_4;
                self.logos = res.materials(gpu, "assets/gui/logos");
                // LoadLevel: the crystal at screen (0.925w, 0.135h), 50 units in.
                if let Some(c) = self.world.spawn_unit(
                    gpu,
                    res,
                    "units/loading_crystal/loading_crystal",
                    Mat4::IDENTITY,
                ) {
                    let p = self.screen_to_world(0.925 * w, 0.135 * h, 50.0);
                    if let Some(u) = self.world.unit_mut(c) {
                        u.pose = Mat4::from_translation(p);
                        u.animate(0.0);
                    }
                }
                let lw = 0.9 * w;
                self.logo = self
                    .logo_named("disclaimer_logo")
                    .map(|m| (m, [w / 2.0 - lw / 2.0, 0.1 * h], [lw, lw / 2.0], 255.0));
                self.fade = Fade::new(1.0);
                self.fade.ramp(255.0, 0.0);
                self.fade.ramp(0.0, 1.0);
            }
            State::Load1 | State::Load2 | State::Load3 => self.t = 0.0,
            State::Idle => {
                // FreeFlightCamera on a camera_mover unit.
                self.free = Some(FreeFlight {
                    pose: Mat4::IDENTITY,
                    speed: 5.0,
                });
                self.fade.ramp(255.0, 0.0);
                self.show_fps = false;
                self.load_font(gpu, res);
            }
            State::Play => {
                self.load_font(gpu, res);
                if let Some(d) = res.bundles.get(
                    kind::CAMERA_ANIMATION,
                    h64("units/cinematic_camera/cinematic_camera_dof"),
                ) {
                    self.anim_cam = CameraAnimation::parse(d).map(Rc::new);
                }
            }
            State::Pause => {
                self.pause_cam = Some(FreeFlight {
                    pose: self.camera,
                    speed: 5.0,
                });
            }
        }
    }

    /// The screen guis of IdleState and PlayState: material file assets/gui/test.
    fn load_font(&mut self, gpu: &Gpu, res: &mut Resources) {
        if self.font.is_some() {
            return;
        }
        let font = res
            .bundles
            .get_named(kind::font(), "assets/gui/arial")
            .and_then(crate::res::font::parse);
        let mat = res
            .materials(gpu, "assets/gui/test")
            .into_iter()
            .find(|m| m.mat.name == h32("arial"));
        if let (Some(f), Some(m)) = (font, mat) {
            self.font = Some((Rc::new(f), m));
        }
    }

    /// Gui.text on a screen gui docked right and top: `pos` is the baseline's
    /// left end from the top right corner, y up [I].
    fn gui_text(&self, gui: &mut Vec<GuiRect>, text: &str, size: f32, pos: Vec3) {
        let Some((font, mat)) = &self.font else {
            return;
        };
        let k = size / font.size;
        let mut x = self.size.x + pos.x;
        let base = self.size.y + pos.y;
        for c in text.chars() {
            let Some(g) = font.glyphs.get(&(c as u32)) else {
                continue;
            };
            let [gx, gy, gw, gh] = g.rect;
            // The glyph's top is offset[1] below the line's top, the baseline `base` below it.
            let top = base + (font.base - g.offset[1]) * k;
            gui.push(GuiRect {
                material: Some(mat.clone()),
                pos: [x + g.offset[0] * k, top - gh * k],
                size: [gw * k, gh * k],
                color: [255.0, 255.0, 255.0, 255.0],
                uv: [
                    gx / font.atlas[0],
                    gy / font.atlas[1],
                    (gx + gw) / font.atlas[0],
                    (gy + gh) / font.atlas[1],
                ],
                layer: pos.z,
            });
            x += g.advance * k;
        }
    }

    fn logo_named(&self, n: &str) -> Option<Rc<MaterialRes>> {
        self.logos.iter().find(|m| m.mat.name == h32(n)).cloned()
    }

    fn enter(&mut self, gpu: &Gpu, res: &mut Resources) {
        let (w, h) = (self.size.x, self.size.y);
        match self.state {
            State::Load1 => {
                let lw = 0.8 * w;
                self.logo = self
                    .logo_named("bitsquid_logo")
                    .map(|m| (m, [w / 2.0 - lw / 2.0, 0.4 * h], [lw, lw / 4.0], 0.0));
            }
            State::Load2 => {
                let lw = (0.8 * w).min(0.9 * h);
                self.logo = self
                    .logo_named("fatshark_logo")
                    .map(|m| (m, [w / 2.0 - lw / 2.0, 0.1 * h], [lw, lw], 0.0));
            }
            State::Idle => {
                self.fade.ramp(0.0, 1.0);
                if let Some(l) = &self.level {
                    let cave = l.cave;
                    if let Some(f) = &mut self.free {
                        f.pose = self.world.node_world(cave, "idle_camera_start");
                    }
                }
                self.level_enter_idle(gpu, res);
            }
            State::Play => {
                self.level_enter_play(gpu, res);
                self.anim_t = 0.0;
                self.fade.ramp(255.0, 0.0);
                self.stats.reset();
                self.dof = true;
            }
            State::Pause => {
                if let Some(c) = &mut self.pause_cam {
                    c.pose = self.camera;
                }
                self.paused = true;
            }
            _ => {}
        }
    }

    fn exit_state(&mut self, gpu: &Gpu, res: &mut Resources) {
        match self.state {
            State::Load0 | State::Load1 | State::Load2 => self.logo = None,
            State::Load3 => {
                // Destroy the loading world; build the benchmark world.
                self.logo = None;
                let physics = Rc::new(build_physics(gpu, res));
                self.world = World::new(physics);
                self.level = Some(self.spawn_level(gpu, res));
                self.fade = Fade::new(0.0);
            }
            State::Idle => self.level_exit_idle(),
            State::Play => {
                self.level_exit_play();
                self.stats.runs.push(self.stats.average());
                self.dof = false;
            }
            _ => {}
        }
    }

    fn screen_to_world(&self, x: f32, y: f32, depth: f32) -> Vec3 {
        let aspect = self.size.x / self.size.y;
        let v = View {
            camera: self.camera,
            fov: self.fov,
            near: self.near,
            far: self.far,
            time: 0.0,
            dt: 0.0,
        };
        let p = v.projection(aspect);
        let ndc_x = 2.0 * x / self.size.x - 1.0;
        let ndc_y = 2.0 * y / self.size.y - 1.0;
        // View-space point at forward distance `depth` (BitSquid: y forward).
        let vx = ndc_x * depth / p.x_axis.x;
        let vz = ndc_y * depth / p.z_axis.y;
        self.camera.transform_point3(Vec3::new(vx, depth, vz))
    }

    fn update_load(&mut self, gpu: &Gpu, res: &mut Resources, dt: f32, gui: &mut Vec<GuiRect>) {
        let dt = dt.min(0.01);
        let size = self.size;
        match self.state {
            State::Load0 => {
                if self.t >= 7.0 {
                    self.switch(State::Load1);
                } else if self.t >= 6.0 {
                    let p = (self.t - 6.0).min(1.0);
                    if let Some(l) = &mut self.logo {
                        l.3 = lerp(255.0, 0.0, p);
                    }
                }
            }
            State::Load1 | State::Load2 => {
                if self.t >= 4.0 {
                    self.switch(if self.state == State::Load1 {
                        State::Load2
                    } else {
                        State::Load3
                    });
                } else if self.t >= 3.0 {
                    let p = ((self.t - 3.0) / 1.0).min(1.0);
                    if let Some(l) = &mut self.logo {
                        l.3 = lerp(255.0, 0.0, p);
                    }
                } else {
                    let p = (self.t / 1.0).min(1.0);
                    if let Some(l) = &mut self.logo {
                        l.3 = lerp(0.0, 255.0, p);
                    }
                }
            }
            State::Load3 => {
                if self.t >= 1.0 {
                    self.switch(State::Idle);
                } else {
                    // packages/main is loaded (we load lazily): trigger once.
                    if self.t == 0.0 {
                        self.fade.ramp(255.0, 1.0);
                    }
                    self.t += dt;
                }
            }
            _ => {}
        }
        if let Some((m, pos, sz, a)) = &self.logo {
            gui.push(GuiRect {
                material: Some(m.clone()),
                pos: *pos,
                size: *sz,
                color: [*a, 255.0, 255.0, 255.0],
                uv: [0.0, 0.0, 1.0, 1.0],
                layer: 0.0,
            });
        }
        self.fade.update(dt, gui, size);
        self.world_update(gpu, res, dt);
        if self.state != State::Load3 {
            self.t += dt;
        }
    }

    fn world_update(&mut self, _gpu: &Gpu, res: &mut Resources, dt: f32) {
        let calls = self.world.update(dt);
        for (unit, class, func) in calls {
            self.callback(res, unit, class, func);
        }
    }

    /// Animation marker callbacks (unit data → Lua class functions).
    fn callback(&mut self, res: &Resources, unit: usize, class: &str, func: &str) {
        let w = &mut self.world;
        let at = |w: &World, node: &str| {
            Mat4::from_translation(w.node_world(unit, node).w_axis.truncate())
        };
        match (class, func) {
            ("AnimationCallbacks", "cb_cinematic_end") => self.switch(State::Idle),
            ("AnimationCallbacks", "cb_long_fade_to_black") => self.fade.ramp(255.0, 1.3),
            ("AnimationCallbacks", "cb_long_fade_from_black") => self.fade.ramp(0.0, 1.3),
            ("AnimationCallbacks", "cb_short_fade_to_black") => self.fade.ramp(255.0, 0.5),
            ("AnimationCallbacks", "cb_short_fade_from_black") => self.fade.ramp(0.0, 0.5),
            ("AnimationCallbacks", "cb_cut_to_black") => self.fade.ramp(255.0, 0.0),
            ("AnimationCallbacks", f) if f.starts_with("cb_spawn_mass_drones_path_") => {
                let n: usize = f[f.len() - 1..].parse().unwrap_or(1);
                if let Some(l) = &mut self.level
                    && let Some(s) = l.spawners.get_mut(n - 1)
                {
                    s.active = true;
                }
            }
            ("CinematicGiant", "cb_show_crystal") => {
                if let Some(u) = w.unit_mut(unit) {
                    u.set_group_visible("crystal", true);
                }
            }
            ("CinematicGiant", "cb_hide_crystal") => {
                if let Some(u) = w.unit_mut(unit) {
                    u.set_group_visible("crystal", false);
                }
            }
            ("CinematicGiant", "cb_hammer_impact_ground") => {
                let p = at(w, "e_impact_hammer");
                w.create_particles(res, "assets/fx/hammer_impact_ground", p);
            }
            ("CinematicGiant", f) => {
                let link = match f {
                    "cb_crystal_smoke" => Some(("assets/fx/crystal_smoke", "e_crystal_extract")),
                    "cb_dust_armpit_left" => Some(("assets/fx/armpit_left", "e_armpit_left")),
                    "cb_dust_armpit_right" => Some(("assets/fx/armpit_right", "e_armpit_right")),
                    "cb_dust_elbow_left" => Some(("assets/fx/elbow_left", "e_elbow_left")),
                    "cb_dust_elbow_right" => Some(("assets/fx/elbow_right", "e_elbow_right")),
                    "cb_dust_hip_left" => Some(("assets/fx/hip_left", "e_hip_left")),
                    "cb_dust_hip_right" => Some(("assets/fx/hip_right", "e_hip_right")),
                    "cb_dust_knee_left" => Some(("assets/fx/knee_left", "e_knee_left")),
                    "cb_dust_knee_right" => Some(("assets/fx/knee_right", "e_knee_right")),
                    "cb_left_hand_lift_bug" => Some(("assets/fx/giant_dust_palm", "e_left_palm")),
                    "cb_wake_up" => Some(("assets/fx/giant_dust_hand", "e_wrist_left")),
                    _ => None,
                };
                if let Some((fx, node)) = link {
                    w.create_particles_and_link(res, fx, unit, node);
                }
            }
            ("CinematicDrone", "cb_show") => {
                if let Some(u) = w.unit_mut(unit) {
                    u.set_group_visible("Test", true);
                }
            }
            ("CinematicDrone", "cb_hide") => {
                if let Some(u) = w.unit_mut(unit) {
                    u.set_group_visible("Test", false);
                }
            }
            ("CinematicDrone", "cb_squeeze") => {
                let p = at(w, "Hips");
                w.create_particles(res, "assets/fx/bug_die", p);
            }
            ("CinematicDrone", "cb_smack") => {
                let p = at(w, "Hips");
                w.create_particles(res, "assets/fx/bug_squash", p);
            }
            ("CinematicDrone", "cb_taunt") => {
                w.create_particles_and_link(res, "assets/fx/bug_taunt", unit, "InnerMouth");
            }
            ("CinematicDrone", "cb_land") => {
                let p = at(w, "Hips");
                w.create_particles(res, "assets/fx/bug_land", p);
            }
            ("CinematicDrone", "cb_roof_dust") => {
                let p = at(w, "Hips");
                w.create_particles(res, "assets/fx/bug_roof_dust", p);
            }
            ("IdleDrone", "cb_agr_idle_end") => {
                if self.random() <= 0.5 {
                    self.world.animation_event(unit, "agr_taunt_01");
                }
            }
            ("IdleDrone", "cb_taunt_end") => self.world.animation_event(unit, "agr_idle"),
            _ => {}
        }
    }

    fn spawn_level(&mut self, gpu: &Gpu, res: &mut Resources) -> Level {
        let w = &mut self.world;
        let mut cave = 0;
        for (i, u) in crate::app::LEVEL_UNITS.iter().enumerate() {
            let id = w.spawn_unit(gpu, res, u, Mat4::IDENTITY);
            if i == 0 {
                cave = id.unwrap_or(0);
            }
        }
        let giant = w
            .spawn_unit(gpu, res, "units/giant/giant", Mat4::IDENTITY)
            .unwrap_or(0);
        w.play_sound("assets/sounds/cave_ambience", true, None, None);
        w.play_sound(
            "assets/sounds/beach_waves_low",
            true,
            Some(100.0),
            Some(Vec3::new(10.0, -130.0, 8.0)),
        );
        let freq = [1.0f32; 5];
        let counts = [10u32, 8, 8, 5, 4];
        let spawners = (0..5)
            .map(|i| Spawner {
                path: i as u32 + 1,
                rate: 1.0 / freq[i],
                max: counts[i],
                t: 0.0,
                active: false,
                spawned: 0,
            })
            .collect();
        Level {
            cave,
            giant,
            cinematic: [None; 3],
            idle: [None; 5],
            spawners,
            drones: Vec::new(),
            sounds: Vec::new(),
            tree_fx: None,
            atmosphere_fx: None,
        }
    }

    fn spawn_effects(&mut self, res: &Resources) {
        let Some(l) = &mut self.level else { return };
        l.tree_fx =
            self.world
                .create_particles_and_link(res, "assets/fx/leafs", l.giant, "e_leafs");
        l.atmosphere_fx = self.world.create_particles(
            res,
            "assets/fx/atmosphere",
            Mat4::from_translation(Vec3::new(7.902, 0.0, 0.763)),
        );
    }

    fn destroy_effects(&mut self) {
        let Some(l) = &mut self.level else { return };
        if let Some(e) = l.tree_fx.take() {
            self.world.destroy_particles(e);
        }
        if let Some(e) = l.atmosphere_fx.take() {
            self.world.destroy_particles(e);
        }
    }

    fn level_enter_idle(&mut self, gpu: &Gpu, res: &mut Resources) {
        let Some(l) = &self.level else { return };
        let (cave, giant) = (l.cave, l.giant);
        // Level:_spawn_idle_drones
        let mut idle = [None; 5];
        for (i, slot) in idle.iter_mut().enumerate() {
            let pose = self
                .world
                .node_world(cave, &format!("spawn_drone_0{}", i + 1));
            let rot = Quat::from_mat4(&pose).normalize();
            let pos = pose.w_axis.truncate();
            *slot = self.world.spawn_unit(
                gpu,
                res,
                "units/drone/drone",
                Mat4::from_rotation_translation(rot, pos),
            );
            if let Some(d) = *slot {
                self.world.animation_event(d, "agr_idle");
            }
        }
        if let Some(l) = &mut self.level {
            l.idle = idle;
        }
        self.world.animation_event(giant, "idle");
        self.spawn_effects(res);
    }

    fn level_exit_idle(&mut self) {
        let Some(l) = &mut self.level else { return };
        let ids: Vec<usize> = l.idle.iter_mut().filter_map(|d| d.take()).collect();
        for d in ids {
            self.world.destroy_unit(d);
        }
        self.destroy_effects();
    }

    fn level_enter_play(&mut self, gpu: &Gpu, res: &mut Resources) {
        let Some(l) = &self.level else { return };
        let giant = l.giant;
        let snd = self
            .world
            .play_sound("assets/sounds/cinematic", true, None, None);
        let mut cin = [None; 3];
        for (i, slot) in cin.iter_mut().enumerate() {
            *slot = self.world.spawn_unit(
                gpu,
                res,
                "units/cinematic_drone/cinematic_drone",
                Mat4::IDENTITY,
            );
            if let Some(d) = *slot {
                self.world.animation_event(d, &format!("drone_0{}", i + 1));
            }
        }
        self.world.animation_event(giant, "cinematic");
        if let Some(l) = &mut self.level {
            l.sounds.push(snd);
            l.cinematic = cin;
            for s in &mut l.spawners {
                s.t = 0.0;
                s.active = false;
                s.spawned = 0;
            }
        }
        self.spawn_effects(res);
    }

    fn level_exit_play(&mut self) {
        let Some(l) = &mut self.level else { return };
        let sounds: Vec<u32> = l.sounds.drain(..).collect();
        let cin: Vec<usize> = l.cinematic.iter_mut().filter_map(|d| d.take()).collect();
        for d in &mut l.drones {
            d.marked = true;
        }
        for s in sounds {
            self.world.stop_sound(s);
        }
        for d in cin {
            self.world.destroy_unit(d);
        }
        self.destroy_effects();
    }

    /// Level:update — the drone manager and the spawners.
    fn level_update(&mut self, gpu: &Gpu, res: &mut Resources, dt: f32) {
        let Some(l) = &mut self.level else { return };
        let cave = l.cave;
        // DroneManager:_update_main
        let mut keep = Vec::new();
        let drones: Vec<MassDrone> = l.drones.drain(..).collect();
        for d in drones {
            if d.marked {
                self.world.destroy_unit(d.unit);
            } else {
                keep.push(d);
            }
        }
        for d in &keep {
            self.drone_physics(d.unit);
        }
        let positions: Vec<(usize, Vec3)> = keep
            .iter()
            .filter_map(|d| match self.world.get(d.unit, "position") {
                Some(DataValue::V(p)) => Some((d.unit, p)),
                _ => None,
            })
            .collect();
        for d in &keep {
            // Broadphase.query(pos, collision_size): every drone within 1.5, itself included.
            let Some(DataValue::V(p)) = self.world.get(d.unit, "position") else {
                continue;
            };
            let near: Vec<usize> = positions
                .iter()
                .filter(|(_, q)| q.distance(p) <= 1.5)
                .map(|(u, _)| *u)
                .collect();
            self.world
                .set(d.unit, "colliders", DataValue::N(near.len() as f32));
            self.colliders.insert(d.unit, near);
        }
        // DroneManager:_update_concurrent (jobs run after this, in the same frame)
        for d in &keep {
            self.drone_update(d.unit, dt);
        }
        if let Some(l) = &mut self.level {
            l.drones = keep;
        }
        // MassDroneSpawner:update
        let mut spawn = Vec::new();
        if let Some(l) = &mut self.level {
            for s in &mut l.spawners {
                if s.active {
                    if s.t >= s.rate {
                        spawn.push(s.path);
                        s.t = 0.0;
                        s.spawned += 1;
                        if s.spawned == s.max {
                            s.active = false;
                        }
                    }
                    s.t += dt;
                }
            }
        }
        for path in spawn {
            self.spawn_mass_drone(gpu, res, cave, path);
        }
    }

    /// MassDrone:init
    fn spawn_mass_drone(&mut self, gpu: &Gpu, res: &mut Resources, cave: usize, path: u32) {
        let pose = self.world.node_world(cave, &format!("path_0{path}_a"));
        let rot = Quat::from_mat4(&pose).normalize();
        let pos = pose.w_axis.truncate();
        let Some(d) = self.world.spawn_unit(
            gpu,
            res,
            "units/drone/drone",
            Mat4::from_rotation_translation(rot, pos),
        ) else {
            return;
        };
        let w = &mut self.world;
        w.set(d, "path_unit", DataValue::U(cave));
        w.set(d, "path_id", DataValue::N(path as f32));
        w.set(d, "path_node", DataValue::C('b'));
        w.set(d, "position", DataValue::V(pos));
        w.set(d, "rotation", DataValue::Q(rot));
        w.set(d, "current_state", DataValue::S("idle"));
        w.set(d, "ground_position", DataValue::V(Vec3::ZERO));
        w.set(d, "ground_normal", DataValue::V(Vec3::ZERO));
        w.set(d, "colliders", DataValue::N(0.0));
        if let Some(l) = &mut self.level {
            l.drones.push(MassDrone {
                unit: d,
                marked: false,
            });
        }
    }

    /// MassDrone:_update_physics — a ray down the drone's up axis to the statics.
    fn drone_physics(&mut self, d: usize) {
        let (Some(DataValue::V(pos)), Some(DataValue::Q(rot))) =
            (self.world.get(d, "position"), self.world.get(d, "rotation"))
        else {
            return;
        };
        let up = rot * Vec3::Z;
        if let Some((p, _, n)) = self.world.raycast_down(pos + up, -up, 100.0) {
            self.world.set(d, "ground_position", DataValue::V(p));
            self.world.set(d, "ground_normal", DataValue::V(n));
        }
    }

    fn dv(&self, d: usize, k: &'static str) -> Vec3 {
        match self.world.get(d, k) {
            Some(DataValue::V(v)) => v,
            _ => Vec3::ZERO,
        }
    }
    fn dq(&self, d: usize) -> Quat {
        match self.world.get(d, "rotation") {
            Some(DataValue::Q(q)) => q,
            _ => Quat::IDENTITY,
        }
    }
    fn local_pose(&self, d: usize) -> Mat4 {
        self.world.unit(d).map_or(Mat4::IDENTITY, |u| u.pose)
    }

    /// concurrent/drone.lua: Drone.update and its states.
    fn drone_update(&mut self, d: usize, dt: f32) {
        let state = match self.world.get(d, "current_state") {
            Some(DataValue::S(s)) => s,
            _ => return,
        };
        let new = match state {
            "idle" => Some("approach"),
            "approach" => {
                let path_node = self.path_node_pose(d).w_axis.truncate();
                let pos = self.dv(d, "position");
                if pos.distance(path_node) <= 1.0 {
                    Some("arrived")
                } else {
                    self.rotate_towards(d, path_node, dt);
                    let fwd = self.local_pose(d).y_axis.truncate();
                    self.move_dir(d, fwd, 4.0, dt);
                    self.align_to_ground(d, dt);
                    None
                }
            }
            "arrived" => {
                let c = match self.world.get(d, "path_node") {
                    Some(DataValue::C(c)) => c,
                    _ => 'b',
                };
                let n = (c as u8 + 1) as char;
                self.world.set(d, "path_node", DataValue::C(n));
                Some(if n == 'g' { "aggro_idle" } else { "approach" })
            }
            "aggro_idle" => {
                let target = self.path_node_world(d).w_axis.truncate();
                self.rotate_towards(d, target, dt);
                self.handle_colliders(d, dt);
                self.align_to_ground(d, dt);
                None
            }
            _ => None,
        };
        if let Some(n) = new {
            self.world.set(d, "current_state", DataValue::S(n));
            match n {
                "approach" => self.world.animation_event(d, "forward"),
                "aggro_idle" => self.world.animation_event(d, "agr_idle"),
                "idle" => self.world.animation_event(d, "idle"),
                _ => {}
            }
        }
        // DroneLocomotion.update_pose
        let pose = Mat4::from_rotation_translation(self.dq(d), self.dv(d, "position"));
        if let Some(u) = self.world.unit_mut(d) {
            u.pose = pose;
        }
    }

    fn path_node_name(&self, d: usize) -> String {
        let id = match self.world.get(d, "path_id") {
            Some(DataValue::N(n)) => n as u32,
            _ => 1,
        };
        let c = match self.world.get(d, "path_node") {
            Some(DataValue::C(c)) => c,
            _ => 'b',
        };
        format!("path_0{id}_{c}")
    }

    /// Unit.local_pose(path_unit, node) (approach uses the local pose).
    fn path_node_pose(&self, d: usize) -> Mat4 {
        let cave = match self.world.get(d, "path_unit") {
            Some(DataValue::U(u)) => u,
            _ => 0,
        };
        let name = self.path_node_name(d);
        self.world
            .unit(cave)
            .and_then(|u| u.node(&name).map(|n| u.local[n]))
            .unwrap_or(Mat4::IDENTITY)
    }

    fn path_node_world(&self, d: usize) -> Mat4 {
        let cave = match self.world.get(d, "path_unit") {
            Some(DataValue::U(u)) => u,
            _ => 0,
        };
        self.world.node_world(cave, &self.path_node_name(d))
    }

    fn rotate_towards(&mut self, d: usize, target: Vec3, dt: f32) {
        let dir = (target - self.dv(d, "position")).normalize_or_zero();
        let up = self.local_pose(d).z_axis.truncate();
        let want = quat_look(dir, up);
        let q = quat_lerp(self.dq(d), want, 10.0 * dt);
        self.world.set(d, "rotation", DataValue::Q(q));
    }

    fn move_dir(&mut self, d: usize, dir: Vec3, speed: f32, dt: f32) {
        let p = self.dv(d, "position") + dir * speed * dt;
        self.world.set(d, "position", DataValue::V(p));
    }

    fn align_to_ground(&mut self, d: usize, dt: f32) {
        let dt = dt.min(0.01);
        let pos = self.dv(d, "position");
        let ground = self.dv(d, "ground_position");
        self.world
            .set(d, "position", DataValue::V(pos.lerp(ground, 10.0 * dt)));
        let fwd = self.local_pose(d).y_axis.truncate();
        let want = quat_look(fwd, self.dv(d, "ground_normal"));
        let q = quat_lerp(self.dq(d), want, 10.0 * dt);
        self.world.set(d, "rotation", DataValue::Q(q));
    }

    fn handle_colliders(&mut self, d: usize, dt: f32) {
        let n = match self.world.get(d, "colliders") {
            Some(DataValue::N(n)) => n as usize,
            _ => 0,
        };
        if n <= 1 {
            return;
        }
        let pos = self.dv(d, "position");
        let pose = self.local_pose(d);
        let mut fwd = pose.y_axis.truncate();
        let mut should_move = false;
        for c in self.colliders.get(&d).cloned().unwrap_or_default() {
            if self.world.unit(c).is_none() {
                continue;
            }
            let cp = self.dv(c, "position");
            let dist = pos.distance(cp);
            if dist > 0.0 {
                should_move = true;
                fwd += (pos - cp) * (2.0 / (dist * dist));
            }
        }
        let mut f = fwd.normalize_or_zero();
        f.z = 0.0;
        let want = quat_look(f, pose.z_axis.truncate());
        let q = quat_lerp(self.dq(d), want, 2.0 * dt.min(0.01));
        self.world.set(d, "rotation", DataValue::Q(q));
        if should_move {
            self.move_dir(d, f, 0.25 * 4.0, dt);
        }
    }

    fn update_idle(
        &mut self,
        gpu: &Gpu,
        res: &mut Resources,
        dt: f32,
        input: &Input,
        gui: &mut Vec<GuiRect>,
    ) {
        self.stats.update(dt);
        if input.pressed(Key::Enter) {
            self.switch(State::Play);
        }
        if input.pressed(Key::F4) {
            self.show_fps = !self.show_fps;
        }
        // IdleState:_update_gui
        if self.show_fps {
            let runs = &self.stats.runs;
            let count = runs.len() as i32;
            let start = (count - 4).max(1);
            for i in start..=count {
                let y = ((start - i - 3) * 20) as f32;
                let avg = (runs[(i - 1) as usize] + 0.5).floor();
                self.gui_text(
                    gui,
                    &format!("Average FPS (run {i}): {avg}"),
                    18.0,
                    Vec3::new(-200.0, y, 0.0),
                );
            }
            let fps = (self.stats.fps + 0.5).floor();
            self.gui_text(
                gui,
                &format!("FPS: {fps}"),
                18.0,
                Vec3::new(-200.0, -20.0, 1.0),
            );
        }
        let size = self.size;
        self.fade.update(dt.min(0.01), gui, size);
        self.level_update(gpu, res, dt);
        if let Some(f) = &mut self.free {
            f.update(dt, input, self.mouse_focus);
            self.camera = f.pose;
            self.world.listener = f.pose;
        }
        self.fov = std::f32::consts::FRAC_PI_4;
        self.world_update(gpu, res, dt);
    }

    fn update_play(
        &mut self,
        gpu: &Gpu,
        res: &mut Resources,
        dt: f32,
        input: &Input,
        gui: &mut Vec<GuiRect>,
    ) {
        let dt = self.speed * dt;
        if self.debug {
            if input.pressed(Key::P) {
                self.switch(State::Pause);
            }
            if input.pressed(Key::PageUp) {
                self.speed += 0.1;
            }
            if input.pressed(Key::PageDown) {
                self.speed -= 0.1;
            }
        }
        if input.pressed(Key::Enter) {
            self.switch(State::Idle);
        }
        if input.pressed(Key::F4) {
            self.show_fps = !self.show_fps;
        }
        self.level_update(gpu, res, dt);
        self.stats.update(dt);
        // PlayState:_update_gui
        if self.show_fps {
            let fps = (self.stats.fps + 0.5).floor();
            let avg = (self.stats.average() + 0.5).floor();
            self.gui_text(
                gui,
                &format!("FPS: {fps}"),
                18.0,
                Vec3::new(-140.0, -20.0, 1.0),
            );
            self.gui_text(
                gui,
                &format!("Average FPS: {avg}"),
                18.0,
                Vec3::new(-140.0, -40.0, 1.0),
            );
        }
        let size = self.size;
        self.fade.update(dt, gui, size);
        self.animated_camera(dt);
        self.world_update(gpu, res, dt);
    }

    /// AnimatedCamera:update
    fn animated_camera(&mut self, dt: f32) {
        let Some(a) = self.anim_cam.clone() else {
            return;
        };
        let t = self.anim_t;
        let v = |n: &str| {
            a.bone(n)
                .map(|b| a.sample(b, t))
                .unwrap_or((Vec3::ZERO, Quat::IDENTITY, 0.0))
        };
        let (cp, cr, _) = v("Camera");
        self.camera = Mat4::from_rotation_translation(cr, cp);
        self.fov = v("Camera-lib").2;
        let (fp, _, _) = v("focus");
        let (ns, _, _) = v("focus_near_start");
        let (ne, _, _) = v("focus_near_end");
        let (fs, _, _) = v("focus_far_start");
        let (fe, _, _) = v("focus_far_end");
        let near_fade = (ns.x - ne.x).abs().max(0.01);
        let far_fade = (fs.x - fe.x).abs().max(0.01);
        let near_distance = (cp.distance(fp) - ns.x).max(0.0);
        let far_distance = cp.distance(fp) - fs.x;
        for (m, var, val) in [
            ("dof_near", "near", vec![near_distance, near_fade]),
            ("dof_far", "far", vec![far_distance, far_fade]),
            ("nv_dof_near", "near", vec![near_distance, near_fade]),
            ("nv_dof_far", "far", vec![far_distance, far_fade]),
        ] {
            self.env_values.insert((h32(m), h32(var)), val);
        }
        self.anim_t += dt;
        self.world.listener = Mat4::IDENTITY;
    }

    /// What to draw this frame.
    pub fn scene<'a>(
        &'a mut self,
        res: &mut Resources,
        gpu: &Gpu,
        gui: Vec<GuiRect>,
    ) -> (Scene<'a>, View) {
        let amount = if self.dof { 1.0 } else { 0.0 };
        self.env_values
            .insert((h32("dof_far"), h32("amount")), vec![amount]);
        self.env_values
            .insert((h32("nv_dof_far"), h32("amount")), vec![amount]);
        let view = View {
            camera: self.camera,
            fov: self.fov,
            near: self.near,
            far: self.far,
            time: self.world.time,
            dt: 0.0,
        };
        let pv = particles::View {
            camera_pos: self.camera.w_axis.truncate(),
            camera_forward: self.camera.y_axis.truncate(),
        };
        let mut parts = Vec::new();
        for e in self.world.effects.iter_mut().flatten() {
            e.sys.write_vertices(&pv, None);
            let mats = res.materials(gpu, &e.material_unit);
            let depth = (e.sys.pose.w_axis.truncate() - pv.camera_pos).dot(pv.camera_forward);
            for (vis, verts, count) in e.sys.batches() {
                if let Some(m) = mats.iter().find(|m| m.mat.name == vis.material) {
                    parts.push(ParticleDraw {
                        material: m.clone(),
                        vis: vis.clone(),
                        vertices: verts.to_vec(),
                        count,
                        depth,
                    });
                }
            }
        }
        let mut lights: Vec<Light> = Vec::new();
        for u in self.world.units.iter().flatten() {
            lights.extend(crate::app::unit_lights(u));
        }
        let scene = Scene {
            instances: self.world.units.iter().flatten().collect(),
            particles: parts,
            lights,
            gui,
            env_values: self.env_values.clone(),
        };
        (scene, view)
    }
}

/// The static actors of the level's units (PhysicsWorld "statics").
fn build_physics(gpu: &Gpu, res: &mut Resources) -> Physics {
    let mut p = Physics::default();
    for name in crate::app::LEVEL_UNITS {
        let Some(u) = res.unit(gpu, name) else {
            continue;
        };
        for a in &u.unit.actors {
            if a.node != h32("static") {
                continue;
            }
            for s in &a.shapes {
                if let Some((v, t)) = crate::physics::parse_nxs(&s.cooked) {
                    p.add_mesh(a.pose * s.pose, &v, &t);
                }
            }
        }
    }
    p.build();
    p
}
