//! Tessellated drawing without a tessellation stage: per batch, the VS runs as
//! compute over the mesh's vertices, the HS fork phase per patch, then the
//! fixed-function tessellator (tess.wgsl) writes domain points and indices, and
//! the DS draws them as a vertex shader with an indirect draw.

use crate::gpu::Gpu;
use crate::res::hash::h32;
use crate::scene::{GpuMesh, semantic_of};

use super::program::{Program, log};

const VSOUT_SIZE: u64 = 192 << 20;
const PATCH_SIZE: u64 = 32 << 20;
const MAX_POINTS: u64 = 4 << 20;
const MAX_INDICES: u64 = 12 << 20;
const SLOTS: u64 = 4096;

pub struct Tess {
    vsout: wgpu::Buffer,
    patch: wgpu::Buffer,
    points: wgpu::Buffer,
    indices: wgpu::Buffer,
    counters: wgpu::Buffer,
    marks: wgpu::Buffer,
    indirect: wgpu::Buffer,
    uniforms: wgpu::Buffer,
    udata: Vec<u8>,
    vs_used: u64,
    patch_used: u64,
    slot: u32,
    tess_pipe: wgpu::ComputePipeline,
    begin_pipe: wgpu::ComputePipeline,
    end_pipe: wgpu::ComputePipeline,
    align: u64,
    ualign: usize,
    /// Per slot: (vsout offset, size), (patch offset, size), mesh index buffer.
    ds_inputs: Vec<((u64, u64), (u64, u64), wgpu::Buffer)>,
    max_storage: u64,
}

fn storage(gpu: &Gpu, label: &str, size: u64, extra: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | extra,
        mapped_at_creation: false,
    })
}

