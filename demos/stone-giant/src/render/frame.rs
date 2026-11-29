//! One frame as `core/rendering/renderer` describes it: the default layer config
//! (gbuffer, deferred_shading, skydome, tone_mapping, fog_apply, post_processing,
//! wireframe, transparent) with their resource generators.

use std::collections::HashMap;
use std::rc::Rc;

use glam::{Mat4, Vec3, Vec4};

use super::program::{PipeKey, Program, Programs, StageCode, log};
use super::tess::Tess;
use crate::gpu::{Arena, Gpu};
use crate::res::hash::h32;
use crate::res::sjson::Value;
use crate::scene::{GpuMesh, Instance, MaterialRes, UnitRes, semantic_of};
use crate::shader::dxbc::RdefCb;
use crate::shader::wgsl;

pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;
/// SHADOW_MAP targets (2048², depth only).
pub const SHADOW: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SHADOW_SIZE: u32 = 2048;

#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Camera pose: BitSquid axes, x right, y forward, z up.
    pub camera: Mat4,
    pub fov: f32,
    pub near: f32,
    pub far: f32,
    pub time: f32,
    pub dt: f32,
}

impl View {
    pub fn view(&self) -> Mat4 {
        self.camera.inverse()
    }
    /// The engine's projection in BitSquid axes, mapped to D3D clip space:
    /// x → x, z (up) → y, y (forward) → depth and w.
    pub fn projection(&self, aspect: f32) -> Mat4 {
        let ys = 1.0 / (self.fov * 0.5).tan();
        let xs = ys / aspect;
        let (n, f) = (self.near, self.far);
        let a = f / (f - n);
        Mat4::from_cols(
            Vec4::new(xs, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 0.0, a, 1.0),
            Vec4::new(0.0, ys, 0.0, 0.0),
            Vec4::new(0.0, 0.0, -n * a, 0.0),
        )
    }
}

#[derive(Clone, Debug)]
pub struct Light {
    pub position: Vec3,
    pub color: Vec3,
    pub falloff_start: f32,
    pub falloff_end: f32,
    /// 0 omni, 1 spot.
    pub kind: u32,
    pub pose: Mat4,
    /// Spot cone angle (radians).
    pub spot_angle: f32,
    /// Bit 0: casts shadows.
    pub flags: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub tessellation: bool,
    pub tri_size: f32,
    pub lighting: bool,
    pub nv_dof: bool,
    pub wireframe: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            tessellation: std::env::var_os("STONE_GIANT_NOTESS").is_none(),
            tri_size: 8.0,
            lighting: true,
            nv_dof: false,
            wireframe: false,
        }
    }
}

/// A screen rectangle drawn with a GUI material (logos, fades).
#[derive(Clone)]
pub struct GuiRect {
    pub material: Option<Rc<MaterialRes>>,
    /// Pixels from the bottom left (the Gui's y goes up).
    pub pos: [f32; 2],
    pub size: [f32; 2],
    /// Texture rectangle: u0, v0 (top left), u1, v1.
    pub uv: [f32; 4],
    /// (a, r, g, b) 0–255 like the scripts' Color.
    pub color: [f32; 4],
    pub layer: f32,
}

/// One particle cloud's billboards for this frame.
pub struct ParticleDraw {
    pub material: Rc<MaterialRes>,
    pub vis: crate::particles::Visualizer,
    pub vertices: Vec<u8>,
    pub count: u32,
    pub depth: f32,
}

pub struct Scene<'a> {
    pub instances: Vec<&'a Instance>,
    pub particles: Vec<ParticleDraw>,
    pub lights: Vec<Light>,
    pub gui: Vec<GuiRect>,
    /// Values set from script on the viewport's materials (dof_near "near" ...).
    pub env_values: HashMap<(u32, u32), Vec<f32>>,
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: [u32; 2],
}

/// A light's proxy draw, ready for its pass.
struct PreparedLight {
    pipe: wgpu::RenderPipeline,
    g0: wgpu::BindGroup,
    g1: wgpu::BindGroup,
    mesh: usize,
    count: u32,
    missing: bool,
}

/// What a :SHADOW_MAPPING light shader reads besides the light.
#[derive(Clone, Copy)]
enum ShadowConstants {
    None,
    /// world_to_shadow_map: texture space of the shadow map.
    Spot(Mat4),
    /// light_vector_to_shadow_map: depth = x + y / (largest axis of the light vector).
    Omni([f32; 3]),
}

/// One draw of a batch with one program.
struct Item<'a> {
    res: &'a UnitRes,
    mesh: usize,
    batch: usize,
    mat: Option<Rc<MaterialRes>>,
    prog: Rc<Program>,
    world: Mat4,
    skin: Option<Vec<Mat4>>,
    depth: f32,
    /// Tessellation slot (indirect draw index) once the compute work is recorded.
    tess_slot: Option<u32>,
}

pub struct Renderer {
    /// Shader → its WIREFRAME variant (F1).
    wire: HashMap<u32, u32>,
    pub config: Value,
    pub programs: Programs,
    targets: HashMap<String, Target>,
    size: [u32; 2],
    arena: Arena,
    tess: Tess,
    fs_tri: wgpu::Buffer,
    zero: wgpu::Buffer,
    pub env: Vec<Rc<MaterialRes>>,
    pub proxies: Option<Rc<UnitRes>>,
    /// The `shadow_map` and `shadow_map_cube` targets, made on first use.
    shadow_maps: Option<(wgpu::Texture, wgpu::Texture)>,
    pub settings: Settings,
    pub back_format: wgpu::TextureFormat,
    gui_material: Option<Rc<MaterialRes>>,
    pvb: wgpu::Buffer,
    pvb_data: Vec<u8>,
    corners: wgpu::Buffer,
    warned: std::cell::RefCell<std::collections::HashSet<String>>,
}

fn format_of(name: &str) -> wgpu::TextureFormat {
    use wgpu::TextureFormat as F;
    match name {
        "HDR_ACCUMULATION" => F::Rgba16Float,
        "DEPTH_STENCIL" => DEPTH,
        "R16F" => F::R16Float,
        "R32G32B32A32F" => F::Rgba32Float,
        "A8R8G8B8" => F::Bgra8Unorm,
        _ => F::Rgba8Unorm,
    }
}

fn mat_bytes(m: &Mat4) -> [f32; 16] {
    // HLSL column_major packing of BitSquid's row-vector matrices: the cbuffer
    // rows are glam's rows.
    m.transpose().to_cols_array()
}

