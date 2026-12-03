//! The deferred renderer, rebuilt pass by pass after UE 4.2's
//! FDeferredShadingSceneRenderer as compiled into lunar.exe, running the
//! cooked material and global shaders.

pub mod decals;
pub mod frame;
pub mod global;
pub mod lighting;
pub mod motion_blur;
pub mod post;
pub mod program;
pub mod shadows;
pub mod taa;
pub mod tess;
pub mod bloom;
pub mod ublayout;
pub mod view;

use std::collections::HashMap;
use std::rc::Rc;

use glam::{Mat4, Vec3};

use crate::gpu::{self, Gpu};
use crate::material::{Instance, Materials, Times};
use crate::scene::World;
use crate::shader::wgsl;
use crate::ue::{self, Assets, mesh::StaticMesh};
use program::{PipeKey, Program, States};

pub const SCENE_COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub const GBUFFER_A: wgpu::TextureFormat = wgpu::TextureFormat::Rgb10a2Unorm;
pub const GBUFFER_8: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// GBufferC (base colour) is created with TexCreate_SRGB (0x10810a0).
pub const GBUFFER_C: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32FloatStencil8;

pub struct GpuMesh {
    pub mesh: StaticMesh,
    pub positions: wgpu::Buffer,
    pub vertices: wgpu::Buffer,
    pub colors: Option<wgpu::Buffer>,
    pub indices: wgpu::Buffer,
    pub index_format: wgpu::IndexFormat,
}

pub struct Draw {
    pub mesh: Rc<GpuMesh>,
    pub section: usize,
    pub material: usize,
    pub local_to_world: Mat4,
    pub primitive: wgpu::Buffer,
    pub cast_shadow: bool,
    pub component: usize,
    /// world-space bounding box (min, max) of the mesh
    pub world_box: (Vec3, Vec3),
    /// FInstanceStream records (InstancedStaticMeshComponent) and their count
    pub instances: Option<(wgpu::Buffer, u32)>,
    /// InstanceStartCullDistance, InstanceEndCullDistance
    pub cull_distances: (f32, f32),
}

impl Draw {
    /// FInstancedStaticMeshVertexFactoryShaderParameters::SetMesh (0x9030e0):
    /// InstancingFadeOutParams = (start cull distance, 1 / (end - start) (0
    /// without an end), render selected, render unselected).
    pub fn fade_params(&self) -> [f32; 4] {
        let (s, e) = self.cull_distances;
        let inv = if e <= 0.0 { 0.0 } else if s < e { 1.0 / (e - s) } else { 1.0 };
        [s, inv, 1.0, 1.0]
    }

    pub fn vertex_factory(&self) -> &'static str {
        if self.instances.is_some() { "FInstancedStaticMeshVertexFactory" } else { "FLocalVertexFactory" }
    }
}

/// Blueprint actors whose ReceiveBeginPlay hides them (until the Kismet VM
/// runs the Blueprints): the easter egg's AliensObject (ubergraph entry 0x14 ->
/// 0x184 ShowHide(false)) and MonolithObject (0x53 -> 0x1c3 ShowHide(false));
/// ShowHide calls Scene1->SetVisibility(Show, propagate).
pub const HIDDEN_AT_BEGIN_PLAY: &[&str] = &["AliensObject_C", "MonolithObject_C"];

impl Draw {
    /// Whether the box is inside `world_to_clip`'s side planes (and its near
    /// plane, for a reversed-Z view): view frustum culling.
    pub fn visible(&self, world_to_clip: Mat4, near: bool) -> bool {
        let m = world_to_clip.transpose();
        let (r0, r1, r2, r3) = (m.x_axis, m.y_axis, m.z_axis, m.w_axis);
        let mut planes = vec![r3 + r0, r3 - r0, r3 + r1, r3 - r1];
        if near {
            planes.push(r3 - r2);
        }
        let (lo, hi) = self.world_box;
        planes.iter().all(|p| {
            // the box corner furthest along the plane normal
            let c = Vec3::new(if p.x >= 0.0 { hi.x } else { lo.x }, if p.y >= 0.0 { hi.y } else { lo.y }, if p.z >= 0.0 { hi.z } else { lo.z });
            p.truncate().dot(c) + p.w >= 0.0
        })
    }
}

/// A material instance with its GPU resources.
pub struct GpuMaterial {
    pub instance: Instance,
    pub uniform: wgpu::Buffer,
    /// per uniform 2D texture expression: (view, sampler)
    pub textures2d: Vec<(wgpu::TextureView, wgpu::Sampler)>,
    pub cubes: Vec<(wgpu::TextureView, wgpu::Sampler)>,
}

pub struct Targets {
    pub width: u32,
    pub height: u32,
    pub scene_color: wgpu::Texture,
    pub gbuffer: Vec<wgpu::Texture>,
    pub depth: wgpu::Texture,
}

impl Targets {
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Targets {
        let mk = |label: &str, format| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        Targets {
            width,
            height,
            scene_color: mk("SceneColor", SCENE_COLOR),
            gbuffer: vec![
                mk("GBufferA", GBUFFER_A),
                mk("GBufferB", GBUFFER_8),
                mk("GBufferC", GBUFFER_C),
                mk("GBufferD", GBUFFER_8),
                mk("GBufferE", GBUFFER_8),
            ],
            depth: mk("SceneDepthZ", DEPTH),
        }
    }
}