impl Tess {
    pub fn new(gpu: &Gpu) -> Self {
        let lim = gpu.device.limits();
        let max_storage = lim.max_storage_buffer_binding_size.min(lim.max_buffer_size);
        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("tessellator"),
                source: wgpu::ShaderSource::Wgsl(include_str!("tess.wgsl").into()),
            });
        let mk = |e: &str| {
            gpu.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(e),
                    layout: None,
                    module: &module,
                    entry_point: Some(e),
                    compilation_options: Default::default(),
                    cache: None,
                })
        };
        Tess {
            vsout: storage(
                gpu,
                "vsout",
                VSOUT_SIZE.min(max_storage),
                wgpu::BufferUsages::COPY_SRC,
            ),
            patch: storage(
                gpu,
                "patch constants",
                PATCH_SIZE,
                wgpu::BufferUsages::COPY_SRC,
            ),
            points: storage(
                gpu,
                "domain points",
                (MAX_POINTS * 16).min(max_storage),
                wgpu::BufferUsages::empty(),
            ),
            indices: storage(
                gpu,
                "tess indices",
                (MAX_INDICES * 4).min(max_storage),
                wgpu::BufferUsages::INDEX,
            ),
            counters: storage(gpu, "tess counters", 16, wgpu::BufferUsages::COPY_SRC),
            marks: storage(gpu, "tess marks", SLOTS * 8, wgpu::BufferUsages::empty()),
            indirect: storage(
                gpu,
                "tess indirect",
                SLOTS * 20,
                wgpu::BufferUsages::INDIRECT,
            ),
            uniforms: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tess uniforms"),
                size: 4 << 20,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            udata: Vec::new(),
            vs_used: 0,
            patch_used: 0,
            slot: 0,
            tess_pipe: mk("main"),
            begin_pipe: mk("begin"),
            end_pipe: mk("end"),
            align: lim.min_storage_buffer_offset_alignment as u64,
            ualign: lim.min_uniform_buffer_offset_alignment as usize,
            ds_inputs: Vec::new(),
            max_storage,
        }
    }

    pub fn reset(&mut self, gpu: &Gpu) {
        gpu.queue.write_buffer(&self.counters, 0, &[0u8; 16]);
        self.udata.clear();
        self.vs_used = 0;
        self.patch_used = 0;
        self.slot = 0;
        self.ds_inputs.clear();
    }

    pub fn upload(&self, gpu: &Gpu) {
        if !self.udata.is_empty() {
            gpu.queue.write_buffer(&self.uniforms, 0, &self.udata);
        }
    }

    fn uniform(&mut self, bytes: &[u8]) -> Option<(u64, u64)> {
        let o = self.udata.len().next_multiple_of(self.ualign);
        let n = bytes.len().next_multiple_of(16);
        if (o + n) as u64 > self.uniforms.size() {
            return None;
        }
        self.udata.resize(o, 0);
        self.udata.extend_from_slice(bytes);
        self.udata.resize(o + n, 0);
        Some((o as u64, n as u64))
    }

    fn ubind(&self, r: (u64, u64)) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.uniforms,
            offset: r.0,
            size: std::num::NonZero::new(r.1),
        })
    }

    /// Points, indices, overflowed patches and slots of the last frame.
    pub fn read_counters(&self, gpu: &Gpu) -> [u32; 4] {
        let b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut e = gpu.device.create_command_encoder(&Default::default());
        e.copy_buffer_to_buffer(&self.counters, 0, &b, 0, 16);
        gpu.queue.submit([e.finish()]);
        b.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let d = b.slice(..).get_mapped_range().unwrap();
        let v: &[u32] = bytemuck::cast_slice(&d);
        let out = [v[0], v[1], v[2], self.slot];
        drop(d);
        for (name, buf) in [("vsout", &self.vsout), ("patch", &self.patch)] {
            let b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 256,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut e = gpu.device.create_command_encoder(&Default::default());
            e.copy_buffer_to_buffer(buf, 0, &b, 0, 256);
            gpu.queue.submit([e.finish()]);
            b.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            let d = b.slice(..).get_mapped_range().unwrap();
            let f: &[f32] = bytemuck::cast_slice(&d);
            eprintln!("{name}: {:?}", &f[..32]);
        }
        out
    }

    pub fn index_buffer(&self) -> &wgpu::Buffer {
        &self.indices
    }
    pub fn indirect_buffer(&self) -> &wgpu::Buffer {
        &self.indirect
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        prog: &Program,
        mesh: &GpuMesh,
        first_tri: u32,
        tris: u32,
        vs_pipe: &wgpu::ComputePipeline,
        vs_group: &wgpu::BindGroup,
        hs_pipe: &wgpu::ComputePipeline,
        hs_group: &wgpu::BindGroup,
    ) -> Option<u32> {
        if self.slot as u64 >= SLOTS || tris == 0 {
            return None;
        }
        let regs = prog.link.cp.regs.max(1) as u64;
        let pcs = prog.link.pc.regs.max(1) as u64;
        let vs_size = (mesh.count as u64 * regs * 16).max(16);
        let pc_size = (tris as u64 * pcs * 16).max(16);
        let vs_off = self.vs_used.next_multiple_of(self.align);
        let pc_off = self.patch_used.next_multiple_of(self.align);
        if vs_off + vs_size > self.vsout.size()
            || pc_off + pc_size > self.patch.size()
            || vs_size > self.max_storage
        {
            log("tessellation buffers full this frame");
            return None;
        }
        self.vs_used = vs_off + vs_size;
        self.patch_used = pc_off + pc_size;
        let slot = self.slot;
        self.slot += 1;

        // Vertex fetch table for the VS run as compute.
        let vs = prog.vs_buf.as_ref()?;
        let mut fetch = vec![0u32; 4 + 64];
        fetch[0] = mesh.stride;
        fetch[1] = mesh.count;
        fetch[2] = regs as u32;
        for (reg, sem, idx, _ct, _m) in &vs.reflect.inputs {
            if let Some((off, fmt)) = semantic_of(sem).and_then(|s| mesh.element(s, *idx)) {
                let r = *reg as usize;
                if r < 16 {
                    fetch[4 + r * 4] = off;
                    fetch[4 + r * 4 + 1] = fmt;
                    fetch[4 + r * 4 + 2] = 1;
                }
            }
        }
        let fetch_u = self.uniform(bytemuck::cast_slice(&fetch))?;
        let hs_u = self.uniform(bytemuck::cast_slice(&[tris, first_tri, 0, 0]))?;
        // Tessellator parameters: where the four factors are.
        let hs = prog.hs.as_ref()?;
        let find = |sv: u32| -> [u32; 2] {
            hs.shader
                .pcsg
                .iter()
                .find(|e| e.sv == sv)
                .map_or([0, 0], |e| [e.reg, e.mask.trailing_zeros()])
        };
        let maxf = hs
            .shader
            .ins
            .iter()
            .find(|i| i.op == crate::shader::dxbc::op::DCL_HS_MAX_TESSFACTOR)
            .and_then(|i| i.extra.first())
            .map_or(64.0, |b| f32::from_bits(*b));
        let mut pw = Vec::new();
        for sv in [17, 18, 19, 20] {
            pw.extend_from_slice(&find(sv));
        }
        pw.extend_from_slice(&[
            tris,
            first_tri,
            MAX_POINTS as u32,
            MAX_INDICES as u32,
            pcs as u32,
            maxf.to_bits(),
            0,
            0,
        ]);
        let p_u = self.uniform(bytemuck::cast_slice(&pw))?;
        let slot_u = self.uniform(bytemuck::cast_slice(&[slot, 0, 0, 0]))?;

        let vs_bind = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.vsout,
            offset: vs_off,
            size: std::num::NonZero::new(vs_size),
        });
        let pc_bind = || {
            wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &self.patch,
                offset: pc_off,
                size: std::num::NonZero::new(pc_size),
            })
        };
        let g_vs = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &vs_pipe.get_bind_group_layout(2),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: vs_bind.clone(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: mesh.vertices.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.ubind(fetch_u),
                },
            ],
        });
        let g_hs = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &hs_pipe.get_bind_group_layout(2),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: vs_bind.clone(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: mesh.indices.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: pc_bind(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.ubind(hs_u),
                },
            ],
        });
        let tl = self.tess_pipe.get_bind_group_layout(0);
        let g_t = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &tl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: pc_bind(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.points.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.indices.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.counters.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.ubind(p_u),
                },
            ],
        });
        let g_b0 = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.begin_pipe.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 3,
                resource: self.counters.as_entire_binding(),
            }],
        });
        let g_b1 = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.begin_pipe.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.marks.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.ubind(slot_u),
                },
            ],
        });
        let g_e0 = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.end_pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.counters.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.ubind(p_u),
                },
            ],
        });
        let g_e1 = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.end_pipe.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.marks.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.indirect.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.ubind(slot_u),
                },
            ],
        });

        let groups = |n: u32| n.div_ceil(64);
        // Each pass is its own dispatch scope: storage writes are visible to the next.
        {
            let mut c = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("vs"),
                timestamp_writes: None,
            });
            c.set_pipeline(vs_pipe);
            c.set_bind_group(0, vs_group, &[]);
            c.set_bind_group(2, &g_vs, &[]);
            c.dispatch_workgroups(groups(mesh.count), 1, 1);
        }
        {
            let mut c = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("hs"),
                timestamp_writes: None,
            });
            c.set_pipeline(hs_pipe);
            c.set_bind_group(0, hs_group, &[]);
            c.set_bind_group(2, &g_hs, &[]);
            c.dispatch_workgroups(groups(tris), 1, 1);
        }
        {
            let mut c = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("tessellate"),
                timestamp_writes: None,
            });
            c.set_pipeline(&self.begin_pipe);
            c.set_bind_group(0, &g_b0, &[]);
            c.set_bind_group(1, &g_b1, &[]);
            c.dispatch_workgroups(1, 1, 1);
        }
        {
            let mut c = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("tessellate"),
                timestamp_writes: None,
            });
            c.set_pipeline(&self.tess_pipe);
            c.set_bind_group(0, &g_t, &[]);
            c.dispatch_workgroups(groups(tris), 1, 1);
        }
        {
            let mut c = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("tessellate"),
                timestamp_writes: None,
            });
            c.set_pipeline(&self.end_pipe);
            c.set_bind_group(0, &g_e0, &[]);
            c.set_bind_group(1, &g_e1, &[]);
            c.dispatch_workgroups(1, 1, 1);
        }
        self.ds_inputs
            .push(((vs_off, vs_size), (pc_off, pc_size), mesh.indices.clone()));
        let _ = h32;
        Some(slot)
    }

    /// The DS's tessellation group for a recorded slot.
    pub fn ds_group(
        &self,
        gpu: &Gpu,
        layout: &wgpu::BindGroupLayout,
        slot: u32,
    ) -> wgpu::BindGroup {
        let ((vo, vs), (po, ps), idx) = &self.ds_inputs[slot as usize];
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.vsout,
                        offset: *vo,
                        size: std::num::NonZero::new(*vs),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: idx.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.patch,
                        offset: *po,
                        size: std::num::NonZero::new(*ps),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.points.as_entire_binding(),
                },
            ],
        })
    }
}
