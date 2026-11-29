//! Units in a world: resources with their GPU meshes and materials, instances
//! with node transforms (BitSquid's scene graph: parent indices, local poses).

use std::collections::HashMap;
use std::rc::Rc;

use glam::{Mat4, Vec3};

use crate::gpu::{Gpu, Texture, dds};
use crate::res::bundle::{Bundles, kind};
use crate::res::hash::{h32, h64};
use crate::res::material::{self, Material};
use crate::res::unit::{self, Unit};

pub struct GpuMesh {
    pub vertices: wgpu::Buffer,
    /// Always u32 (the HS and tessellator read indices from storage).
    pub indices: wgpu::Buffer,
    pub stride: u32,
    pub count: u32,
    pub elements: Vec<unit::VertexElement>,
    pub bounds: [f32; 7],
}

pub struct MaterialRes {
    pub mat: Material,
    pub textures: Vec<(u32, Rc<Texture>)>,
}

pub struct UnitRes {
    pub name: String,
    pub state_machine: Option<crate::anim::StateMachine>,
    pub anims: Vec<Option<Rc<crate::anim::Animation>>>,
    pub bone_nodes: Vec<Option<usize>>,
    pub unit: Unit,
    pub meshes: Vec<GpuMesh>,
    /// Material per (mesh, batch), resolved from the unit's material resource.
    pub batch_materials: Vec<Vec<Option<Rc<MaterialRes>>>>,
}

/// Loads resources once and keeps them by name.
pub struct Resources {
    pub bundles: Bundles,
    textures: HashMap<u64, Rc<Texture>>,
    materials: HashMap<u64, Vec<Rc<MaterialRes>>>,
    units: HashMap<u64, Rc<UnitRes>>,
    pub white: Rc<Texture>,
}

fn element_size(format: u32) -> u32 {
    match format {
        0 => 4,
        1 => 8,
        2 => 12,
        3 => 16,
        _ => 4,
    }
}

pub fn semantic_of(name: &str) -> Option<u32> {
    Some(match name {
        "POSITION" => 0,
        "NORMAL" => 1,
        "TANGENT" => 2,
        "BINORMAL" => 3,
        "TEXCOORD" => 4,
        "COLOR" => 5,
        "BLENDINDICES" => 6,
        "BLENDWEIGHT" | "BLENDWEIGHTS" => 7,
        _ => return None,
    })
}

impl GpuMesh {
    /// Byte offset and format of an element, by semantic and set.
    pub fn element(&self, semantic: u32, set: u32) -> Option<(u32, u32)> {
        let mut off = 0;
        let mut seen = 0;
        for e in &self.elements {
            if e.semantic == semantic {
                if seen == set {
                    return Some((off, e.format));
                }
                seen += 1;
            }
            off += element_size(e.format);
        }
        None
    }
}

impl Resources {
    pub fn new(gpu: &Gpu, bundles: Bundles) -> Self {
        let white = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("white"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
        });
        gpu.queue.write_texture(
            white.as_image_copy(),
            &[255, 255, 255, 255],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let view = white.create_view(&Default::default());
        let srgb = white.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
            ..Default::default()
        });
        Resources {
            bundles,
            textures: HashMap::new(),
            materials: HashMap::new(),
            units: HashMap::new(),
            white: Rc::new(Texture {
                texture: white,
                view,
                srgb: Some(srgb),
                size: [1, 1],
            }),
        }
    }

    pub fn texture(&mut self, gpu: &Gpu, name: &str) -> Rc<Texture> {
        let h = h64(name);
        if let Some(t) = self.textures.get(&h) {
            return t.clone();
        }
        let t = match self.bundles.get(kind::texture(), h).map(dds::parse) {
            Some(Ok(d)) => Rc::new(gpu.texture(name, &d)),
            Some(Err(e)) => {
                crate::render::program::log(&format!("texture {name}: {e}"));
                self.white.clone()
            }
            None => {
                crate::render::program::log(&format!("texture {name} missing"));
                self.white.clone()
            }
        };
        self.textures.insert(h, t.clone());
        t
    }

    pub fn materials(&mut self, gpu: &Gpu, name: &str) -> Vec<Rc<MaterialRes>> {
        let h = h64(name);
        if let Some(m) = self.materials.get(&h) {
            return m.clone();
        }
        let list = match self.bundles.get(kind::material(), h).map(material::parse) {
            Some(Ok(ms)) => ms,
            Some(Err(e)) => {
                crate::render::program::log(&format!("material {name}: {e}"));
                Vec::new()
            }
            None => Vec::new(),
        };
        let out: Vec<Rc<MaterialRes>> = list
            .into_iter()
            .map(|m| {
                let textures = m
                    .textures
                    .iter()
                    .map(|(slot, t)| (*slot, self.texture(gpu, t)))
                    .collect();
                Rc::new(MaterialRes { mat: m, textures })
            })
            .collect();
        self.materials.insert(h, out.clone());
        out
    }

    pub fn unit(&mut self, gpu: &Gpu, name: &str) -> Option<Rc<UnitRes>> {
        let h = h64(name);
        if let Some(u) = self.units.get(&h) {
            return Some(u.clone());
        }
        let data = self.bundles.get(kind::unit(), h)?;
        let u = match unit::parse(data) {
            Ok(u) => u,
            Err(e) => {
                crate::render::program::log(&format!("unit {name}: {e}"));
                return None;
            }
        };
        let meshes: Vec<GpuMesh> = u
            .meshes
            .iter()
            .map(|m| {
                use wgpu::util::DeviceExt;
                let vertices = gpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(name),
                        contents: &pad4(&m.vertices),
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
                    });
                let n = m.index_count() as usize;
                let idx: Vec<u32> = if m.index32() {
                    m.indices
                        .chunks_exact(4)
                        .take(n)
                        .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
                        .collect()
                } else {
                    m.indices
                        .chunks_exact(2)
                        .take(n)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]) as u32)
                        .collect()
                };
                let indices = gpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(name),
                        contents: bytemuck::cast_slice(&idx),
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::STORAGE,
                    });
                GpuMesh {
                    vertices,
                    indices,
                    stride: m.stride(),
                    count: m.vertex_count(),
                    elements: m.elements.clone(),
                    bounds: m.bounds,
                }
            })
            .collect();
        let mats = self.materials(gpu, name);
        let batch_materials = u
            .meshes
            .iter()
            .map(|m| {
                m.batches
                    .iter()
                    .map(|b| {
                        mats.iter()
                            .find(|x| x.mat.name == h32(&b.material))
                            .cloned()
                    })
                    .collect()
            })
            .collect();
        let state_machine = (!u.state_machine.is_empty())
            .then(|| {
                self.bundles
                    .get_named(kind::state_machine(), &u.state_machine)
                    .and_then(crate::anim::parse_state_machine)
            })
            .flatten();
        let anims = state_machine.as_ref().map_or(Vec::new(), |sm| {
            sm.states
                .iter()
                .map(|s| {
                    self.bundles
                        .get_named(kind::animation(), &s.animation)
                        .and_then(crate::anim::Animation::parse)
                        .map(Rc::new)
                })
                .collect()
        });
        let bone_nodes = self
            .bundles
            .get_named(kind::bones(), &u.bones)
            .map(crate::anim::parse_bones)
            .unwrap_or_default()
            .iter()
            .map(|b| u.node(h32(b)))
            .collect();
        let r = Rc::new(UnitRes {
            name: name.to_string(),
            state_machine,
            anims,
            bone_nodes,
            unit: u,
            meshes,
            batch_materials,
        });
        self.units.insert(h, r.clone());
        Some(r)
    }
}