pub struct Renderer {
    pub gpu: Gpu,
    pub materials: Materials,
    pub gpu_materials: Vec<GpuMaterial>,
    material_index: HashMap<String, usize>,
    textures: HashMap<String, Rc<(wgpu::TextureView, wgpu::Sampler)>>,
    meshes: HashMap<String, Rc<GpuMesh>>,
    programs: HashMap<(String, String), Option<Rc<Program>>>,
    pub draws: Vec<Draw>,
    pub decals: Vec<decals::Decal>,
    white: wgpu::Buffer,
    pub missing: Vec<String>,
    pub tess: tess::Tess,
    /// SceneDepthTexture for material shaders that read it (decals)
    pub scene_depth: Option<wgpu::TextureView>,
    layouts: std::cell::RefCell<HashMap<(usize, u32, u32, bool, bool, bool), Vec<wgpu::VertexBufferLayout<'static>>>>,
    tess_meshes: HashMap<usize, Rc<tess::TessMesh>>,
    /// The bind groups `stage_groups` has made, kept from frame to frame.
    groups: std::cell::RefCell<GroupCache>,
    /// Counts the frames, to tell the uses of a group within one apart.
    frame: std::cell::Cell<u64>,
}

/// What a draw's bind groups are made from, besides its loose constants.
#[derive(PartialEq, Eq, Hash)]
struct GroupKey {
    /// Each stage's bytecode, by its address (programs are kept for good),
    /// and the layout it is bound through.
    stages: Vec<(usize, wgpu::BindGroupLayout)>,
    mat: usize,
    view: wgpu::Buffer,
    prim: wgpu::Buffer,
}

