//! The rock on the GPU: the density field, gradient + ambient occlusion and
//! floater volumes (rendered a thin slice at a time, as the original's
//! geometry shaders routed instances to 3D slices), marching cubes into
//! thick-slice vertex buffers (a compute shader in place of stream out), and
//! the passes that draw it.
use bytemuck::{Pod, Zeroable};

use crate::Error;
use crate::field::Field;
use crate::gpu::{Gpu, Samplers};
use crate::nma::{Node, Value};
use crate::slices::Work;

pub const FIELD_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
pub const AMBO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub const FLOATER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgb10a2Unorm;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Bytes per vertex: position + ambient occlusion, normal.
pub const VERTEX: u64 = 32;
/// Most slices of one kind built in a frame (MAX_INSTANCES).
const MAX_JOBS: u64 = 256;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct RockCB {
    pub voxel_dim: [f32; 4],
    pub inv_voxel_dim: [f32; 4],
    pub inv_voxel_dim_m1: [f32; 4],
    pub ws_voxel_size: [f32; 4],
    pub uvw_to_ws_y: [f32; 4],
    pub octave: [[f32; 16]; 4],
    pub prewarp: [[f32; 16]; 4],
    pub time: [f32; 4],
    pub eye: [f32; 4],
    pub look_at: [f32; 4],
}

/// A constant buffer's array or vector from a `.nma`, by parameter name.
pub fn nma_constants(scene: &Node, cb: &str, param: &str) -> Result<Vec<f64>, Error> {
    fn find<'a>(n: &'a Node, cb: &str) -> Option<&'a Node> {
        if n.kind == "ConstantBuffer" && n.name == cb {
            return Some(n);
        }
        for (_, v) in &n.fields {
            if let Value::Nodes(ns) = v {
                for c in ns {
                    if let Some(f) = find(c, cb) {
                        return Some(f);
                    }
                }
            }
        }
        None
    }
    let node = find(scene, cb).ok_or_else(|| format!("constant buffer {cb}"))?;
    for c in node.nodes("constants") {
        if c.text("paramName") == param {
            return Ok(match c.get("value") {
                Some(Value::Nums(v)) => v.clone(),
                Some(Value::Num(v)) => vec![*v],
                _ => Vec::new(),
            });
        }
    }
    Err(format!("{cb}.{param}").into())
}

fn f32s(v: &[f64]) -> Vec<u8> {
    v.iter().flat_map(|x| (*x as f32).to_le_bytes()).collect()
}

fn u32s(v: &[f64]) -> Vec<u8> {
    v.iter()
        .flat_map(|x| (*x as i32 as u32).to_le_bytes())
        .collect()
}

pub struct Rock {
    pub field: wgpu::Texture,
    pub ambo: wgpu::Texture,
    pub floaters: [wgpu::Texture; 3],
    pub field_view: wgpu::TextureView,
    pub ambo_view: wgpu::TextureView,
    pub vbs: Vec<wgpu::Buffer>,
    pub args: Vec<wgpu::Buffer>,
    pub capacity: u64,
    pub cb: wgpu::Buffer,
    field_cb: wgpu::Buffer,
    field_jobs: wgpu::Buffer,
    pass_jobs: [wgpu::Buffer; 4],
    // Kept alive: the bind groups hold them.
    _floater_cb: [wgpu::Buffer; 4],
    /// One slice of each volume's format. Slices are drawn here and copied
    /// in: wgpu's WebGPU backend drops `depth_slice`, so a 3D texture cannot
    /// be drawn into directly in browsers.
    stage: [wgpu::Texture; 3],
    mc_slices: wgpu::Buffer,
    field_pipe: wgpu::RenderPipeline,
    ambo_pipe: wgpu::RenderPipeline,
    floater_start_pipe: wgpu::RenderPipeline,
    floater_max_pipe: wgpu::RenderPipeline,
    mc_pipe: wgpu::ComputePipeline,
    field_bg: wgpu::BindGroup,
    pass_bg: [wgpu::BindGroup; 4],
    mc_bg: Vec<wgpu::BindGroup>,
    pub depth: u32,
    pub grid: u32,
}

fn shader(gpu: &Gpu, name: &str, parts: &[&str]) -> wgpu::ShaderModule {
    let src: String = parts.concat();
    gpu.device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(name),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        })
}

pub const COMMON: &str = include_str!("../shaders/common.wgsl");