fn pad4(b: &[u8]) -> Vec<u8> {
    let mut v = b.to_vec();
    v.resize(b.len().next_multiple_of(4).max(4), 0);
    v
}

/// A unit in a world.
pub struct Instance {
    pub res: Rc<UnitRes>,
    /// The unit's pose (spawn position, or set by script on node 0).
    pub pose: Mat4,
    pub player: Option<crate::anim::Player>,
    pub local: Vec<Mat4>,
    pub world: Vec<Mat4>,
    /// Visibility of each mesh instance (groups toggle sets of them).
    pub visible: Vec<bool>,
    pub alive: bool,
}

impl Instance {
    pub fn new(res: Rc<UnitRes>, pose: Mat4) -> Self {
        let mut local = res.unit.local.clone();
        if local.is_empty() {
            local.push(Mat4::IDENTITY);
        }
        let base0 = local[0];
        // Spawning sets the root node's pose.
        local[0] = pose * base0;
        let n = local.len();
        let visible = vec![true; res.unit.instances.len()];
        let mut i = Instance {
            player: None,
            pose,
            res,
            local,
            world: vec![Mat4::IDENTITY; n],
            visible,
            alive: true,
        };
        i.update_world();
        i
    }

    /// Advances the animation and rebuilds the node transforms.
    pub fn animate(&mut self, dt: f32) {
        if let Some(p) = &mut self.player {
            p.update(dt);
            p.apply(&mut self.local, self.pose);
        } else {
            self.local[0] = self.pose
                * self
                    .res
                    .unit
                    .local
                    .first()
                    .copied()
                    .unwrap_or(Mat4::IDENTITY);
        }
        self.update_world();
    }

    pub fn update_world(&mut self) {
        let parents = &self.res.unit.parents;
        for i in 0..self.local.len() {
            let p = parents.get(i).copied().unwrap_or(-1);
            self.world[i] = if p >= 0 && (p as usize) < i {
                self.world[p as usize] * self.local[i]
            } else {
                self.local[i]
            };
        }
    }

    /// Starts the unit's state machine, if it has one.
    pub fn start_animation(&mut self) {
        if let Some(sm) = self.res.state_machine.clone() {
            self.player = Some(crate::anim::Player::new(
                sm,
                self.res.anims.clone(),
                self.res.bone_nodes.clone(),
            ));
        }
    }

    pub fn node(&self, name: &str) -> Option<usize> {
        self.res.unit.node(h32(name))
    }

    pub fn node_position(&self, name: &str) -> Vec3 {
        self.node(name)
            .map_or(Vec3::ZERO, |n| self.world[n].w_axis.truncate())
    }

    pub fn set_group_visible(&mut self, group: &str, on: bool) {
        let g = h32(group);
        if let Some((_, list)) = self.res.unit.groups.iter().find(|(n, _)| *n == g) {
            for &m in list {
                if let Some(v) = self.visible.get_mut(m as usize) {
                    *v = on;
                }
            }
        }
    }
}