/// A loose-constant buffer: its size in bytes, and each named constant's
/// offset and greatest length.
type LooseLayout = (usize, Vec<(usize, usize, &'static str)>);

/// The bind groups of one use, and its loose-constant buffers with what they
/// hold.
type GroupUse = (Vec<wgpu::BindGroup>, Vec<(wgpu::Buffer, Vec<u8>)>);

/// Where a stage's constant buffer comes from.
enum Constants {
    View,
    Primitive,
    Material,
    /// The shader type's loose constants: the buffer of that number.
    Loose(usize),
}

/// A draw's bind groups and what its shader records say they hold. Reading
/// the records and making the groups for every draw of every frame took
/// most of a frame.
struct StageGroups {
    /// For each stage: its record's bindings, and each constant buffer of its
    /// reflection in order.
    stages: Vec<(ue::shrec::Bindings, Vec<Constants>)>,
    loose: Vec<LooseLayout>,
    /// A set for each use within a frame (a shadow map's matrices differ
    /// from the next one's).
    uses: Vec<GroupUse>,
    frame: u64,
    used: usize,
}

#[derive(Default)]
struct GroupCache {
    /// The scene depth the groups were made with.
    depth: Option<wgpu::TextureView>,
    made: HashMap<GroupKey, StageGroups>,
}

impl Renderer {
    pub fn new(gpu: Gpu) -> Renderer {
        let white = gpu.buffer("null color", &[255u8; 16], wgpu::BufferUsages::VERTEX);
        let tess = tess::Tess::new(&gpu);
        Renderer {
            gpu,
            materials: Materials::new(),
            gpu_materials: Vec::new(),
            material_index: HashMap::new(),
            textures: HashMap::new(),
            meshes: HashMap::new(),
            programs: HashMap::new(),
            draws: Vec::new(),
            decals: Vec::new(),
            white,
            missing: Vec::new(),
            tess,
            scene_depth: None,
            layouts: Default::default(),
            tess_meshes: HashMap::new(),
            groups: Default::default(),
            frame: Default::default(),
        }
    }

    fn texture(&mut self, a: &Assets, path: &str) -> Rc<(wgpu::TextureView, wgpu::Sampler)> {
        if let Some(t) = self.textures.get(path) {
            return t.clone();
        }
        let r = (|| -> ue::Result<_> {
            let (p, i) = a.object(path)?;
            let t = ue::tex::load(&p, i)?;
            let tex = gpu::upload(&self.gpu, &t, 0);
            let view = tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(if t.cube {
                    wgpu::TextureViewDimension::Cube
                } else {
                    wgpu::TextureViewDimension::D2
                }),
                ..Default::default()
            });
            let sampler = self.gpu.device.create_sampler(&gpu::sampler_desc(&t));
            Ok(Rc::new((view, sampler)))
        })();
        let t = r.unwrap_or_else(|e| {
            self.missing.push(format!("texture {path}: {e}"));
            let tex = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("missing"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            Rc::new((
                tex.create_view(&Default::default()),
                self.gpu.device.create_sampler(&Default::default()),
            ))
        });
        self.textures.insert(path.to_string(), t.clone());
        t
    }

    pub fn material(&mut self, a: &Assets, path: &str) -> Option<usize> {
        if let Some(&i) = self.material_index.get(path) {
            return Some(i);
        }
        let inst = match self.materials.instance(a, path) {
            Ok(i) => i,
            Err(e) => {
                self.missing.push(format!("material {path}: {e}"));
                return None;
            }
        };
        let sm = inst.shader_map();
        let tex2d: Vec<String> = sm
            .textures2d
            .iter()
            .map(|e| {
                inst.texture(e)
                    .unwrap_or_else(|| crate::material::DEFAULT_TEXTURE.into())
            })
            .collect();
        let cubes: Vec<String> = sm
            .cubes
            .iter()
            .map(|e| inst.texture(e).unwrap_or_default())
            .collect();
        let textures2d = tex2d
            .iter()
            .map(|p| {
                let t = self.texture(a, p);
                (t.0.clone(), t.1.clone())
            })
            .collect();
        let cubes = cubes
            .iter()
            .map(|p| {
                let t = self.texture(a, p);
                (t.0.clone(), t.1.clone())
            })
            .collect();
        let uniform = self
            .gpu
            .uniform(path, &inst.uniform_data(&Times::default()));
        self.gpu_materials.push(GpuMaterial {
            instance: inst,
            uniform,
            textures2d,
            cubes,
        });
        let i = self.gpu_materials.len() - 1;
        self.material_index.insert(path.to_string(), i);
        Some(i)
    }

    pub fn mesh(&mut self, a: &Assets, path: &str) -> Option<Rc<GpuMesh>> {
        if let Some(m) = self.meshes.get(path) {
            return Some(m.clone());
        }
        let m = match a.object(path).and_then(|(p, i)| ue::mesh::load(&p, i)) {
            Ok(m) => m,
            Err(e) => {
                self.missing.push(format!("mesh {path}: {e}"));
                return None;
            }
        };
        let g = &self.gpu;
        let gm = Rc::new(GpuMesh {
            positions: g.buffer("positions", &m.positions, wgpu::BufferUsages::VERTEX),
            vertices: g.buffer("vertices", &m.vertices, wgpu::BufferUsages::VERTEX),
            colors: m
                .colors
                .as_ref()
                .map(|c| g.buffer("colors", c, wgpu::BufferUsages::VERTEX)),
            indices: g.buffer("indices", &m.indices.data, wgpu::BufferUsages::INDEX),
            index_format: if m.indices.wide {
                wgpu::IndexFormat::Uint32
            } else {
                wgpu::IndexFormat::Uint16
            },
            mesh: m,
        });
        self.meshes.insert(path.to_string(), gm.clone());
        Some(gm)
    }

    /// Program for a material shader pair (vertex factory, VS type, PS type).
    pub fn material_program(
        &mut self,
        mat: usize,
        vf: &str,
        vs: &str,
        ps: Option<&str>,
    ) -> Option<Rc<Program>> {
        self.material_program_vf(mat, Some(vf), vs, ps)
    }

    /// As `material_program`; `vf` None for material shaders without a
    /// vertex factory (deferred decals).
    pub fn material_program_vf(
        &mut self,
        mat: usize,
        vf: Option<&str>,
        vs: &str,
        ps: Option<&str>,
    ) -> Option<Rc<Program>> {
        let base = self.gpu_materials[mat]
            .instance
            .shader_map()
            .friendly
            .clone();
        let key = (
            format!("{base}|{}", self.gpu_materials[mat].instance.path),
            format!("{}|{vs}|{}", vf.unwrap_or("-"), ps.unwrap_or("")),
        );
        if let Some(p) = self.programs.get(&key) {
            return p.clone();
        }
        let sm = self.gpu_materials[mat].instance.shader_map();
        let v = sm.find(vf, vs);
        let p = ps.map(|ps| sm.find(vf, ps));
        let prog = match (v, p) {
            (Some(v), Some(Some(p))) => {
                Program::new(&self.gpu, &format!("{base}.{vs}"), &v.dxbc, Some(&p.dxbc))
            }
            (Some(v), None) => Program::new(&self.gpu, &format!("{base}.{vs}"), &v.dxbc, None),
            _ => Err(format!("{base}: no {vs}/{ps:?} for {vf:?}")),
        };
        let prog = match prog {
            Ok(p) => Some(Rc::new(p)),
            Err(e) => {
                self.missing.push(e);
                None
            }
        };
        self.programs.insert(key, prog.clone());
        prog
    }

    /// Whether a material draws `vf` through tessellation (its map has the HS).
    pub fn is_tess(&self, mat: usize, vf: &str, hs: &str) -> bool {
        self.gpu_materials[mat].instance.shader_map().find(Some(vf), hs).is_some()
    }

    /// Tessellated program for a material: VS, HS, DS and PS shader types.
    pub fn material_tess_program(&mut self, mat: usize, vf: &str, names: [&str; 4]) -> Option<Rc<Program>> {
        let base = self.gpu_materials[mat].instance.shader_map().friendly.clone();
        let key = (format!("{base}|{}", self.gpu_materials[mat].instance.path), format!("{vf}|{}", names.join("|")));
        if let Some(p) = self.programs.get(&key) {
            return p.clone();
        }
        let sm = self.gpu_materials[mat].instance.shader_map();
        let get = |n: &str| sm.find(Some(vf), n).map(|s| s.dxbc.clone());
        let prog = match (get(names[0]), get(names[1]), get(names[2])) {
            (Some(v), Some(h), Some(d)) => {
                let p = if names[3].is_empty() { None } else { get(names[3]) };
                Program::new_tess(&self.gpu, &format!("{base}.{}", names[1]), &self.tess.layouts, &v, &h, &d, p.as_deref())
            }
            _ => Err(format!("{base}: no tessellated {names:?} for {vf}")),
        };
        let prog = match prog {
            Ok(p) => Some(Rc::new(p)),
            Err(e) => {
                self.missing.push(e);
                None
            }
        };
        self.programs.insert(key, prog.clone());
        prog
    }

    pub fn tess_mesh(&mut self, m: &Rc<GpuMesh>) -> Rc<tess::TessMesh> {
        let k = Rc::as_ptr(m) as usize;
        if let Some(t) = self.tess_meshes.get(&k) {
            return t.clone();
        }
        let t = Rc::new(tess::TessMesh::new(&self.gpu, &m.mesh));
        self.tess_meshes.insert(k, t.clone());
        t
    }

    /// Records the tessellation compute work of draw `d` with `prog`; returns
    /// the slot to draw and the DS's tessellation group.
    pub fn record_tess(&mut self, enc: &mut wgpu::CommandEncoder, prog: &Program, d: usize, view: &wgpu::Buffer, consts: &[(&str, Vec<f32>)]) -> Option<(u32, wgpu::BindGroup)> {
        let ts = prog.tess.as_ref()?;
        // a pass that shares its work with the one before
        let shared = (d, ts.hs.dxbc.as_ptr() as usize);
        if let Some(&(drawn, slot)) = self.tess.shared.get(&shared) {
            return Some((drawn, self.tess.ds_group(&self.gpu, slot)));
        }
        let mesh = self.draws[d].mesh.clone();
        let tm = self.tess_mesh(&mesh);
        let dr = &self.draws[d];
        let s = &dr.mesh.mesh.sections[dr.section];
        let stages = [(Some(&ts.vs_buf), &ts.g0_vs), (Some(&ts.hs), &ts.g0_hs)];
        let gs = self.stage_groups(&stages, dr.material, view, &dr.primitive, consts);
        let (first, tris) = (s.first_index / 3, s.triangles);
        // sections of a component share the VS outputs when they share the VS
        let vs_key = (Rc::as_ptr(&tm) as usize, ts.vs_buf.dxbc.as_ptr() as usize, dr.component * 4096 + dr.section);
        if std::env::var_os("APOLLO_TESS_DEBUG").is_some() {
            eprintln!("tessdraw {} sec {} verts {} tris {} regs {} prog {}", dr.mesh.mesh.name, dr.section, tm.count, tris, ts.link.cp.regs, prog.label);
        }
        // A material's hull shaders compute the factors the same way in every
        // pass (the patch constant function of its tessellation, from world
        // positions and the view), so the points and indices the base pass
        // made of a draw are the shadow depth pass's too: it runs its own VS
        // and HS, for its DS, and draws those. `examples/bench.rs` compares
        // the factors of the two.
        let lead = if self.tess.leading() { None } else { self.tess.lead.get(&d).copied() };
        let reuse = lead.filter(|_| std::env::var_os("APOLLO_NO_TESS_REUSE").is_none());
        let slot = self.tess.record(&self.gpu, enc, prog, &tm, dr.section, first, tris, &gs[0], &gs[1], vs_key, reuse)?;
        if self.tess.leading() {
            self.tess.lead.insert(d, slot);
        }
        if let Some(l) = lead {
            self.tess.pairs.push((slot, l));
        }
        let drawn = reuse.unwrap_or(slot);
        // The pass's own constants (a cascade's matrix) reach only the DS of
        // the shadow depth shaders: the VS and HS, and so the factors, are the
        // same for every pass that shares.
        if self.tess.sharing() && !self.stages_read(&stages, dr.material, view, &dr.primitive, consts) {
            self.tess.shared.insert(shared, (drawn, slot));
        }
        Some((drawn, self.tess.ds_group(&self.gpu, slot)))
    }

    /// Creates draws for every visible static mesh component.
    pub fn build_scene(&mut self, a: &Assets, world: &World) {
        let none = |_: usize, _: &str| None;
        for (ci, o) in world.objects.iter().enumerate() {
            let instanced = o.class == "InstancedStaticMeshComponent";
            if instanced && std::env::var_os("APOLLO_NO_FOLIAGE").is_some() {
                continue;
            }
            if o.class != "StaticMeshComponent" && !instanced {
                continue;
            }
            if o.bool("bVisible") == Some(false) || o.bool("bHiddenInGame") == Some(true) {
                continue;
            }
            if let Some(owner) = o.owner {
                if world.objects[owner].bool("bHidden") == Some(true) {
                    continue;
                }
                if HIDDEN_AT_BEGIN_PLAY.contains(&world.objects[owner].class.as_str()) {
                    continue;
                }
            }
            let Some(mesh_path) = o.get("StaticMesh").and_then(|v| world.ref_path(ci, v)) else {
                continue;
            };
            let Some(mesh) = self.mesh(a, &mesh_path) else {
                continue;
            };
            let t = world.component_world(ci, &none);
            let l2w = t.matrix();
            let inst = if instanced {
                match world.instances(ci) {
                    Some(v) if !v.is_empty() => Some(v),
                    _ => continue,
                }
            } else {
                None
            };
            let inst_buf = inst.as_ref().map(|v| (self.gpu.buffer("instances", bytemuck::cast_slice(v), wgpu::BufferUsages::VERTEX), v.len() as u32));
            // instance transforms (component space) for bounds
            let inst_mats: Vec<Mat4> = inst
                .as_ref()
                .map(|v| {
                    v.iter()
                        .map(|r| {
                            Mat4::from_cols(
                                glam::Vec4::new(r[4], r[8], r[12], 0.0),
                                glam::Vec4::new(r[5], r[9], r[13], 0.0),
                                glam::Vec4::new(r[6], r[10], r[14], 0.0),
                                glam::Vec4::new(r[7], r[11], r[15], 1.0),
                            )
                        })
                        .collect()
                })
                .unwrap_or_else(|| vec![Mat4::IDENTITY]);
            let overrides: Vec<Option<String>> = o
                .get("Materials")
                .and_then(|v| {
                    if let ue::Value::Array(a) = v {
                        Some(a.clone())
                    } else {
                        None
                    }
                })
                .unwrap_or_default()
                .iter()
                .map(|v| world.ref_path(ci, v))
                .collect();
            let mp = a.object(&mesh_path).ok();
            for (si, s) in mesh.mesh.sections.iter().enumerate() {
                let mi = s.material as usize;
                let path = overrides.get(mi).cloned().flatten().or_else(|| {
                    let (p, _) = mp.as_ref()?;
                    let o = *mesh.mesh.materials.get(mi)?;
                    if o == 0 { None } else { Some(p.obj_path(o)) }
                });
                let Some(path) = path else { continue };
                let Some(mat) = self.material(a, &path) else {
                    continue;
                };
                let m = &mesh.mesh;
                let origin = Vec3::from(m.bounds_origin);
                let ext = Vec3::from(m.bounds_extent);
                let wo = l2w.transform_point3(origin);
                let prim = view::primitive_uniforms(
                    &l2w,
                    wo,
                    ext * t.scale,
                    m.bounds_radius * t.scale.max_element(),
                    origin - ext,
                    origin + ext,
                    l2w.w_axis.truncate(),
                );
                let primitive = self.gpu.uniform("primitive", &prim);
                let (o3, e3) = (Vec3::from(mesh.mesh.bounds_origin), Vec3::from(mesh.mesh.bounds_extent));
                let mut world_box = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for im in &inst_mats {
                    for k in 0..8 {
                        let c = o3 + e3 * Vec3::new(if k & 1 == 0 { -1.0 } else { 1.0 }, if k & 2 == 0 { -1.0 } else { 1.0 }, if k & 4 == 0 { -1.0 } else { 1.0 });
                        let w = (l2w * *im).transform_point3(c);
                        world_box = (world_box.0.min(w), world_box.1.max(w));
                    }
                }
                self.draws.push(Draw {
                    mesh: mesh.clone(),
                    section: si,
                    material: mat,
                    local_to_world: l2w,
                    primitive,
                    cast_shadow: o.bool("CastShadow").unwrap_or(true) && s.cast_shadow,
                    component: ci,
                    world_box,
                    instances: inst_buf.clone(),
                    cull_distances: (
                        o.get("InstanceStartCullDistance").and_then(|v| if let ue::Value::Int(i) = v { Some(*i as f32) } else { None }).unwrap_or(0.0),
                        o.get("InstanceEndCullDistance").and_then(|v| if let ue::Value::Int(i) = v { Some(*i as f32) } else { None }).unwrap_or(0.0),
                    ),
                });
            }
        }
    }

    pub fn white_buffer(&self) -> wgpu::Buffer {
        self.white.clone()
    }

    pub fn vertex_layout_pub(
        m: &StaticMesh,
        has_color: bool,
    ) -> Vec<wgpu::VertexBufferLayout<'static>> {
        Self::vertex_layout(m, has_color)
    }

    /// Loose constants a draw's vertex factory adds (instanced static meshes).
    pub fn draw_consts(&self, d: usize, pre_view_translation: Vec3) -> Vec<(&'static str, Vec<f32>)> {
        let dr = &self.draws[d];
        if dr.instances.is_none() {
            return Vec::new();
        }
        vec![
            ("InstancedViewTranslation", vec![pre_view_translation.x, pre_view_translation.y, pre_view_translation.z, 0.0]),
            ("InstancingFadeOutParams", dr.fade_params().to_vec()),
        ]
    }

    /// Cached `vertex_layout_for` of draw `d` with `prog`.
    pub fn layout(&self, prog: &Program, d: usize) -> Vec<wgpu::VertexBufferLayout<'static>> {
        let dr = &self.draws[d];
        let m = &dr.mesh.mesh;
        let key = (prog as *const Program as usize, m.vertex_stride, m.num_texcoords, m.full_precision_uvs, dr.mesh.colors.is_some(), dr.instances.is_some());
        self.layouts.borrow_mut().entry(key).or_insert_with(|| Self::vertex_layout_for(prog, m, key.4, key.5)).clone()
    }

    /// Vertex buffer layouts for a program's ATTRIBUTEn inputs, at the shader
    /// registers its signature gives them: buffer 0 position (0), 1 tangents
    /// (1, 2) and texture coordinates (4..), 2 colour (3), 3 the instance
    /// stream (8..14, FInstancedStaticMeshVertexFactory).
    pub fn vertex_layout_for(prog: &Program, m: &StaticMesh, has_color: bool, instanced: bool) -> Vec<wgpu::VertexBufferLayout<'static>> {
        let reg = |idx: u32| prog.vs.reflect.inputs.iter().find(|i| i.1 == "ATTRIBUTE" && i.2 == idx).map(|i| i.0);
        let attr = |idx: u32, format: wgpu::VertexFormat, offset: u64| reg(idx).map(|r| wgpu::VertexAttribute { format, offset, shader_location: r });
        let leak = |v: Vec<wgpu::VertexAttribute>| -> &'static [wgpu::VertexAttribute] { Box::leak(v.into_boxed_slice()) };
        let pos: Vec<_> = attr(0, wgpu::VertexFormat::Float32x3, 0).into_iter().collect();
        let mut vtx: Vec<_> = [attr(1, wgpu::VertexFormat::Unorm8x4, 0), attr(2, wgpu::VertexFormat::Unorm8x4, 4)].into_iter().flatten().collect();
        for k in 0..m.num_texcoords.min(4) {
            let (f, o) = if m.full_precision_uvs { (wgpu::VertexFormat::Float32x2, 8 + 8 * k as u64) } else { (wgpu::VertexFormat::Float16x2, 8 + 4 * k as u64) };
            vtx.extend(attr(4 + k, f, o));
        }
        let col: Vec<_> = attr(3, wgpu::VertexFormat::Unorm8x4, 0).into_iter().collect();
        let mut out = vec![
            wgpu::VertexBufferLayout { array_stride: 12, step_mode: wgpu::VertexStepMode::Vertex, attributes: leak(pos) },
            wgpu::VertexBufferLayout { array_stride: m.vertex_stride as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: leak(vtx) },
            wgpu::VertexBufferLayout { array_stride: if has_color { 4 } else { 0 }, step_mode: wgpu::VertexStepMode::Vertex, attributes: leak(col) },
        ];
        if instanced {
            let inst: Vec<_> = (8..15).filter_map(|i| attr(i, wgpu::VertexFormat::Float32x4, (i as u64 - 8) * 16)).collect();
            out.push(wgpu::VertexBufferLayout { array_stride: 112, step_mode: wgpu::VertexStepMode::Instance, attributes: leak(inst) });
        }
        out
    }

    /// Vertex buffer layouts for FLocalVertexFactory's inputs (ATTRIBUTE0 position,
    /// 1 tangent X, 2 tangent Z, 3 colour, 4.. texture coordinates).
    fn vertex_layout(m: &StaticMesh, has_color: bool) -> Vec<wgpu::VertexBufferLayout<'static>> {
        let pos: &'static [wgpu::VertexAttribute] = &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }];
        let mut tangent = vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Unorm8x4,
                offset: 0,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Unorm8x4,
                offset: 4,
                shader_location: 2,
            },
        ];
        for k in 0..m.num_texcoords.min(4) {
            tangent.push(if m.full_precision_uvs {
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float32x2,
                    offset: 8 + 8 * k as u64,
                    shader_location: 4 + k,
                }
            } else {
                wgpu::VertexAttribute {
                    format: wgpu::VertexFormat::Float16x2,
                    offset: 8 + 4 * k as u64,
                    shader_location: 4 + k,
                }
            });
        }
        let tangent: &'static [wgpu::VertexAttribute] = Box::leak(tangent.into_boxed_slice());
        let color: &'static [wgpu::VertexAttribute] = &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Unorm8x4,
            offset: 0,
            shader_location: 3,
        }];
        vec![
            wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: pos,
            },
            wgpu::VertexBufferLayout {
                array_stride: m.vertex_stride as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: tangent,
            },
            wgpu::VertexBufferLayout {
                array_stride: if has_color { 4 } else { 0 },
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: color,
            },
        ]
    }

    /// Bind groups for a material program: View, Primitive and Material
    /// uniform buffers at the slots the shader records name, material
    /// textures and samplers at theirs; anything else gets a zero buffer or
    /// a dummy texture (and is reported).
    pub fn bind_groups(
        &self,
        prog: &Program,
        mat: usize,
        view: &wgpu::Buffer,
        prim: &wgpu::Buffer,
    ) -> Vec<wgpu::BindGroup> {
        self.bind_groups_with(prog, mat, view, prim, &[])
    }

    /// As `bind_groups`, filling the shader's loose constants ($Globals) from
    /// `consts` by parameter name (decoded from the shader record).
    pub fn bind_groups_with(
        &self,
        prog: &Program,
        mat: usize,
        view: &wgpu::Buffer,
        prim: &wgpu::Buffer,
        consts: &[(&str, Vec<f32>)],
    ) -> Vec<wgpu::BindGroup> {
        let stages = [(Some(&prog.vs), &prog.groups[0]), (prog.ps.as_ref(), &prog.groups[1])];
        self.stage_groups(&stages, mat, view, prim, consts)
    }

    /// One bind group per (stage, layout): the stage's resources from its
    /// material shader record. They are kept: the next frame only writes the
    /// loose constants that changed.
    pub fn stage_groups(
        &self,
        stages: &[(Option<&program::Stage>, &wgpu::BindGroupLayout)],
        mat: usize,
        view: &wgpu::Buffer,
        prim: &wgpu::Buffer,
        consts: &[(&str, Vec<f32>)],
    ) -> Vec<wgpu::BindGroup> {
        let key = GroupKey {
            stages: stages
                .iter()
                .map(|&(st, layout)| (st.map_or(0, |s| s.dxbc.as_ptr() as usize), layout.clone()))
                .collect(),
            mat,
            view: view.clone(),
            prim: prim.clone(),
        };
        let mut cache = self.groups.borrow_mut();
        if cache.depth != self.scene_depth {
            cache.made.clear();
            cache.depth = self.scene_depth.clone();
        }
        let frame = self.frame.get();
        let entry = cache.made.entry(key).or_insert_with(|| self.stage_plan(stages, mat));
        if entry.frame != frame {
            entry.frame = frame;
            entry.used = 0;
        }
        // Without loose constants every use of a frame is the same.
        let n = if entry.loose.is_empty() { 0 } else { entry.used };
        entry.used += 1;
        let data: Vec<Vec<u8>> = entry
            .loose
            .iter()
            .map(|(size, fields)| {
                let mut data = vec![0u8; *size];
                for &(o, most, name) in fields {
                    if let Some((_, v)) = consts.iter().find(|c| c.0 == name) {
                        let bytes: &[u8] = bytemuck::cast_slice(v);
                        let n = bytes.len().min(most);
                        if o + n <= data.len() {
                            data[o..o + n].copy_from_slice(&bytes[..n]);
                        }
                    }
                }
                data
            })
            .collect();
        if let Some((groups, buffers)) = entry.uses.get_mut(n) {
            for ((buffer, held), data) in buffers.iter_mut().zip(data) {
                if *held != data {
                    self.gpu.queue.write_buffer(buffer, 0, &data);
                    *held = data;
                }
            }
            return groups.clone();
        }
        let buffers: Vec<(wgpu::Buffer, Vec<u8>)> = data.into_iter().map(|d| (self.gpu.uniform("globals", &d), d)).collect();
        let groups = self.make_groups(stages, mat, view, prim, entry, &buffers);
        entry.uses.push((groups.clone(), buffers));
        groups
    }

    /// Whether any of `stages` has one of `consts` among its loose constants.
    fn stages_read(
        &self,
        stages: &[(Option<&program::Stage>, &wgpu::BindGroupLayout)],
        mat: usize,
        view: &wgpu::Buffer,
        prim: &wgpu::Buffer,
        consts: &[(&str, Vec<f32>)],
    ) -> bool {
        let key = GroupKey {
            stages: stages
                .iter()
                .map(|&(st, layout)| (st.map_or(0, |s| s.dxbc.as_ptr() as usize), layout.clone()))
                .collect(),
            mat,
            view: view.clone(),
            prim: prim.clone(),
        };
        // unknown stages: assume they do
        self.groups.borrow().made.get(&key).is_none_or(|e| e.loose.iter().any(|(_, fields)| fields.iter().any(|f| consts.iter().any(|c| c.0 == f.2))))
    }

    /// What the shader records of a draw's stages bind, read once.
    fn stage_plan(&self, stages: &[(Option<&program::Stage>, &wgpu::BindGroupLayout)], mat: usize) -> StageGroups {
        let gm = &self.gpu_materials[mat];
        let sm = gm.instance.shader_map();
        let mut loose = Vec::new();
        let stages = stages
            .iter()
            .map(|&(st, _)| {
                let Some(st) = st else {
                    return (ue::shrec::Bindings::default(), Vec::new());
                };
                let rec = sm.shaders.iter().find(|s| s.dxbc == st.dxbc);
                let b = rec.and_then(|s| ue::shrec::material(&s.record)).unwrap_or_default();
                if std::env::var_os("APOLLO_PARAMS_DEBUG").is_some() {
                    let ty = rec.map(|r| r.ty.clone()).unwrap_or_default();
                    eprintln!("binds {} {ty}: cbs {:?} view {:?} prim {:?} material {:?} tex {:?}", gm.instance.path, st.reflect.cbuffers, b.ub("FViewUniformShaderParameters"), b.ub("FPrimitiveUniformShaderParameters"), b.material, b.textures2d);
                }
                let constants = st
                    .reflect
                    .cbuffers
                    .iter()
                    .map(|&(slot, size)| {
                        if b.ub("FViewUniformShaderParameters") == Some(slot) {
                            return Constants::View;
                        } else if b.ub("FPrimitiveUniformShaderParameters") == Some(slot) {
                            return Constants::Primitive;
                        } else if b.material == Some(slot) {
                            return Constants::Material;
                        }
                        // loose constants of this shader type
                        let mut params = rec
                            .and_then(|r| ue::shrec::params(&r.ty, &r.record, r.params_start?))
                            .unwrap_or_default();
                        // FInstancedStaticMeshVertexFactoryShaderParameters
                        // (Bind 0x8f5be0): two FShaderParameters before the type's own
                        if let Some(r) = rec.filter(|r| r.vertex_factory.as_deref() == Some("FInstancedStaticMeshVertexFactory")) {
                            if let Some(a) = r.vf_params_start {
                                for (k, name) in ["InstancedViewTranslation", "InstancingFadeOutParams"].into_iter().enumerate() {
                                    let o = a + k * 6;
                                    if let Some(b) = r.record.get(o..o + 6) {
                                        let u = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
                                        params.push(ue::shrec::Param { name, kind: 'P', slot: u(0), size: u(2), buffer: u(4) });
                                    }
                                }
                            }
                        }
                        if std::env::var_os("APOLLO_PARAMS_DEBUG").is_some() {
                            let ty = rec.map(|r| r.ty.clone()).unwrap_or_default();
                            eprintln!("params {ty} cb{slot}: {:?}", params.iter().filter(|p| p.kind == 'P').map(|p| (p.name, p.buffer, p.slot, p.size)).collect::<Vec<_>>());
                        }
                        let fields = params
                            .iter()
                            .filter(|p| p.kind == 'P' && p.bound() && p.buffer as u32 == slot)
                            .map(|p| (p.slot as usize, p.size as usize, p.name))
                            .collect();
                        loose.push(((size as usize * 16).max(16), fields));
                        Constants::Loose(loose.len() - 1)
                    })
                    .collect();
                (b, constants)
            })
            .collect();
        StageGroups { stages, loose, uses: Vec::new(), frame: self.frame.get(), used: 0 }
    }

    /// The bind groups of a draw's stages, with `loose` as their
    /// loose-constant buffers.
    fn make_groups(
        &self,
        stages: &[(Option<&program::Stage>, &wgpu::BindGroupLayout)],
        mat: usize,
        view: &wgpu::Buffer,
        prim: &wgpu::Buffer,
        plan: &StageGroups,
        loose: &[(wgpu::Buffer, Vec<u8>)],
    ) -> Vec<wgpu::BindGroup> {
        let gm = &self.gpu_materials[mat];
        let mut out = Vec::new();
        for (&(st, layout), (b, constants)) in stages.iter().zip(&plan.stages) {
            let mut bufs: Vec<(u32, wgpu::Buffer)> = Vec::new();
            let mut views: Vec<(u32, wgpu::TextureView)> = Vec::new();
            let mut samplers: Vec<(u32, wgpu::Sampler)> = Vec::new();
            if let Some(st) = st {
                for (&(slot, _), from) in st.reflect.cbuffers.iter().zip(constants) {
                    let buf = match from {
                        Constants::View => view.clone(),
                        Constants::Primitive => prim.clone(),
                        Constants::Material => gm.uniform.clone(),
                        Constants::Loose(i) => loose[*i].0.clone(),
                    };
                    bufs.push((slot, buf));
                }
                for &(slot, _) in &st.reflect.textures {
                    let t = b
                        .textures2d
                        .iter()
                        .find(|t| t.1 == slot)
                        .and_then(|t| gm.textures2d.get(t.0 as usize))
                        .or_else(|| {
                            b.cubes
                                .iter()
                                .find(|t| t.1 == slot)
                                .and_then(|t| gm.cubes.get(t.0 as usize))
                        });
                    let scene = b.scene.iter().find(|s| s.1 == slot && s.0 == "SceneDepthTexture").and(self.scene_depth.as_ref());
                    views.push((
                        slot,
                        t.map(|t| t.0.clone()).or_else(|| scene.cloned()).unwrap_or_else(|| self.dummy_view()),
                    ));
                }
                for &(slot, _) in &st.reflect.samplers {
                    let s = b
                        .samplers2d
                        .iter()
                        .find(|t| t.1 == slot)
                        .and_then(|t| gm.textures2d.get(t.0 as usize))
                        .or_else(|| {
                            b.cube_samplers
                                .iter()
                                .find(|t| t.1 == slot)
                                .and_then(|t| gm.cubes.get(t.0 as usize))
                        });
                    samplers.push((
                        slot,
                        s.map(|t| t.1.clone())
                            .unwrap_or_else(|| self.gpu.device.create_sampler(&Default::default())),
                    ));
                }
            }
            let mut entries: Vec<wgpu::BindGroupEntry> = Vec::new();
            for (slot, b) in &bufs {
                entries.push(wgpu::BindGroupEntry {
                    binding: wgsl::CB_BASE + slot,
                    resource: b.as_entire_binding(),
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
            out.push(
                self.gpu
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: None,
                        layout,
                        entries: &entries,
                    }),
            );
        }
        out
    }

    #[allow(dead_code)]
    fn zero_buffer(&self, size: usize) -> wgpu::Buffer {
        self.gpu.uniform("zero", &vec![0u8; size.max(16)])
    }

    fn dummy_view(&self) -> wgpu::TextureView {
        let tex = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dummy"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        tex.create_view(&Default::default())
    }

    /// Base pass into the GBuffer (FBasePassOpaqueDrawingPolicyFactory with
    /// FNoLightMapPolicy: the level has no built lighting).
    /// `world_to_clip` culls draws outside the view frustum.
    pub fn base_pass(&mut self, enc: &mut wgpu::CommandEncoder, t: &Targets, view: &wgpu::Buffer, world_to_clip: Mat4, pre_view_translation: Vec3) {
        // The first pass of a frame.
        self.frame.set(self.frame.get() + 1);
        let mut items = Vec::new();
        for d in 0..self.draws.len() {
            if !self.draws[d].visible(world_to_clip, true) {
                continue;
            }
            let mat = self.draws[d].material;
            let vf = self.draws[d].vertex_factory();
            let tessellated = self.draws[d].instances.is_none() && self.is_tess(mat, vf, "TBasePassHSFNoLightMapPolicy");
            let prog = if tessellated {
                self.material_tess_program(
                    mat,
                    vf,
                    ["TBasePassVSFNoLightMapPolicy", "TBasePassHSFNoLightMapPolicy", "TBasePassDSFNoLightMapPolicy", "TBasePassPSFNoLightMapPolicy"],
                )
            } else {
                self.material_program(mat, vf, "TBasePassVSFNoLightMapPolicy", Some("TBasePassPSFNoLightMapPolicy"))
            };
            if std::env::var_os("APOLLO_DRAW_DEBUG").is_some() {
                eprintln!("draw {} mat {} prog {}", self.draws[d].mesh.mesh.name, self.gpu_materials[mat].instance.path, prog.is_some());
            }
            let Some(prog) = prog else {
                continue;
            };
            let tslot = if tessellated {
                match self.record_tess(enc, &prog, d, view, &[]) {
                    Some(t) => Some(t),
                    None => continue,
                }
            } else {
                None
            };
            let dr = &self.draws[d];
            let base = &self.gpu_materials[mat].instance.base;
            let key = PipeKey {
                vertex: if tessellated { Vec::new() } else { self.layout(&prog, d) },
                colors: vec![
                    SCENE_COLOR,
                    GBUFFER_A,
                    GBUFFER_8,
                    GBUFFER_C,
                    GBUFFER_8,
                    GBUFFER_8,
                ],
                depth: Some(DEPTH),
                states: States {
                    cull: if base.two_sided {
                        None
                    } else {
                        Some(wgpu::Face::Back)
                    },
                    front_ccw: dr.local_to_world.determinant() >= 0.0,
                    ..Default::default()
                },
                topology: wgpu::PrimitiveTopology::TriangleList,
            };
            let pipe = prog.pipeline(&self.gpu, &key);
            let consts = self.draw_consts(d, pre_view_translation);
            let mut groups = self.bind_groups_with(&prog, mat, view, &dr.primitive, &consts);
            let slot = tslot.map(|(slot, g)| {
                groups.push(g);
                slot
            });
            items.push((d, pipe, groups, slot));
        }
        self.tess.flush(&self.gpu, enc);
        let views: Vec<wgpu::TextureView> = std::iter::once(&t.scene_color)
            .chain(t.gbuffer.iter())
            .map(|x| x.create_view(&Default::default()))
            .collect();
        let mut gb_views = views.clone();
        gb_views.push(t.gbuffer[4].create_view(&Default::default()));
        let depth = t.depth.create_view(&Default::default());
        let color_atts: Vec<Option<wgpu::RenderPassColorAttachment>> = gb_views
            .iter()
            .take(6)
            .map(|v| {
                Some(wgpu::RenderPassColorAttachment {
                    view: v,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("BasePass"),
            color_attachments: &color_atts,
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Store,
                }),
            }),
            timestamp_writes: crate::gpu::stamp("base pass"),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for (d, pipe, groups, slot) in &items {
            let dr = &self.draws[*d];
            let s = &dr.mesh.mesh.sections[dr.section];
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &groups[0], &[]);
            pass.set_bind_group(1, &groups[1], &[]);
            if let Some(slot) = slot {
                pass.set_bind_group(2, &groups[2], &[]);
                pass.set_index_buffer(self.tess.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed_indirect(self.tess.indirect_buffer(), *slot as u64 * 20);
                continue;
            }
            pass.set_vertex_buffer(0, dr.mesh.positions.slice(..));
            pass.set_vertex_buffer(1, dr.mesh.vertices.slice(..));
            pass.set_vertex_buffer(2, dr.mesh.colors.as_ref().unwrap_or(&self.white).slice(..));
            let n = match &dr.instances {
                Some((b, n)) => {
                    pass.set_vertex_buffer(3, b.slice(..));
                    *n
                }
                None => 1,
            };
            pass.set_index_buffer(dr.mesh.indices.slice(..), dr.mesh.index_format);
            pass.draw_indexed(s.first_index..s.first_index + s.triangles * 3, 0, 0..n);
        }
    }
}
