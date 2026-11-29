use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::{Error, city::Part};

// At most 64 MiB of post-tessellation vertex references, within core WebGPU
// limits. The output records reference the original patch and its domain point.
const MAX_VERTICES: u64 = 8_388_606;
pub const MAX_JOBS: usize = 65_536;
const MAX_BATCHES: usize = 32;
const JOB_COLUMNS: u32 = 256;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ControlPoint {
    position_u: [f32; 4],
    normal_v: [f32; 4],
}

pub struct TessInputs {
    pub draw: wgpu::BindGroup,
    count: wgpu::BindGroup,
    build: wgpu::BindGroup,
}

pub struct Tessellation {
    pub draw_layout: wgpu::BindGroupLayout,
    source: wgpu::Buffer,
    jobs: wgpu::Buffer,
    pub mesh: wgpu::Buffer,
    pub arguments: wgpu::Buffer,
    pub budget: wgpu::Buffer,
    params_by_batch: wgpu::Buffer,
    pub patches: Vec<[u32; 2]>,
    params: wgpu::Buffer,
    count: wgpu::ComputePipeline,
    choose: wgpu::ComputePipeline,
    choose_bind: wgpu::BindGroup,
    build: wgpu::ComputePipeline,
    finish: wgpu::ComputePipeline,
    finish_bind: wgpu::BindGroup,
    scale: f32,
    max_factor: f32,
}

impl Tessellation {
    pub fn new(
        device: &wgpu::Device,
        parts: &[Part],
        scale: f32,
        max_factor: f32,
    ) -> Result<Self, Error> {
        let mut vertices = Vec::new();
        let mut patches = Vec::with_capacity(parts.len());
        for part in parts {
            if part.map.is_none() || part.smoke {
                patches.push([0, 0]);
                continue;
            }
            let first = vertices.len() as u32;
            for &index in &part.mesh.indices {
                let vertex = part.mesh.vertices[index as usize];
                let [x, y, z] = vertex.position;
                let [nx, ny, nz] = vertex.normal;
                vertices.push(ControlPoint {
                    position_u: [x, y, z, vertex.uv[0]],
                    normal_v: [nx, ny, nz, vertex.uv[1]],
                });
            }
            let count = (vertices.len() as u32 - first) / 3;
            if count > u16::MAX as u32 {
                return Err("Source mesh exceeds tessellation patch index range".into());
            }
            patches.push([first, count]);
        }
        let source = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Triangle control points"),
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let jobs = storage(
            device,
            "Tessellation jobs",
            (MAX_JOBS * 16) as u64,
            wgpu::BufferUsages::COPY_DST,
        );
        let mesh = storage(
            device,
            "Tessellated triangle stream",
            MAX_VERTICES * 8,
            wgpu::BufferUsages::VERTEX,
        );
        let arguments = storage(
            device,
            "Tessellation indirect draw",
            16,
            wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
        );
        let budget = storage(
            device,
            "Tessellation workload counters",
            36,
            wgpu::BufferUsages::COPY_DST,
        );
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Hull shader settings"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let params_by_batch = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Per-batch hull settings"),
            size: (MAX_BATCHES * 16) as u64,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shader =
            device.create_shader_module(wgpu::include_wgsl!("../shaders/tessellation.wgsl"));
        let make_pipeline = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let count = make_pipeline("count_mesh");
        let choose = make_pipeline("choose_budget");
        let choose_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Tessellation budget"),
            layout: &choose.get_bind_group_layout(0),
            entries: &[entry(5, &mesh), entry(7, &budget)],
        });
        let build = make_pipeline("build_mesh");
        let finish = make_pipeline("prepare_draw");
        let finish_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Tessellation indirect draw"),
            layout: &finish.get_bind_group_layout(0),
            entries: &[entry(5, &mesh), entry(6, &arguments), entry(7, &budget)],
        });
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Triangle domain inputs"),
            entries: &[7, 8, 9].map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }),
        });
        Ok(Self {
            draw_layout,
            source,
            jobs,
            mesh,
            arguments,
            budget,
            params_by_batch,
            patches,
            params,
            count,
            choose,
            choose_bind,
            build,
            finish,
            finish_bind,
            scale,
            max_factor,
        })
    }

    pub fn inputs(
        &self,
        device: &wgpu::Device,
        frame: &wgpu::Buffer,
        instances: &wgpu::Buffer,
    ) -> TessInputs {
        let draw = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Triangle domain inputs"),
            layout: &self.draw_layout,
            entries: &[
                entry(7, &self.source),
                entry(8, instances),
                entry(9, &self.jobs),
            ],
        });
        let common = [
            entry(0, frame),
            entry(1, &self.params),
            entry(2, &self.source),
            entry(3, instances),
            entry(4, &self.jobs),
            entry(7, &self.budget),
        ];
        let count = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Count subdivided geometry"),
            layout: &self.count.get_bind_group_layout(0),
            entries: &common,
        });
        let build = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Generate subdivided geometry"),
            layout: &self.build.get_bind_group_layout(0),
            entries: &[
                &common[..],
                &[entry(5, &self.mesh), entry(6, &self.arguments)],
            ]
            .concat(),
        });
        TessInputs { draw, count, build }
    }

    pub fn begin_frame(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        jobs: Vec<[u32; 4]>,
    ) -> Vec<u32> {
        encoder.clear_buffer(&self.budget, 0, None);
        let patches = jobs.iter().map(|job| job[1] as usize).sum::<usize>();
        let batch_count = patches
            .div_ceil(320_000)
            .max(1)
            .next_power_of_two()
            .min(MAX_BATCHES);
        let mut batches = vec![Vec::new(); batch_count];
        for job in jobs {
            let batch = job[2].wrapping_mul(0x9e3779b9).rotate_left(13) as usize % batch_count;
            batches[batch].push(job);
        }
        let mut start = 0;
        let settings: Vec<_> = batches
            .iter()
            .filter(|batch| !batch.is_empty())
            .map(|batch| {
                let count = batch.len();
                let settings = [count as f32, self.scale, self.max_factor, start as f32];
                start += count;
                settings
            })
            .collect();
        let jobs: Vec<_> = batches.into_iter().flatten().collect();
        queue.write_buffer(&self.jobs, 0, bytemuck::cast_slice(&jobs));
        queue.write_buffer(&self.params_by_batch, 0, bytemuck::cast_slice(&settings));
        settings
            .into_iter()
            .map(|settings| settings[0] as u32)
            .collect()
    }

    pub fn encode(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        inputs: &TessInputs,
        batch: usize,
        count: u32,
    ) {
        encoder.copy_buffer_to_buffer(
            &self.params_by_batch,
            (batch * 16) as u64,
            &self.params,
            0,
            Some(16),
        );
        encoder.clear_buffer(&self.arguments, 0, None);
        encoder.clear_buffer(&self.budget, 0, Some(32));
        let passes = [
            (
                &self.count,
                &inputs.count,
                "Count tessellated triangles",
                (count.min(JOB_COLUMNS), count.div_ceil(JOB_COLUMNS)),
            ),
            (
                &self.choose,
                &self.choose_bind,
                "Select tessellation density",
                (1, 1),
            ),
            (
                &self.build,
                &inputs.build,
                "Subdivide and stitch individual triangle patches",
                (count.min(JOB_COLUMNS), count.div_ceil(JOB_COLUMNS)),
            ),
            (
                &self.finish,
                &self.finish_bind,
                "Prepare indirect draw",
                (1, 1),
            ),
        ];
        for (pipeline, bind, label, (width, height)) in passes {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some(label),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.dispatch_workgroups(width, height, 1);
        }
    }
}

fn storage(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}