fn slice_pipeline(
    gpu: &Gpu,
    m: &wgpu::ShaderModule,
    fs: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(fs),
            layout: None,
            vertex: wgpu::VertexState {
                module: m,
                entry_point: Some("vs_quad"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: m,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        })
}

impl Rock {
    /// `noise`: hypernoise16_00..03 views.
    pub fn new(
        gpu: &Gpu,
        s: &Samplers,
        scene: &Node,
        grid: u32,
        depth: u32,
        ring: u32,
        noise: &[wgpu::TextureView; 4],
    ) -> Result<Self, Error> {
        let vol = |label: &str, f| {
            gpu.target_dim(label, [grid, grid, depth], f, 1, wgpu::TextureDimension::D3)
        };
        let field = vol("rockVolumeTex", FIELD_FORMAT);
        let ambo = vol("rockGradAmboTex", AMBO_FORMAT);
        let floaters = [
            vol("rockFloaterTexA", FLOATER_FORMAT),
            vol("rockFloaterTexB", FLOATER_FORMAT),
            vol("rockFloaterTexC", FLOATER_FORMAT),
        ];
        let field_view = field.create_view(&Default::default());
        let ambo_view = ambo.create_view(&Default::default());
        let fl_views: Vec<_> = floaters
            .iter()
            .map(|t| t.create_view(&Default::default()))
            .collect();

        // 21500000 bytes per million voxels of the ring, split in thick slices.
        let thick = ring.div_ceil(12) as usize;
        let voxels = f64::from(grid * grid) * f64::from(ring);
        let total = 21_500_000.0 * voxels / 1e6;
        let capacity = ((total / thick as f64) as u64 / VERTEX / 3 * 3).max(3 * 4096) * 2;
        let vbs: Vec<_> = (0..thick)
            .map(|i| {
                gpu.buffer(
                    &format!("mc_vb_{i:03}"),
                    capacity * VERTEX,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX,
                )
            })
            .collect();
        let args: Vec<_> = (0..thick)
            .map(|_| {
                gpu.buffer_init(
                    "mc args",
                    bytemuck::cast_slice(&[0u32, 1, 0, 0]),
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
                )
            })
            .collect();

        let cb = gpu.uniform("g_GlobalRockCB", std::mem::size_of::<RockCB>() as u64);
        let field_cb = gpu.uniform("g_FieldDataCB", 102 * 16);
        let field_jobs = gpu.buffer("field slices", MAX_JOBS * 48, wgpu::BufferUsages::STORAGE);
        let pass_jobs = std::array::from_fn(|_| {
            gpu.buffer("slices", MAX_JOBS * 16, wgpu::BufferUsages::STORAGE)
        });
        let floater_cb: [wgpu::Buffer; 4] =
            std::array::from_fn(|_| gpu.uniform("floater ShaderCB", 16));
        // floater_group_1..3: pass and ray_sign_mult.
        let fcb = [
            [0.0f32, 1.0, 1.0, 1.0],
            [0.0, 1.0, 1.0, 1.0],
            [1.0, -1.0, -1.0, -1.0],
            [2.0, 1.0, 1.0, -1.0],
        ];
        for (b, v) in floater_cb.iter().zip(fcb) {
            gpu.queue.write_buffer(b, 0, bytemuck::cast_slice(&v));
        }
        let mc_slices = gpu.buffer(
            "rock_thickSliceInfo",
            16 * MAX_JOBS,
            wgpu::BufferUsages::STORAGE,
        );

        // Look-up tables from sceneBS.nma.
        let c = |cb: &str, p: &str| nma_constants(scene, cb, p);
        let mut ambo_lut = Vec::new();
        ambo_lut.extend(f32s(&c("g_ambo_lut", "ambo_dist")?));
        ambo_lut.extend(f32s(&c("g_ambo_lut", "occlusion_amt")?));
        ambo_lut.extend(f32s(&c("g_ambo_lut", "g_ray_dirs_32")?));
        ambo_lut.extend(f32s(&c("g_ambo_lut", "g_ray_dirs_64")?));
        if ambo_lut.len() != (16 + 16 + 32 + 64) * 16 {
            return Err("g_ambo_lut sizes".into());
        }
        let ambo_lut = gpu.buffer_init("g_ambo_lut", &ambo_lut, wgpu::BufferUsages::UNIFORM);
        let mut mc_lut = u32s(&c("g_mc_lut", "case_to_numpolys")?);
        for p in [
            "cornerAmask0123",
            "cornerAmask4567",
            "cornerBmask0123",
            "cornerBmask4567",
            "vec_start",
            "vec_dir",
        ] {
            mc_lut.extend(f32s(&c("g_mc_lut", p)?));
        }
        if mc_lut.len() != (256 + 72) * 16 {
            return Err("g_mc_lut sizes".into());
        }
        let mc_lut = gpu.buffer_init("g_mc_lut", &mc_lut, wgpu::BufferUsages::STORAGE);
        let tri = u32s(&c("g_mc_lut2", "g_triTable")?);
        if tri.len() != 1280 * 16 {
            return Err("g_mc_lut2 size".into());
        }
        let tri = gpu.buffer_init("g_mc_lut2", &tri, wgpu::BufferUsages::STORAGE);

        let field_mod = shader(
            gpu,
            "field",
            &[COMMON, include_str!("../shaders/field.wgsl")],
        );
        let ambo_mod = shader(gpu, "ambo", &[COMMON, include_str!("../shaders/ambo.wgsl")]);
        let mc_mod = shader(gpu, "mc", &[COMMON, include_str!("../shaders/mc.wgsl")]);
        let field_pipe = slice_pipeline(gpu, &field_mod, "fs_field", FIELD_FORMAT);
        let ambo_pipe = slice_pipeline(gpu, &ambo_mod, "fs_ambo", AMBO_FORMAT);
        let floater_start_pipe = slice_pipeline(gpu, &ambo_mod, "fs_floater_start", FLOATER_FORMAT);
        let floater_max_pipe = slice_pipeline(gpu, &ambo_mod, "fs_floater_max", FLOATER_FORMAT);
        let mc_pipe = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("mc"),
                layout: None,
                module: &mc_mod,
                entry_point: Some("cs_mc"),
                compilation_options: Default::default(),
                cache: None,
            });

        use wgpu::BindingResource as R;
        fn entries(list: Vec<(u32, wgpu::BindingResource)>) -> Vec<wgpu::BindGroupEntry> {
            list.into_iter()
                .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
                .collect()
        }
        let field_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("field"),
            layout: &field_pipe.get_bind_group_layout(0),
            entries: &entries(vec![
                (0, cb.as_entire_binding()),
                (1, field_cb.as_entire_binding()),
                (2, field_jobs.as_entire_binding()),
                (3, R::TextureView(&noise[0])),
                (4, R::TextureView(&noise[1])),
                (5, R::TextureView(&noise[2])),
                (6, R::TextureView(&noise[3])),
                (7, R::Sampler(&s.linear_repeat)),
                (8, R::Sampler(&s.nearest_repeat)),
            ]),
        });
        let pass_bg: [wgpu::BindGroup; 4] = std::array::from_fn(|k| {
            let pipe = match k {
                0 => &ambo_pipe,
                1 => &floater_start_pipe,
                _ => &floater_max_pipe,
            };
            let mut list = vec![
                (0, cb.as_entire_binding()),
                (1, ambo_lut.as_entire_binding()),
                (2, pass_jobs[k].as_entire_binding()),
                (3, R::TextureView(&field_view)),
                (5, R::Sampler(&s.lin_cxy_wz)),
            ];
            if k >= 1 {
                list.push((7, floater_cb[k].as_entire_binding()));
            }
            if k >= 2 {
                list.push((4, R::TextureView(&fl_views[k - 2])));
                list.push((6, R::Sampler(&s.near_cxy_wz)));
            }
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("slice pass"),
                layout: &pipe.get_bind_group_layout(0),
                entries: &entries(list),
            })
        });
        let mc_bg = (0..thick)
            .map(|t| {
                gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mc"),
                    layout: &mc_pipe.get_bind_group_layout(0),
                    entries: &entries(vec![
                        (0, cb.as_entire_binding()),
                        (1, mc_lut.as_entire_binding()),
                        (2, tri.as_entire_binding()),
                        (3, mc_slices.as_entire_binding()),
                        (4, R::TextureView(&field_view)),
                        (5, R::TextureView(&ambo_view)),
                        (6, R::TextureView(&fl_views[2])),
                        (7, R::Sampler(&s.lin_cxy_wz)),
                        (8, R::Sampler(&s.near_cxy_wz)),
                        (9, vbs[t].as_entire_binding()),
                        (10, args[t].as_entire_binding()),
                    ]),
                })
            })
            .collect();
        Ok(Self {
            field,
            ambo,
            floaters,
            field_view,
            ambo_view,
            vbs,
            args,
            capacity,
            cb,
            field_cb,
            field_jobs,
            pass_jobs,
            _floater_cb: floater_cb,
            stage: [FIELD_FORMAT, AMBO_FORMAT, FLOATER_FORMAT].map(|f| {
                gpu.target_dim("slice", [grid, grid, 1], f, 1, wgpu::TextureDimension::D2)
            }),
            mc_slices,
            field_pipe,
            ambo_pipe,
            floater_start_pipe,
            floater_max_pipe,
            mc_pipe,
            field_bg,
            pass_bg,
            mc_bg,
            depth,
            grid,
        })
    }

    pub fn set_field(&self, gpu: &Gpu, f: &Field) {
        let c = f.constants();
        gpu.queue
            .write_buffer(&self.field_cb, 0, bytemuck::cast_slice(&c));
    }

    /// Records this frame's building, in the scene's pass order: field, ambient
    /// occlusion, floater passes 1-3, marching cubes.
    pub fn build(&self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder, w: &Work) {
        let jobs: Vec<f32> = w
            .field
            .iter()
            .flat_map(|j| {
                let p = j.pillars;
                [
                    j.ypos, 0.0, 0.0, 0.0, p[0][0], p[0][1], p[1][0], p[1][1], p[2][0], p[2][1],
                    p[3][0], p[3][1],
                ]
            })
            .collect();
        if !jobs.is_empty() {
            gpu.queue
                .write_buffer(&self.field_jobs, 0, bytemuck::cast_slice(&jobs));
        }
        for (k, list) in w.passes.iter().enumerate() {
            let ys: Vec<f32> = list.iter().flat_map(|j| [j.ypos, 0.0, 0.0, 0.0]).collect();
            if !ys.is_empty() {
                gpu.queue
                    .write_buffer(&self.pass_jobs[k], 0, bytemuck::cast_slice(&ys));
            }
        }
        let slice_pass = |enc: &mut wgpu::CommandEncoder,
                          tex: &wgpu::Texture,
                          stage: &wgpu::Texture,
                          pipe: &wgpu::RenderPipeline,
                          bg: &wgpu::BindGroup,
                          rt: u32,
                          inst: u32| {
            let view = stage.create_view(&Default::default());
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    // Every texel is written.
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            p.set_pipeline(pipe);
            p.set_bind_group(0, bg, &[]);
            p.draw(0..3, inst..inst + 1);
            drop(p);
            let mut to = tex.as_image_copy();
            to.origin.z = rt;
            enc.copy_texture_to_texture(stage.as_image_copy(), to, stage.size());
        };
        for (i, j) in w.field.iter().enumerate() {
            slice_pass(
                enc,
                &self.field,
                &self.stage[0],
                &self.field_pipe,
                &self.field_bg,
                j.rt,
                i as u32,
            );
        }
        for (k, list) in w.passes.iter().enumerate() {
            let (tex, stage, pipe) = match k {
                0 => (&self.ambo, &self.stage[1], &self.ambo_pipe),
                1 => (&self.floaters[0], &self.stage[2], &self.floater_start_pipe),
                2 => (&self.floaters[1], &self.stage[2], &self.floater_max_pipe),
                _ => (&self.floaters[2], &self.stage[2], &self.floater_max_pipe),
            };
            for (i, j) in list.iter().enumerate() {
                slice_pass(enc, tex, stage, pipe, &self.pass_bg[k], j.rt, i as u32);
            }
        }
        if let Some((t, fresh)) = w.thick {
            if fresh {
                enc.clear_buffer(&self.args[t], 0, Some(4));
            }
            let v: Vec<f32> = w
                .rock
                .iter()
                .flat_map(|r| [r.y0, r.y1, self.capacity as f32, 0.0])
                .collect();
            if !v.is_empty() {
                gpu.queue
                    .write_buffer(&self.mc_slices, 0, bytemuck::cast_slice(&v));
                // One layer of workgroups per thin slice.
                let groups = (self.grid - 1).div_ceil(8);
                let mut p = enc.begin_compute_pass(&Default::default());
                p.set_pipeline(&self.mc_pipe);
                p.set_bind_group(0, &self.mc_bg[t], &[]);
                p.dispatch_workgroups(groups, groups, w.rock.len() as u32);
            }
        }
    }
}