impl Renderer {
    pub fn new(
        gpu: &Gpu,
        config: Value,
        programs: Programs,
        back_format: wgpu::TextureFormat,
    ) -> Self {
        use wgpu::util::DeviceExt;
        // The fullscreen triangle of FullscreenPass (0x4a3690): position, uv.
        let tri: [f32; 15] = [
            -1.0, -3.0, 0.0, 0.0, 2.0, 3.0, 1.0, 0.0, 2.0, 0.0, -1.0, 1.0, 0.0, 0.0, 0.0,
        ];
        let fs_tri = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fullscreen"),
                contents: bytemuck::cast_slice(&tri),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let zero = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("zero"),
            size: 64,
            usage: wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        });
        Renderer {
            wire: super::wireframe::WIREFRAME
                .iter()
                .map(|(a, b)| (h32(a), h32(b)))
                .collect(),
            config,
            programs,
            targets: HashMap::new(),
            size: [0, 0],
            arena: Arena::new(gpu, 32 << 20),
            tess: Tess::new(gpu),
            fs_tri,
            zero,
            env: Vec::new(),
            proxies: None,
            shadow_maps: None,
            settings: Settings::default(),
            back_format,
            gui_material: None,
            pvb: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("particle vertices"),
                size: 16 << 20,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            pvb_data: Vec::new(),
            corners: wgpu::util::DeviceExt::create_buffer_init(
                &gpu.device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("billboard corners"),
                    contents: bytemuck::cast_slice(&[
                        -1.0f32, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, 1.0,
                    ]),
                    usage: wgpu::BufferUsages::VERTEX,
                },
            ),
            warned: Default::default(),
        }
    }

    fn warn(&self, s: String) {
        if self.warned.borrow_mut().insert(s.clone()) {
            log(&s);
        }
    }

    pub fn resize(&mut self, gpu: &Gpu, w: u32, h: u32) {
        if self.size == [w, h] {
            return;
        }
        self.size = [w, h];
        self.targets.clear();
        let res = self.config.get("global_resources").object().to_vec();
        for (name, r) in res {
            if r.get("type").str() != Some("render_target") {
                continue;
            }
            let fmt = r.get("format").str().unwrap_or("R8G8B8A8");
            if fmt == "BUFFER_32F" || fmt == "SHADOW_MAP" {
                continue;
            }
            let scale = |k: &str| r.get(k).num().unwrap_or(1.0);
            let (tw, th) = if r.get("width").num().is_some() {
                (
                    r.get("width").num().unwrap() as u32,
                    r.get("height").num().unwrap() as u32,
                )
            } else {
                (
                    ((w as f32) * scale("w_scale")) as u32,
                    ((h as f32) * scale("h_scale")) as u32,
                )
            };
            let format = format_of(fmt);
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(&name),
                size: wgpu::Extent3d {
                    width: tw.max(1),
                    height: th.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor {
                aspect: if format.has_depth_aspect() {
                    wgpu::TextureAspect::DepthOnly
                } else {
                    wgpu::TextureAspect::All
                },
                ..Default::default()
            });
            self.targets.insert(
                name.clone(),
                Target {
                    texture,
                    view,
                    format,
                    size: [tw.max(1), th.max(1)],
                },
            );
        }
    }

    /// Every visible batch's passes for context `ctx`, by layer. `v` is the view
    /// the depth sort uses.
    fn build_items<'a>(
        &self,
        gpu: &Gpu,
        scene: &Scene<'a>,
        ctx: u32,
        v: Mat4,
        wire: bool,
    ) -> HashMap<u32, Vec<Item<'a>>> {
        let mut items: HashMap<u32, Vec<Item<'a>>> = HashMap::new();
        for inst in &scene.instances {
            let inst: &'a Instance = inst;
            if !inst.alive {
                continue;
            }
            let res: &'a UnitRes = &inst.res;
            for (mi, mesh_inst) in res.unit.instances.iter().enumerate() {
                if !inst.visible.get(mi).copied().unwrap_or(true) {
                    continue;
                }
                // Mesh flag bit 1: casts shadows (crystal_torch, grass and the
                // cave shell have only bit 0).
                if ctx == h32("shadow_caster") && mesh_inst.flags & 2 == 0 {
                    continue;
                }
                let Some(m) = res.unit.instance_mesh(mesh_inst) else {
                    continue;
                };
                let mesh = &res.unit.meshes[m];
                let world = inst
                    .world
                    .get(mesh_inst.node as usize)
                    .copied()
                    .unwrap_or(Mat4::IDENTITY);
                let skin = res
                    .unit
                    .instance_skin(mesh_inst)
                    .map(|s| &res.unit.skins[s])
                    .map(|s| {
                        s.nodes
                            .iter()
                            .zip(&s.inv_bind)
                            .map(|(&n, ib)| {
                                world.inverse()
                                    * inst
                                        .world
                                        .get(n as usize)
                                        .copied()
                                        .unwrap_or(Mat4::IDENTITY)
                                    * *ib
                            })
                            .collect::<Vec<_>>()
                    });
                let c = Vec3::from_slice(&mesh.bounds[0..3])
                    .lerp(Vec3::from_slice(&mesh.bounds[3..6]), 0.5);
                let wc = world.transform_point3(c);
                let depth = (v.transform_point3(wc)).y;
                for (bi, _) in mesh.batches.iter().enumerate() {
                    let mat = res.batch_materials[m][bi].clone();
                    let Some(mt) = &mat else { continue };
                    let shader = if wire {
                        self.wire
                            .get(&mt.mat.shader)
                            .copied()
                            .unwrap_or(mt.mat.shader)
                    } else {
                        mt.mat.shader
                    };
                    for prog in self.programs.passes(gpu, shader, ctx) {
                        let layer = prog.layers.first().copied().unwrap_or(0);
                        items.entry(layer).or_default().push(Item {
                            res,
                            mesh: m,
                            batch: bi,
                            mat: mat.clone(),
                            prog,
                            world,
                            skin: skin.clone(),
                            depth,
                            tess_slot: None,
                        });
                    }
                }
            }
        }
        items
    }

    fn env_material(&self, name: &str) -> Option<Rc<MaterialRes>> {
        let h = h32(name);
        self.env.iter().find(|m| m.mat.name == h).cloned()
    }

    /// Renders one frame into `back` (the swapchain or an offscreen target).
    pub fn render(&mut self, gpu: &Gpu, scene: &Scene, view: &View, back: &wgpu::TextureView) {
        self.arena.reset();
        self.tess.reset(gpu);
        self.pvb_data.clear();
        let [w, h] = self.size;
        let aspect = w as f32 / h.max(1) as f32;
        let v = view.view();
        let p = view.projection(aspect);
        let vp = p * v;
        let globals = Globals {
            view: *view,
            v,
            p,
            vp,
            size: [w as f32, h as f32],
            settings: self.settings,
        };

        // Draw items per layer.
        let mut items = self.build_items(gpu, scene, h32("default"), v, self.settings.wireframe);

        let mut enc = gpu.device.create_command_encoder(&Default::default());

        // Tessellation work for every tessellated item, before any render pass.
        for list in items.values_mut() {
            for it in list.iter_mut() {
                if it.prog.tessellated() {
                    it.tess_slot = self.record_tess(gpu, &mut enc, it, &globals);
                }
            }
        }

        let layers = self
            .config
            .get("layer_configs")
            .get("default")
            .array()
            .to_vec();
        let mut first = true;
        for layer in &layers {
            let name = layer.get("name").str().unwrap_or("");
            if let Some(g) = layer.get("resource_generator").str() {
                let mods = self
                    .config
                    .get("resource_generators")
                    .get(g)
                    .get("modifiers")
                    .array()
                    .to_vec();
                self.run_modifiers(gpu, &mut enc, &mods, &globals, scene, back);
            }
            let rts_p: Vec<String> = layer
                .get("render_targets")
                .str()
                .unwrap_or("")
                .split_whitespace()
                .map(String::from)
                .collect();
            self.draw_particles(
                gpu,
                &mut enc,
                scene,
                h32(name),
                &rts_p,
                layer.get("depth_stencil_target").str(),
                &globals,
                back,
            );
            let list = items.get_mut(&h32(name));
            let rts: Vec<String> = layer
                .get("render_targets")
                .str()
                .unwrap_or("")
                .split_whitespace()
                .map(String::from)
                .collect();
            let ds = layer.get("depth_stencil_target").str();
            if first {
                // Start of the viewport: clear the gbuffer and depth.
                self.clear(&mut enc, &rts, ds, back);
                first = false;
            }
            let Some(list) = list else { continue };
            if list.is_empty() {
                continue;
            }
            match layer.get("sort").str() {
                Some("FRONT_BACK") => list.sort_by(|a, b| a.depth.total_cmp(&b.depth)),
                Some("BACK_FRONT") => list.sort_by(|a, b| b.depth.total_cmp(&a.depth)),
                _ => {}
            }
            self.draw_layer(gpu, &mut enc, list, &rts, ds, &globals, back, None);
        }
        if !scene.gui.is_empty() {
            self.draw_gui(gpu, &mut enc, &scene.gui, &globals, back);
        }
        if let Some(t) = std::env::var("STONE_GIANT_SHOW")
            .ok()
            .filter(|t| self.targets.contains_key(t))
        {
            let m = Value::Object(vec![
                ("input".into(), Value::Str(t)),
                ("output".into(), Value::Str("back_buffer".into())),
                ("shader".into(), Value::Str("copy".into())),
                ("type".into(), Value::Str("fullscreen_pass".into())),
            ]);
            self.fullscreen(gpu, &mut enc, &m, &globals, scene, back);
        }
        self.arena.upload(gpu);
        self.tess.upload(gpu);
        if !self.pvb_data.is_empty() {
            gpu.queue.write_buffer(&self.pvb, 0, &self.pvb_data);
        }
        gpu.queue.submit([enc.finish()]);
    }

    fn view_of<'a>(
        &'a self,
        name: &str,
        back: &'a wgpu::TextureView,
    ) -> Option<&'a wgpu::TextureView> {
        if name == "back_buffer" {
            Some(back)
        } else {
            self.targets.get(name).map(|t| &t.view)
        }
    }

    fn format_of_target(&self, name: &str) -> wgpu::TextureFormat {
        if name == "back_buffer" {
            self.back_format
        } else {
            self.targets
                .get(name)
                .map_or(self.back_format, |t| t.format)
        }
    }

    fn clear(
        &self,
        enc: &mut wgpu::CommandEncoder,
        rts: &[String],
        ds: Option<&str>,
        back: &wgpu::TextureView,
    ) {
        let atts: Vec<Option<wgpu::RenderPassColorAttachment>> = rts
            .iter()
            .filter_map(|n| self.view_of(n, back))
            .map(|v| {
                Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(
                            if std::env::var_os("STONE_GIANT_RED").is_some() {
                                wgpu::Color::RED
                            } else {
                                wgpu::Color::TRANSPARENT
                            },
                        ),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let dv = self.depth_view(ds);
        let depth = dv.as_ref().map(|v| wgpu::RenderPassDepthStencilAttachment {
            view: v,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(0),
                store: wgpu::StoreOp::Store,
            }),
        });
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear"),
            color_attachments: &atts,
            depth_stencil_attachment: depth,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }));
    }

    fn depth_view(&self, ds: Option<&str>) -> Option<wgpu::TextureView> {
        let t = self.targets.get(ds?)?;
        Some(t.texture.create_view(&Default::default()))
    }

    /// Constant buffer bytes for one RDEF cbuffer, filled by variable name.
    fn cbuffer(&self, cb: &RdefCb, look: &dyn Fn(&str) -> Option<Vec<f32>>, prog: u32) -> Vec<u8> {
        let size = (cb.size as usize).next_multiple_of(16).max(16);
        let mut b = vec![0u8; size];
        for var in &cb.vars {
            let vals = match look(&var.name) {
                Some(v) => v,
                None => {
                    self.warn(format!(
                        "program {prog:08x} cbuffer {} {:?}: no value for {}",
                        cb.name,
                        cb.vars.iter().map(|v| &v.name).collect::<Vec<_>>(),
                        var.name
                    ));
                    continue;
                }
            };
            let o = var.offset as usize;
            let n = (var.size as usize / 4).min(vals.len());
            for (i, f) in vals.iter().take(n).enumerate() {
                if o + 4 * i + 4 <= size {
                    b[o + 4 * i..o + 4 * i + 4].copy_from_slice(&f.to_le_bytes());
                }
            }
        }
        b
    }

    /// Bind group entries of one stage, resolving resources by their RDEF names.
    fn stage_group(
        &mut self,
        gpu: &Gpu,
        layout: &wgpu::BindGroupLayout,
        stage: &StageCode,
        prog: &Program,
        look: &dyn Fn(&str) -> Option<Vec<f32>>,
        tex: &dyn Fn(&str) -> Option<(wgpu::TextureView, bool)>,
    ) -> Option<wgpu::BindGroup> {
        let sh = &stage.shader;
        let mut offsets = Vec::new();
        for &(slot, _) in &stage.reflect.cbuffers {
            let bind = sh.rdef.binds.iter().find(|b| b.ty == 0 && b.slot == slot)?;
            let cb = sh.rdef.cbs.iter().find(|c| c.name == bind.name)?;
            let bytes = self.cbuffer(cb, look, prog.name);
            let o = self.arena.push(&bytes)?;
            offsets.push((slot, o, bytes.len() as u64));
        }
        let mut views = Vec::new();
        for &(slot, _) in &stage.reflect.textures {
            let name = sh
                .rdef
                .binds
                .iter()
                .find(|b| b.ty == 2 && b.slot == slot)
                .map(|b| b.name.clone())
                .unwrap_or_default();
            let srgb = prog
                .samplers
                .iter()
                .find(|s| s.0 == h32(&name))
                .is_some_and(|s| {
                    s.1.iter()
                        .any(|x| x.0 == crate::res::shaderlib::rs::SRGB && x.1 != 0)
                });
            let v = match tex(&name) {
                Some((v, _)) => v,
                None => {
                    self.warn(format!("texture {name} not bound"));
                    return None;
                }
            };
            let _ = srgb;
            views.push((slot, v));
        }
        let mut samplers = Vec::new();
        for &(slot, _) in &stage.reflect.samplers {
            let name = sh
                .rdef
                .binds
                .iter()
                .find(|b| b.ty == 3 && b.slot == slot)
                .map(|b| b.name.clone())
                .unwrap_or_default();
            let states = prog
                .samplers
                .iter()
                .find(|s| s.0 == h32(&name))
                .map(|s| s.1.clone())
                .unwrap_or_default();
            samplers.push((slot, gpu.sampler(&states)));
        }
        let mut entries = Vec::new();
        for (slot, o, n) in &offsets {
            entries.push(wgpu::BindGroupEntry {
                binding: wgsl::CB_BASE + slot,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.arena.buffer,
                    offset: *o,
                    size: std::num::NonZero::new(*n),
                }),
            });
        }
        for (slot, v) in &views {
            entries.push(wgpu::BindGroupEntry {
                binding: wgsl::TEX_BASE + slot,
                resource: wgpu::BindingResource::TextureView(v),
            });
        }
        for (slot, s) in &samplers {
            entries.push(wgpu::BindGroupEntry {
                binding: wgsl::SAMP_BASE + slot,
                resource: wgpu::BindingResource::Sampler(s),
            });
        }
        Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout,
            entries: &entries,
        }))
    }

    fn item_lookup<'b>(
        &'b self,
        it: &'b Item,
        g: &'b Globals,
    ) -> impl Fn(&str) -> Option<Vec<f32>> + 'b {
        move |name: &str| {
            if let Some(v) = g.lookup(name) {
                return Some(v);
            }
            match name {
                "world" => return Some(mat_bytes(&it.world).to_vec()),
                "world_view_proj" => return Some(mat_bytes(&(g.vp * it.world)).to_vec()),
                "view_proj" => return Some(mat_bytes(&g.vp).to_vec()),
                "view" => return Some(mat_bytes(&g.v).to_vec()),
                "proj" => return Some(mat_bytes(&g.p).to_vec()),
                "bones" => {
                    let mut out = Vec::new();
                    if let Some(s) = &it.skin {
                        for m in s.iter().take(100) {
                            out.extend_from_slice(&mat_bytes(m));
                        }
                    }
                    return Some(out);
                }
                _ => {}
            }
            it.mat.as_ref().and_then(|m| m.mat.floats(h32(name)))
        }
    }

    fn item_textures<'b>(
        &'b self,
        it: &'b Item,
    ) -> impl Fn(&str) -> Option<(wgpu::TextureView, bool)> + 'b {
        move |name: &str| {
            let h = h32(name);
            let m = it.mat.as_ref()?;
            let srgb = it.prog.samplers.iter().find(|s| s.0 == h).is_some_and(|s| {
                s.1.iter()
                    .any(|x| x.0 == crate::res::shaderlib::rs::SRGB && x.1 != 0)
            });
            let t = m.textures.iter().find(|t| t.0 == h)?;
            let v = if srgb {
                t.1.srgb.clone().unwrap_or_else(|| t.1.view.clone())
            } else {
                t.1.view.clone()
            };
            Some((v, srgb))
        }
    }

    /// Vertex buffer layouts for a mesh, matching the VS inputs by semantic.
    fn vertex_layout(
        stage: &StageCode,
        mesh: &GpuMesh,
    ) -> (Vec<Option<wgpu::VertexBufferLayout<'static>>>, bool) {
        let mut attrs = Vec::new();
        let mut missing = Vec::new();
        for (reg, sem, idx, _ctype, _mask) in &stage.reflect.inputs {
            let fmt_of = |f: u32| match f {
                0 => wgpu::VertexFormat::Float32,
                1 => wgpu::VertexFormat::Float32x2,
                2 => wgpu::VertexFormat::Float32x3,
                3 => wgpu::VertexFormat::Float32x4,
                _ => wgpu::VertexFormat::Unorm8x4,
            };
            match semantic_of(sem).and_then(|s| mesh.element(s, *idx)) {
                Some((off, f)) => attrs.push(wgpu::VertexAttribute {
                    format: fmt_of(f),
                    offset: off as u64,
                    shader_location: *reg,
                }),
                None => missing.push(wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x4,
                    offset: 0,
                    shader_location: *reg,
                }),
            }
        }
        let a: &'static [wgpu::VertexAttribute] = Box::leak(attrs.into_boxed_slice());
        let mut v = vec![Some(wgpu::VertexBufferLayout {
            array_stride: mesh.stride as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: a,
        })];
        let has_missing = !missing.is_empty();
        if has_missing {
            let m: &'static [wgpu::VertexAttribute] = Box::leak(missing.into_boxed_slice());
            v.push(Some(wgpu::VertexBufferLayout {
                array_stride: 0,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: m,
            }));
        }
        (v, has_missing)
    }

    fn record_tess(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        it: &Item,
        g: &Globals,
    ) -> Option<u32> {
        let prog = it.prog.clone();
        let mesh = &it.res.meshes[it.mesh];
        let batch = &it.res.unit.meshes[it.mesh].batches[it.batch];
        let vs = prog.vs_buf.as_ref()?;
        let hs = prog.hs.as_ref()?;
        let look = self.item_lookup(it, g);
        let texs = self.item_textures(it);
        let vs_pipe = prog.compute(gpu, 0)?;
        let hs_pipe = prog.compute(gpu, 1)?;
        let look_ptr: &dyn Fn(&str) -> Option<Vec<f32>> = &look;
        let tex_ptr: &dyn Fn(&str) -> Option<(wgpu::TextureView, bool)> = &texs;
        // Safety of borrows: the closures borrow self immutably; stage_group needs
        // &mut self for the arena, so build the values first.
        let vs_group = {
            let vals = collect_lookup(&vs.shader.rdef.cbs, look_ptr);
            let tv = collect_tex(&vs.shader, tex_ptr);
            drop(look);
            drop(texs);
            self.stage_group_owned(
                gpu,
                &vs_pipe.get_bind_group_layout(0),
                vs,
                &prog,
                &vals,
                &tv,
            )?
        };
        let look = self.item_lookup(it, g);
        let texs = self.item_textures(it);
        let hs_vals = collect_lookup(&hs.shader.rdef.cbs, &look);
        let hs_tv = collect_tex(&hs.shader, &texs);
        drop(look);
        drop(texs);
        let hs_group = self.stage_group_owned(
            gpu,
            &hs_pipe.get_bind_group_layout(0),
            hs,
            &prog,
            &hs_vals,
            &hs_tv,
        )?;
        self.tess.record(
            gpu,
            enc,
            &prog,
            mesh,
            batch.first_tri,
            batch.tris,
            &vs_pipe,
            &vs_group,
            &hs_pipe,
            &hs_group,
        )
    }

    fn stage_group_owned(
        &mut self,
        gpu: &Gpu,
        layout: &wgpu::BindGroupLayout,
        stage: &StageCode,
        prog: &Program,
        vals: &HashMap<String, Vec<f32>>,
        tv: &HashMap<String, (wgpu::TextureView, bool)>,
    ) -> Option<wgpu::BindGroup> {
        let look = |n: &str| vals.get(n).cloned();
        let tex = |n: &str| tv.get(n).cloned();
        self.stage_group(gpu, layout, stage, prog, &look, &tex)
    }

    fn draw_layer(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        list: &[Item],
        rts: &[String],
        ds: Option<&str>,
        g: &Globals,
        back: &wgpu::TextureView,
        // A shadow map to clear and draw depth into instead of `ds`.
        shadow: Option<&wgpu::TextureView>,
    ) {
        let colors: Vec<wgpu::TextureFormat> =
            rts.iter().map(|n| self.format_of_target(n)).collect();
        let depth_format = if shadow.is_some() {
            Some(SHADOW)
        } else {
            ds.map(|_| DEPTH)
        };
        // Prepare every draw (pipelines, bind groups) before opening the pass.
        struct Prepared {
            pipe: wgpu::RenderPipeline,
            groups: Vec<(u32, wgpu::BindGroup)>,
            mesh: usize,
            first: u32,
            count: u32,
            res: *const UnitRes,
            missing: bool,
            tess: Option<u32>,
        }
        let mut prepared = Vec::new();
        for it in list {
            let prog = it.prog.clone();
            let tess = it.tess_slot.is_some();
            if prog.tessellated() && !tess {
                continue;
            }
            let mesh = &it.res.meshes[it.mesh];
            let batch = &it.res.unit.meshes[it.mesh].batches[it.batch];
            let (vertex, missing, vstage) = if tess {
                (Vec::new(), false, prog.ds.as_ref())
            } else {
                let Some(vs) = prog.vs.as_ref() else { continue };
                let (v, m) = Self::vertex_layout(vs, mesh);
                (v, m, Some(vs))
            };
            let Some(vstage) = vstage else { continue };
            let key = PipeKey {
                vertex,
                colors: colors.clone(),
                depth: depth_format,
                tess,
                wireframe: false,
                topology: wgpu::PrimitiveTopology::TriangleList,
            };
            let pipe = prog.pipeline(gpu, &key);
            let look = self.item_lookup(it, g);
            let texs = self.item_textures(it);
            let vvals = collect_lookup(&vstage.shader.rdef.cbs, &look);
            let vtex = collect_tex(&vstage.shader, &texs);
            let (pvals, ptex) = match &prog.ps {
                Some(ps) => (
                    collect_lookup(&ps.shader.rdef.cbs, &look),
                    collect_tex(&ps.shader, &texs),
                ),
                None => Default::default(),
            };
            drop(look);
            drop(texs);
            let mut groups = Vec::new();
            let Some(g0) = self.stage_group_owned(
                gpu,
                &pipe.get_bind_group_layout(0),
                vstage,
                &prog,
                &vvals,
                &vtex,
            ) else {
                continue;
            };
            groups.push((0, g0));
            if let Some(ps) = &prog.ps
                && (!ps.reflect.cbuffers.is_empty()
                    || !ps.reflect.textures.is_empty()
                    || !ps.reflect.samplers.is_empty())
            {
                let Some(g1) = self.stage_group_owned(
                    gpu,
                    &pipe.get_bind_group_layout(1),
                    ps,
                    &prog,
                    &pvals,
                    &ptex,
                ) else {
                    continue;
                };
                groups.push((1, g1));
            }
            if let Some(slot) = it.tess_slot {
                groups.push((
                    wgsl::TESS_GROUP,
                    self.tess
                        .ds_group(gpu, &pipe.get_bind_group_layout(wgsl::TESS_GROUP), slot),
                ));
            }
            prepared.push(Prepared {
                pipe,
                groups,
                mesh: it.mesh,
                first: batch.first_tri * 3,
                count: batch.tris * 3,
                res: it.res as *const UnitRes,
                missing,
                tess: it.tess_slot,
            });
        }
        let depth_view = match shadow {
            Some(v) => Some(v.clone()),
            None => self.depth_view(ds),
        };
        let atts: Vec<Option<wgpu::RenderPassColorAttachment>> = rts
            .iter()
            .filter_map(|n| self.view_of(n, back))
            .map(|v| {
                Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(if shadow.is_some() { "shadow" } else { "layer" }),
            color_attachments: &atts,
            depth_stencil_attachment: depth_view.as_ref().map(|v| {
                wgpu::RenderPassDepthStencilAttachment {
                    view: v,
                    depth_ops: Some(wgpu::Operations {
                        load: if shadow.is_some() {
                            wgpu::LoadOp::Clear(1.0)
                        } else {
                            wgpu::LoadOp::Load
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: shadow.is_none().then_some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                }
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for p in &prepared {
            pass.set_pipeline(&p.pipe);
            for (i, g) in &p.groups {
                pass.set_bind_group(*i, g, &[]);
            }
            // SAFETY: `res` points into an Rc<UnitRes> held by the scene for the frame.
            let res = unsafe { &*p.res };
            if let Some(slot) = p.tess {
                pass.set_index_buffer(
                    self.tess.index_buffer().slice(..),
                    wgpu::IndexFormat::Uint32,
                );
                pass.draw_indexed_indirect(self.tess.indirect_buffer(), slot as u64 * 20);
            } else {
                let mesh = &res.meshes[p.mesh];
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                if p.missing {
                    pass.set_vertex_buffer(1, self.zero.slice(..));
                }
                pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(p.first..p.first + p.count, 0, 0..1);
            }
        }
    }

    fn run_modifiers(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        mods: &[Value],
        g: &Globals,
        scene: &Scene,
        back: &wgpu::TextureView,
    ) {
        for m in mods {
            match m.get("type").str() {
                Some("fullscreen_pass") => self.fullscreen(gpu, enc, m, g, scene, back),
                Some("dynamic_branch") => {
                    let rs = m.get("render_settings");
                    let mut ok = true;
                    for (k, v) in rs.object() {
                        let cur = match k.as_str() {
                            "lighting" => self.settings.lighting,
                            "nv_dof" => self.settings.nv_dof,
                            _ => false,
                        };
                        if v.bool() != Some(cur) {
                            ok = false;
                        }
                    }
                    let list = if ok {
                        m.get("pass_modifiers")
                    } else {
                        m.get("fail_modifiers")
                    };
                    let list = list.array().to_vec();
                    self.run_modifiers(gpu, enc, &list, g, scene, back);
                }
                Some("deferred_shading") => self.deferred(gpu, enc, m, g, scene, back),
                Some(t) => self.warn(format!("modifier {t} not done")),
                None => {}
            }
        }
    }

    fn shader_program(&self, gpu: &Gpu, shader: &str) -> Option<Rc<Program>> {
        self.programs
            .passes(gpu, h32(shader), h32("default"))
            .into_iter()
            .next()
    }

    fn fullscreen(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        m: &Value,
        g: &Globals,
        scene: &Scene,
        back: &wgpu::TextureView,
    ) {
        let (prog, mat) = if let Some(s) = m.get("shader").str() {
            (self.shader_program(gpu, s), None)
        } else if let Some(mn) = m.get("material").str() {
            let mat = self.env_material(mn);
            (
                mat.as_ref().and_then(|mt| {
                    self.programs
                        .passes(gpu, mt.mat.shader, h32("default"))
                        .into_iter()
                        .next()
                }),
                mat,
            )
        } else {
            (None, None)
        };
        let Some(prog) = prog else {
            self.warn(format!("fullscreen pass without program: {m:?}"));
            return;
        };
        let inputs: Vec<String> = m
            .get("input")
            .str()
            .unwrap_or("")
            .split_whitespace()
            .map(String::from)
            .collect();
        let outputs: Vec<String> = m
            .get("output")
            .str()
            .unwrap_or("")
            .split_whitespace()
            .map(String::from)
            .collect();
        if outputs
            .iter()
            .any(|o| o != "back_buffer" && !self.targets.contains_key(o))
        {
            self.warn(format!("fullscreen pass output missing: {outputs:?}"));
            return;
        }
        let mut vals: HashMap<String, Vec<f32>> = HashMap::new();
        let mut texs: HashMap<String, (wgpu::TextureView, bool)> = HashMap::new();
        for (i, n) in inputs.iter().enumerate() {
            if let Some(t) = self.targets.get(n) {
                texs.insert(format!("input_texture{i}"), (t.view.clone(), false));
                vals.insert(
                    format!("input_texture{i}_size"),
                    vec![t.size[0] as f32, t.size[1] as f32],
                );
                vals.insert(
                    format!("inv_input_texture{i}_size"),
                    vec![1.0 / t.size[0] as f32, 1.0 / t.size[1] as f32],
                );
            }
        }
        for (n, t) in &self.targets {
            texs.entry(n.clone()).or_insert((t.view.clone(), false));
        }
        vals.insert(
            "world_view_proj".into(),
            mat_bytes(&Mat4::IDENTITY).to_vec(),
        );
        vals.insert("world".into(), mat_bytes(&Mat4::IDENTITY).to_vec());
        let colors: Vec<wgpu::TextureFormat> =
            outputs.iter().map(|n| self.format_of_target(n)).collect();
        let Some(vs) = prog.vs.as_ref() else { return };
        let vertex = vec![Some(wgpu::VertexBufferLayout {
            array_stride: 20,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x3,
                    offset: 0,
                    shader_location: 0,
                },
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 12,
                    shader_location: 1,
                },
            ],
        })];
        // Input registers other than 0/1 are not fed by the fullscreen triangle.
        let _ = vs;
        let key = PipeKey {
            vertex,
            colors,
            depth: None,
            tess: false,
            wireframe: false,
            topology: wgpu::PrimitiveTopology::TriangleList,
        };
        let pipe = prog.pipeline(gpu, &key);
        let gl = |n: &str| {
            g.lookup(n).or_else(|| vals.get(n).cloned()).or_else(|| {
                let mt = mat.as_ref()?;
                let h = h32(n);
                scene
                    .env_values
                    .get(&(mt.mat.name, h))
                    .cloned()
                    .or_else(|| mt.mat.floats(h))
            })
        };
        let all: HashMap<String, Vec<f32>> = collect_lookup(&vs.shader.rdef.cbs, &gl)
            .into_iter()
            .chain(prog.ps.as_ref().map_or(Default::default(), |ps| {
                collect_lookup(&ps.shader.rdef.cbs, &gl)
            }))
            .collect();
        let Some(g0) =
            self.stage_group_owned(gpu, &pipe.get_bind_group_layout(0), vs, &prog, &all, &texs)
        else {
            return;
        };
        let g1 = match &prog.ps {
            Some(ps)
                if !ps.reflect.cbuffers.is_empty()
                    || !ps.reflect.textures.is_empty()
                    || !ps.reflect.samplers.is_empty() =>
            {
                match self.stage_group_owned(
                    gpu,
                    &pipe.get_bind_group_layout(1),
                    ps,
                    &prog,
                    &all,
                    &texs,
                ) {
                    Some(g) => Some(g),
                    None => return,
                }
            }
            _ => None,
        };
        let atts: Vec<Option<wgpu::RenderPassColorAttachment>> = outputs
            .iter()
            .filter_map(|n| self.view_of(n, back))
            .map(|v| {
                Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fullscreen"),
            color_attachments: &atts,
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &g0, &[]);
        if let Some(g1) = &g1 {
            pass.set_bind_group(1, g1, &[]);
        }
        pass.set_vertex_buffer(0, self.fs_tri.slice(..));
        pass.draw(0..3, 0..1);
    }

    /// The deferred_shading generator (0x4bc0a0): each light's proxy mesh with
    /// its type's shader; lights with flag bit 0 first render a shadow map
    /// (spot) or cube (omni) and use the shader's :SHADOW_MAPPING variant.
    fn deferred(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        m: &Value,
        g: &Globals,
        scene: &Scene,
        back: &wgpu::TextureView,
    ) {
        let Some(proxies) = self.proxies.clone() else {
            return;
        };
        let out = m
            .get("output")
            .str()
            .unwrap_or("light_accumulation")
            .to_string();
        let types = m.get("light_types").array().to_vec();
        let mut texs: HashMap<String, (wgpu::TextureView, bool)> = HashMap::new();
        for (n, t) in &self.targets {
            texs.insert(n.clone(), (t.view.clone(), false));
        }
        let shadowed = |l: &Light| l.flags & 1 != 0;
        let mut casters = Vec::new();
        if scene.lights.iter().any(shadowed) {
            let (flat, cube) = self.shadow_targets(gpu);
            texs.insert("shadow_map".into(), (flat, false));
            texs.insert("shadow_map_cube".into(), (cube, false));
            let ctx = h32("shadow_caster");
            casters = self
                .build_items(gpu, scene, ctx, Mat4::IDENTITY, false)
                .into_values()
                .flatten()
                .collect();
        }
        let mut plain = Vec::new();
        for l in scene.lights.iter().filter(|l| !shadowed(l)) {
            if let Some(p) = self.prepare_light(gpu, l, &types, &proxies, &out, &texs, g, None) {
                plain.push(p);
            }
        }
        self.light_pass(enc, &plain, &proxies, &out, back);
        for l in scene.lights.iter().filter(|l| shadowed(l)) {
            let extra = self.render_shadow(gpu, enc, l, &casters, g, back);
            if let Some(p) =
                self.prepare_light(gpu, l, &types, &proxies, &out, &texs, g, Some(extra))
            {
                self.light_pass(enc, &[p], &proxies, &out, back);
            }
        }
    }

    fn shadow_targets(&mut self, gpu: &Gpu) -> (wgpu::TextureView, wgpu::TextureView) {
        let (flat, cube) = self.shadow_maps.get_or_insert_with(|| {
            let make = |name, layers| {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(name),
                    size: wgpu::Extent3d {
                        width: SHADOW_SIZE,
                        height: SHADOW_SIZE,
                        depth_or_array_layers: layers,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: SHADOW,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
            };
            (make("shadow_map", 1), make("shadow_map_cube", 6))
        });
        let flat = flat.create_view(&Default::default());
        let cube = cube.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        (flat, cube)
    }

    /// 0x4c07e0: the light's shadow casters from its camera (near 0.1, far the
    /// falloff end; a spot's field of view is its angle, an omni light's six
    /// cube faces see 90° each along ±x, ±y, ±z with D3D's up vectors). Returns
    /// the light shader's extra constants.
    fn render_shadow(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        l: &Light,
        casters: &[Item],
        g: &Globals,
        back: &wgpu::TextureView,
    ) -> ShadowConstants {
        let Some((flat, cube)) = self.shadow_maps.clone() else {
            return ShadowConstants::None;
        };
        let (near, far) = (0.1, l.falloff_end);
        let camera = |pose: Mat4, fov: f32| {
            let view = View {
                camera: pose,
                fov,
                near,
                far,
                ..g.view
            };
            let (v, p) = (view.view(), view.projection(1.0));
            Globals {
                view,
                v,
                p,
                vp: p * v,
                size: [SHADOW_SIZE as f32; 2],
                settings: g.settings,
            }
        };
        if l.kind == 1 {
            // The light's node pose with unit scale.
            let (_, rot, pos) = l.pose.to_scale_rotation_translation();
            let lg = camera(Mat4::from_rotation_translation(rot, pos), l.spot_angle);
            let view = flat.create_view(&Default::default());
            self.draw_layer(gpu, enc, casters, &[], None, &lg, back, Some(&view));
            // Clip space to texture space: x/2 + w/2, −y/2 + w/2.
            let bias = Mat4::from_cols(
                Vec4::new(0.5, 0.0, 0.0, 0.0),
                Vec4::new(0.0, -0.5, 0.0, 0.0),
                Vec4::new(0.0, 0.0, 1.0, 0.0),
                Vec4::new(0.5, 0.5, 0.0, 1.0),
            );
            ShadowConstants::Spot(bias * lg.vp)
        } else {
            const FACES: [(Vec3, Vec3, Vec3); 6] = [
                (Vec3::NEG_Z, Vec3::X, Vec3::Y),
                (Vec3::Z, Vec3::NEG_X, Vec3::Y),
                (Vec3::X, Vec3::Y, Vec3::NEG_Z),
                (Vec3::X, Vec3::NEG_Y, Vec3::Z),
                (Vec3::X, Vec3::Z, Vec3::Y),
                (Vec3::NEG_X, Vec3::NEG_Z, Vec3::Y),
            ];
            for (i, (right, forward, up)) in FACES.into_iter().enumerate() {
                let pose = Mat4::from_cols(
                    right.extend(0.0),
                    forward.extend(0.0),
                    up.extend(0.0),
                    l.position.extend(1.0),
                );
                let lg = camera(pose, std::f32::consts::FRAC_PI_2);
                let view = cube.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: i as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                });
                self.draw_layer(gpu, enc, casters, &[], None, &lg, back, Some(&view));
            }
            let a = far / (far - near);
            ShadowConstants::Omni([a, -a * near, near])
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_light(
        &mut self,
        gpu: &Gpu,
        l: &Light,
        types: &[Value],
        proxies: &UnitRes,
        out: &str,
        texs: &HashMap<String, (wgpu::TextureView, bool)>,
        g: &Globals,
        shadow: Option<ShadowConstants>,
    ) -> Option<PreparedLight> {
        let ty = if l.kind == 1 { "spot" } else { "omni" };
        let lt = types.iter().find(|t| t.get("type").str() == Some(ty))?;
        let base = lt.get("shader").str()?;
        let shader = match shadow {
            Some(_) => format!("{base}:SHADOW_MAPPING"),
            None => base.to_string(),
        };
        let prog = self.shader_program(gpu, &shader)?;
        let mesh_name = lt.get("proxy_mesh").str().unwrap_or("");
        let Some(mi) = proxies
            .unit
            .instances
            .iter()
            .position(|i| i.name == h32(mesh_name))
        else {
            self.warn(format!("light proxy {mesh_name} missing"));
            return None;
        };
        let mesh_index = proxies.unit.instance_mesh(&proxies.unit.instances[mi])?;
        let mesh = &proxies.meshes[mesh_index];
        let vs = prog.vs.as_ref()?;
        let (vertex, missing) = Self::vertex_layout(vs, mesh);
        let colors = vec![self.format_of_target(out)];
        let key = PipeKey {
            vertex,
            colors,
            depth: Some(DEPTH),
            tess: false,
            wireframe: false,
            topology: wgpu::PrimitiveTopology::TriangleList,
        };
        let pipe = prog.pipeline(gpu, &key);
        let world = if l.kind == 1 {
            l.pose
        } else {
            Mat4::from_translation(l.position)
        };
        let lv = |n: &str| -> Option<Vec<f32>> {
            if let Some(v) = g.lookup(n) {
                return Some(v);
            }
            Some(match n {
                "world_view_proj" => mat_bytes(&(g.vp * world)).to_vec(),
                "world" => mat_bytes(&world).to_vec(),
                "light_position" => l.position.to_array().to_vec(),
                "light_color" => l.color.to_array().to_vec(),
                "light_falloff_end" => vec![l.falloff_end],
                // 0x4bc0a0: omni 2·falloff; spot (2·falloff·tan(angle/2), falloff, same).
                "light_proxy_scale" => {
                    if l.kind == 1 {
                        let w = (l.spot_angle * 0.5).tan() * l.falloff_end * 2.0;
                        vec![w, l.falloff_end, w]
                    } else {
                        vec![l.falloff_end * 2.0; 3]
                    }
                }
                "light_spot_angle_end" => vec![1.0 - (l.spot_angle * 0.5).cos()],
                "world_to_shadow_map" => match shadow {
                    Some(ShadowConstants::Spot(m)) => mat_bytes(&m).to_vec(),
                    _ => return None,
                },
                "light_vector_to_shadow_map" => match shadow {
                    Some(ShadowConstants::Omni(v)) => v.to_vec(),
                    _ => return None,
                },
                _ => return None,
            })
        };
        let vals: HashMap<String, Vec<f32>> = collect_lookup(&vs.shader.rdef.cbs, &lv)
            .into_iter()
            .chain(prog.ps.as_ref().map_or(Default::default(), |ps| {
                collect_lookup(&ps.shader.rdef.cbs, &lv)
            }))
            .collect();
        let g0 =
            self.stage_group_owned(gpu, &pipe.get_bind_group_layout(0), vs, &prog, &vals, texs)?;
        let ps = prog.ps.as_ref()?;
        let g1 =
            self.stage_group_owned(gpu, &pipe.get_bind_group_layout(1), ps, &prog, &vals, texs)?;
        let count = proxies.unit.meshes[mesh_index].index_count();
        Some(PreparedLight {
            pipe,
            g0,
            g1,
            mesh: mesh_index,
            count,
            missing,
        })
    }

    fn light_pass(
        &self,
        enc: &mut wgpu::CommandEncoder,
        prepared: &[PreparedLight],
        proxies: &UnitRes,
        out: &str,
        back: &wgpu::TextureView,
    ) {
        if prepared.is_empty() {
            return;
        }
        let depth_view = self.depth_view(Some("depth_stencil_buffer"));
        let Some(target) = self.view_of(out, back) else {
            return;
        };
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lights"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: depth_view.as_ref().map(|v| {
                wgpu::RenderPassDepthStencilAttachment {
                    view: v,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                }
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for p in prepared {
            let mesh = &proxies.meshes[p.mesh];
            pass.set_pipeline(&p.pipe);
            pass.set_bind_group(0, &p.g0, &[]);
            pass.set_bind_group(1, &p.g1, &[]);
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            if p.missing {
                pass.set_vertex_buffer(1, self.zero.slice(..));
            }
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..p.count, 0, 0..1);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_particles(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        scene: &Scene,
        layer: u32,
        rts: &[String],
        ds: Option<&str>,
        g: &Globals,
        back: &wgpu::TextureView,
    ) {
        let mut order: Vec<usize> = (0..scene.particles.len()).collect();
        order.sort_by(|a, b| {
            scene.particles[*b]
                .depth
                .total_cmp(&scene.particles[*a].depth)
        });
        let colors: Vec<wgpu::TextureFormat> =
            rts.iter().map(|n| self.format_of_target(n)).collect();
        let mut prepared = Vec::new();
        for i in order {
            let pd = &scene.particles[i];
            let Some(prog) = self
                .programs
                .passes(gpu, pd.material.mat.shader, h32("default"))
                .into_iter()
                .next()
            else {
                continue;
            };
            if prog.layers.first().copied().unwrap_or(0) != layer || pd.count == 0 {
                continue;
            }
            let Some(vs) = prog.vs.as_ref() else { continue };
            // Particle channels in order, sequential offsets.
            let mut attrs = Vec::new();
            let mut corner_loc = None;
            let mut off = 0u64;
            let mut laid = Vec::new();
            for &(comp, ty, set) in &pd.vis.channels {
                let (fmt, size) = match ty {
                    0 => (wgpu::VertexFormat::Float32, 4),
                    1 => (wgpu::VertexFormat::Float32x2, 8),
                    2 => (wgpu::VertexFormat::Float32x3, 12),
                    3 => (wgpu::VertexFormat::Float32x4, 16),
                    _ => (wgpu::VertexFormat::Unorm8x4, 4),
                };
                let sem = match comp {
                    0 => "POSITION",
                    5 => "COLOR",
                    _ => "TEXCOORD",
                };
                laid.push((sem, set, fmt, off));
                off += size;
            }
            let mut missing = Vec::new();
            for (reg, sem, idx, _, _) in &vs.reflect.inputs {
                if sem == "POSITION" && *idx == 1 {
                    corner_loc = Some(*reg);
                    continue;
                }
                match laid.iter().find(|l| l.0 == sem && l.1 == *idx) {
                    Some(l) => attrs.push(wgpu::VertexAttribute {
                        format: l.2,
                        offset: l.3,
                        shader_location: *reg,
                    }),
                    None => missing.push(wgpu::VertexAttribute {
                        format: wgpu::VertexFormat::Float32x4,
                        offset: 0,
                        shader_location: *reg,
                    }),
                }
            }
            let a: &'static [wgpu::VertexAttribute] = Box::leak(attrs.into_boxed_slice());
            let mut vertex = vec![Some(wgpu::VertexBufferLayout {
                array_stride: pd.vis.stride as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: a,
            })];
            let c: &'static [wgpu::VertexAttribute] = Box::leak(
                corner_loc
                    .map(|l| {
                        vec![wgpu::VertexAttribute {
                            format: wgpu::VertexFormat::Float32x2,
                            offset: 0,
                            shader_location: l,
                        }]
                    })
                    .unwrap_or_default()
                    .into_boxed_slice(),
            );
            vertex.push(Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: c,
            }));
            let has_missing = !missing.is_empty();
            if has_missing {
                let m: &'static [wgpu::VertexAttribute] = Box::leak(missing.into_boxed_slice());
                vertex.push(Some(wgpu::VertexBufferLayout {
                    array_stride: 0,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: m,
                }));
            }
            let key = PipeKey {
                vertex,
                colors: colors.clone(),
                depth: ds.map(|_| DEPTH),
                tess: false,
                wireframe: false,
                topology: wgpu::PrimitiveTopology::TriangleList,
            };
            let pipe = prog.pipeline(gpu, &key);
            let mat = pd.material.clone();
            let look = |n: &str| -> Option<Vec<f32>> {
                g.lookup(n).or_else(|| match n {
                    "view" => Some(mat_bytes(&g.v).to_vec()),
                    "view_proj" => Some(mat_bytes(&g.vp).to_vec()),
                    "world" => Some(mat_bytes(&Mat4::IDENTITY).to_vec()),
                    "world_view_proj" => Some(mat_bytes(&g.vp).to_vec()),
                    _ => mat.mat.floats(h32(n)),
                })
            };
            let mut texs: HashMap<String, (wgpu::TextureView, bool)> = HashMap::new();
            for (n, t) in &self.targets {
                texs.insert(n.clone(), (t.view.clone(), false));
            }
            for (slot, t) in &mat.textures {
                let srgb = prog
                    .samplers
                    .iter()
                    .find(|s| s.0 == *slot)
                    .is_some_and(|s| {
                        s.1.iter()
                            .any(|x| x.0 == crate::res::shaderlib::rs::SRGB && x.1 != 0)
                    });
                let v = if srgb {
                    t.srgb.clone().unwrap_or_else(|| t.view.clone())
                } else {
                    t.view.clone()
                };
                if let Some(name) = crate::render::frame::texture_slot_name(*slot) {
                    texs.insert(name.to_string(), (v, srgb));
                }
            }
            let vvals = collect_lookup(&vs.shader.rdef.cbs, &look);
            let Some(g0) = self.stage_group_owned(
                gpu,
                &pipe.get_bind_group_layout(0),
                vs,
                &prog,
                &vvals,
                &texs,
            ) else {
                continue;
            };
            let g1 = match &prog.ps {
                Some(ps) => {
                    let pv = collect_lookup(&ps.shader.rdef.cbs, &look);
                    match self.stage_group_owned(
                        gpu,
                        &pipe.get_bind_group_layout(1),
                        ps,
                        &prog,
                        &pv,
                        &texs,
                    ) {
                        Some(g) => g,
                        None => continue,
                    }
                }
                None => continue,
            };
            let start = self.pvb_data.len().next_multiple_of(16);
            if start + pd.vertices.len() > self.pvb.size() as usize {
                continue;
            }
            self.pvb_data.resize(start, 0);
            self.pvb_data.extend_from_slice(&pd.vertices);
            prepared.push((
                pipe,
                g0,
                g1,
                start as u64,
                pd.vertices.len() as u64,
                pd.count,
                has_missing,
            ));
        }
        if prepared.is_empty() {
            return;
        }
        let depth_view = self.depth_view(ds);
        let atts: Vec<Option<wgpu::RenderPassColorAttachment>> = rts
            .iter()
            .filter_map(|n| self.view_of(n, back))
            .map(|v| {
                Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("particles"),
            color_attachments: &atts,
            depth_stencil_attachment: depth_view.as_ref().map(|v| {
                wgpu::RenderPassDepthStencilAttachment {
                    view: v,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                }
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for (pipe, g0, g1, off, len, count, missing) in &prepared {
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, g0, &[]);
            pass.set_bind_group(1, g1, &[]);
            pass.set_vertex_buffer(0, self.pvb.slice(*off..*off + *len));
            pass.set_vertex_buffer(1, self.corners.slice(..));
            if *missing {
                pass.set_vertex_buffer(2, self.zero.slice(..));
            }
            pass.draw(0..6, 0..*count);
        }
    }

    pub fn tess_counters(&self, gpu: &Gpu) -> [u32; 4] {
        self.tess.read_counters(gpu)
    }

    pub fn set_gui_material(&mut self, m: Option<Rc<MaterialRes>>) {
        self.gui_material = m;
    }

    /// Screen GUI: rectangles and bitmaps in pixels, origin bottom-left, drawn
    /// in layer order with the `gui` shaders (textured ones use the bitmap's
    /// material) onto the back buffer.
    fn draw_gui(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        rects: &[GuiRect],
        g: &Globals,
        back: &wgpu::TextureView,
    ) {
        let [w, h] = g.size;
        let mut order: Vec<usize> = (0..rects.len()).collect();
        order.sort_by(|a, b| rects[*a].layer.total_cmp(&rects[*b].layer));
        let ortho = Mat4::from_cols(
            glam::Vec4::new(2.0 / w, 0.0, 0.0, 0.0),
            glam::Vec4::new(0.0, 2.0 / h, 0.0, 0.0),
            glam::Vec4::new(0.0, 0.0, 1.0, 0.0),
            glam::Vec4::new(-1.0, -1.0, 0.0, 1.0),
        );
        let mut prepared = Vec::new();
        for i in order {
            let r = &rects[i];
            let prog = match &r.material {
                Some(m) => self
                    .programs
                    .passes(gpu, m.mat.shader, h32("default"))
                    .into_iter()
                    .next(),
                None => self.shader_program(gpu, "gui"),
            };
            let Some(prog) = prog else { continue };
            let Some(vs) = prog.vs.as_ref() else { continue };
            let [a, rr, gg, bb] = r.color.map(|c| c.clamp(0.0, 255.0) as u32);
            let col = (a << 24) | (rr << 16) | (gg << 8) | bb;
            let (x0, y0) = (r.pos[0], r.pos[1]);
            let (x1, y1) = (x0 + r.size[0], y0 + r.size[1]);
            // (x, y, z, color, u, v): uv (0,0) at the top-left.
            let [u0, v0, u1, v1] = r.uv;
            let corners: [(f32, f32, f32, f32); 6] = [
                (x0, y0, u0, v1),
                (x1, y0, u1, v1),
                (x1, y1, u1, v0),
                (x0, y0, u0, v1),
                (x1, y1, u1, v0),
                (x0, y1, u0, v0),
            ];
            let start = self.pvb_data.len().next_multiple_of(16);
            self.pvb_data.resize(start, 0);
            for (x, y, u, v) in corners {
                for f in [x, y, 0.0f32] {
                    self.pvb_data.extend_from_slice(&f.to_le_bytes());
                }
                self.pvb_data.extend_from_slice(&col.to_le_bytes());
                self.pvb_data.extend_from_slice(&u.to_le_bytes());
                self.pvb_data.extend_from_slice(&v.to_le_bytes());
            }
            let mut attrs = Vec::new();
            for (reg, sem, _, _, _) in &vs.reflect.inputs {
                let (fmt, off) = match sem.as_str() {
                    "POSITION" => (wgpu::VertexFormat::Float32x3, 0),
                    "COLOR" => (wgpu::VertexFormat::Unorm8x4, 12),
                    _ => (wgpu::VertexFormat::Float32x2, 16),
                };
                attrs.push(wgpu::VertexAttribute {
                    format: fmt,
                    offset: off,
                    shader_location: *reg,
                });
            }
            let at: &'static [wgpu::VertexAttribute] = Box::leak(attrs.into_boxed_slice());
            let vertex = vec![Some(wgpu::VertexBufferLayout {
                array_stride: 24,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: at,
            })];
            let key = PipeKey {
                vertex,
                colors: vec![self.back_format],
                depth: None,
                tess: false,
                wireframe: false,
                topology: wgpu::PrimitiveTopology::TriangleList,
            };
            let pipe = prog.pipeline(gpu, &key);
            let look = |n: &str| -> Option<Vec<f32>> {
                (n == "world_view_proj")
                    .then(|| mat_bytes(&ortho).to_vec())
                    .or_else(|| g.lookup(n))
            };
            let mut texs: HashMap<String, (wgpu::TextureView, bool)> = HashMap::new();
            if let Some(m) = &r.material {
                for (slot, t) in &m.textures {
                    let srgb = prog
                        .samplers
                        .iter()
                        .find(|s| s.0 == *slot)
                        .is_some_and(|s| {
                            s.1.iter()
                                .any(|x| x.0 == crate::res::shaderlib::rs::SRGB && x.1 != 0)
                        });
                    if let Some(name) = texture_slot_name(*slot) {
                        texs.insert(
                            name.to_string(),
                            (
                                if srgb {
                                    t.srgb.clone().unwrap_or_else(|| t.view.clone())
                                } else {
                                    t.view.clone()
                                },
                                srgb,
                            ),
                        );
                    }
                }
            }
            let vv = collect_lookup(&vs.shader.rdef.cbs, &look);
            let Some(g0) =
                self.stage_group_owned(gpu, &pipe.get_bind_group_layout(0), vs, &prog, &vv, &texs)
            else {
                continue;
            };
            let g1 = match &prog.ps {
                Some(ps)
                    if !ps.reflect.cbuffers.is_empty()
                        || !ps.reflect.textures.is_empty()
                        || !ps.reflect.samplers.is_empty() =>
                {
                    let pv = collect_lookup(&ps.shader.rdef.cbs, &look);
                    self.stage_group_owned(
                        gpu,
                        &pipe.get_bind_group_layout(1),
                        ps,
                        &prog,
                        &pv,
                        &texs,
                    )
                }
                _ => None,
            };
            prepared.push((pipe, g0, g1, start as u64));
        }
        if prepared.is_empty() {
            return;
        }
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("gui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: back,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for (pipe, g0, g1, off) in &prepared {
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, g0, &[]);
            if let Some(g1) = g1 {
                pass.set_bind_group(1, g1, &[]);
            }
            pass.set_vertex_buffer(0, self.pvb.slice(*off..*off + 144));
            pass.draw(0..6, 0..1);
        }
    }
}

/// Texture slot names of the render config's texture_channels (material
/// textures are keyed by the hash of these).
pub fn texture_slot_name(h: u32) -> Option<&'static str> {
    const NAMES: [&str; 15] = [
        "diffuse_map",
        "normal_map",
        "material_map",
        "height_map",
        "self_illumination_map",
        "first_blend_diffuse_map",
        "first_blend_normal_map",
        "first_blend_material_map",
        "second_blend_diffuse_map",
        "second_blend_normal_map",
        "second_blend_material_map",
        "detail_displacement_map",
        "detail_diffuse_map",
        "detail_normal_map",
        "detail_material_map",
    ];
    NAMES.iter().copied().find(|n| h32(n) == h)
}

fn collect_lookup(
    cbs: &[RdefCb],
    look: &dyn Fn(&str) -> Option<Vec<f32>>,
) -> HashMap<String, Vec<f32>> {
    let mut out = HashMap::new();
    for cb in cbs {
        for v in &cb.vars {
            if let Some(x) = look(&v.name) {
                out.insert(v.name.clone(), x);
            }
        }
    }
    out
}

fn collect_tex(
    sh: &crate::shader::dxbc::Shader,
    tex: &dyn Fn(&str) -> Option<(wgpu::TextureView, bool)>,
) -> HashMap<String, (wgpu::TextureView, bool)> {
    let mut out = HashMap::new();
    for b in &sh.rdef.binds {
        if b.ty == 2
            && let Some(t) = tex(&b.name)
        {
            out.insert(b.name.clone(), t);
        }
    }
    out
}

/// Engine variables (0x44cd40 names them; handlers at 0x444dc0–0x444ea0).
pub struct Globals {
    pub view: View,
    pub v: Mat4,
    pub p: Mat4,
    pub vp: Mat4,
    pub size: [f32; 2],
    pub settings: Settings,
}

impl Globals {
    pub fn lookup(&self, name: &str) -> Option<Vec<f32>> {
        let c = &self.view;
        Some(match name {
            "camera_world" => mat_bytes(&c.camera).to_vec(),
            "camera_inv_world" => mat_bytes(&c.camera.inverse()).to_vec(),
            "camera_view" => mat_bytes(&self.v).to_vec(),
            "camera_inv_view" => mat_bytes(&self.v.inverse()).to_vec(),
            "camera_projection" => mat_bytes(&self.p).to_vec(),
            "camera_inv_projection" => mat_bytes(&self.p.inverse()).to_vec(),
            "camera_pos" => c.camera.w_axis.truncate().to_array().to_vec(),
            // (1 / P[0], 1, 1 / P[9]) of the row-major projection.
            "camera_unprojection" => vec![1.0 / self.p.x_axis.x, 1.0, 1.0 / self.p.z_axis.y],
            "camera_near_far" => vec![c.near, c.far, 0.0],
            "time" => vec![c.time],
            "delta_time" => vec![c.dt],
            "back_buffer_size" => self.size.to_vec(),
            "g_tessellation" => vec![if self.settings.tessellation { 1.0 } else { 0.0 }],
            "g_tessellation_tri_size" => vec![self.settings.tri_size],
            _ => return None,
        })
    }
}
