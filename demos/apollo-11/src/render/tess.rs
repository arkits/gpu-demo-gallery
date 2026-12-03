//! Tessellated drawing without a tessellation stage (port of the Stone Giant
//! port's): per draw, the VS runs as compute over the mesh's vertices into
//! `vsout`, the HS runs as compute per patch (its control-point phase into
//! `hs_cp`, its fork phases into the patch constants), the fixed-function
//! tessellator (tess.wgsl: tri domain, fractional_odd, triangle_cw) writes
//! domain points and indices, for all the draws of a pass at once, and the DS
//! draws them as a vertex shader with an indirect draw.
//!
//! Work is not repeated: the cascades of a shadow share everything but the
//! DS, and a shadow pass draws the points and indices the base pass made of a
//! draw (its factors are the same; `Tess::factor_differences` checks).
//!
//! UE4's tessellated FLocalVertexFactory reads 12-control-point patches through
//! the mesh's PN-AEN adjacency index buffer, and the HS outputs three.

use crate::gpu::Gpu;
use crate::ue::mesh::StaticMesh;

use super::program::Program;

const VSOUT_SIZE: u64 = 256 << 20;
const PATCH_SIZE: u64 = 32 << 20;
const HSCP_SIZE: u64 = 128 << 20;
const MAX_POINTS: u64 = 6 << 20;
const MAX_INDICES: u64 = 16 << 20;
const SLOTS: u64 = 4096;
/// patches a pass can tessellate
const MAX_PATCHES: u64 = 1 << 20;
/// u32s of a `Job` of tess.wgsl
const JOB: usize = 16;

/// A mesh's data as the VS-as-compute and the HS read it.
pub struct TessMesh {
    /// interleaved: position, tangent X, tangent Z, colour, texture coordinates
    pub vertices: wgpu::Buffer,
    pub stride: u32,
    pub count: u32,
    /// PN-AEN adjacency indices (12 per triangle), u32
    pub adjacency: wgpu::Buffer,
    /// per FLocalVertexFactory ATTRIBUTE n: (byte offset, fetch format)
    pub attrs: Vec<(u32, u32)>,
    /// per section: the vertices its patches read (first, count)
    pub ranges: Vec<(u32, u32)>,
}

/// Fetch formats of `wgsl::FETCH_FN`.
mod fmt {
    pub const FLOAT3: u32 = 2;
    pub const FLOAT2: u32 = 1;
    pub const UNORM4: u32 = 5;
    pub const HALF2: u32 = 6;
}

impl TessMesh {
    pub fn new(gpu: &Gpu, m: &StaticMesh) -> TessMesh {
        let n = m.num_vertices as usize;
        let uv = if m.full_precision_uvs { 8 } else { 4 };
        let tcs = m.num_texcoords as usize;
        let stride = 24 + uv * tcs;
        let mut v = vec![0u8; stride * n];
        let vs = m.vertex_stride as usize;
        for i in 0..n {
            let o = i * stride;
            v[o..o + 12].copy_from_slice(&m.positions[i * 12..i * 12 + 12]);
            v[o + 12..o + 20].copy_from_slice(&m.vertices[i * vs..i * vs + 8]);
            match &m.colors {
                Some(c) => v[o + 20..o + 24].copy_from_slice(&c[i * 4..i * 4 + 4]),
                None => v[o + 20..o + 24].copy_from_slice(&[255; 4]),
            }
            v[o + 24..o + 24 + uv * tcs].copy_from_slice(&m.vertices[i * vs + 8..i * vs + 8 + uv * tcs]);
        }
        let mut attrs = vec![(0, fmt::FLOAT3), (12, fmt::UNORM4), (16, fmt::UNORM4), (20, fmt::UNORM4)];
        for k in 0..tcs {
            attrs.push(((24 + uv * k) as u32, if uv == 8 { fmt::FLOAT2 } else { fmt::HALF2 }));
        }
        let adj: Vec<u32> = m.adjacency.to_u32();
        let adj = if adj.is_empty() {
            // no adjacency: the triangle's own corners repeated (flat patches)
            let ix = m.indices.to_u32();
            ix.chunks(3).flat_map(|t| (0..12).map(move |k| t[[0, 1, 2, 0, 1, 1, 2, 2, 0, 0, 1, 2][k]])).collect()
        } else {
            adj
        };
        let ranges = m
            .sections
            .iter()
            .map(|s| {
                let a = (s.first_index / 3 * 12) as usize;
                let b = (a + s.triangles as usize * 12).min(adj.len());
                let (lo, hi) = adj[a.min(b)..b].iter().fold((u32::MAX, 0), |(l, h), &i| (l.min(i), h.max(i)));
                if lo > hi { (0, 0) } else { (lo, hi - lo + 1) }
            })
            .collect();
        TessMesh {
            ranges,
            vertices: gpu.buffer("tess vertices", &v, wgpu::BufferUsages::STORAGE),
            stride: stride as u32,
            count: n as u32,
            adjacency: gpu.buffer("adjacency", bytemuck::cast_slice(&adj), wgpu::BufferUsages::STORAGE),
            attrs,
        }
    }
}

fn storage(gpu: &Gpu, label: &str, size: u64, extra: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | extra,
        mapped_at_creation: false,
    })
}

fn entry(binding: u32, vis: wgpu::ShaderStages, ty: wgpu::BufferBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    }
}

/// Group 2 layouts of the three tessellation stages (see `wgsl`).
pub struct Layouts {
    pub vs: wgpu::BindGroupLayout,
    pub hs: wgpu::BindGroupLayout,
    pub ds: wgpu::BindGroupLayout,
}

impl Layouts {
    pub fn new(gpu: &Gpu) -> Layouts {
        use wgpu::BufferBindingType as T;
        let ro = T::Storage { read_only: true };
        let rw = T::Storage { read_only: false };
        let c = wgpu::ShaderStages::COMPUTE;
        let v = wgpu::ShaderStages::VERTEX;
        let mk = |label, e: &[wgpu::BindGroupLayoutEntry]| gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries: e });
        Layouts {
            vs: mk("tess vs", &[entry(0, c, rw), entry(1, c, ro), entry(2, c, T::Uniform)]),
            hs: mk("tess hs", &[entry(0, c, ro), entry(1, c, ro), entry(2, c, rw), entry(3, c, T::Uniform), entry(4, c, rw)]),
            ds: mk("tess ds", &[entry(0, v, ro), entry(1, v, ro), entry(2, v, ro), entry(3, v, ro), entry(4, v, ro)]),
        }
    }
}

type Range = (u64, u64);

/// A VS or HS run as compute: its pipeline, bind groups by index, workgroups,
/// and whether it is the VS.
type Dispatch = (wgpu::ComputePipeline, Vec<(u32, wgpu::BindGroup)>, u32, bool);

fn range<'a>(b: &'a wgpu::Buffer, r: &Range) -> wgpu::BindingResource<'a> {
    wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: b, offset: r.0, size: std::num::NonZero::new(r.1) })
}

pub struct Tess {
    pub layouts: Layouts,
    vsout: wgpu::Buffer,
    patch: wgpu::Buffer,
    hscp: wgpu::Buffer,
    points: wgpu::Buffer,
    indices: wgpu::Buffer,
    counters: wgpu::Buffer,
    /// the draws to tessellate (`Job` of tess.wgsl), a frame's in order
    jobs: wgpu::Buffer,
    job_data: Vec<u32>,
    /// jobs of the frame's earlier passes
    job_first: usize,
    /// patches of the pass being recorded
    pass_patches: u32,
    /// per patch of a pass: its place within its draw
    places: wgpu::Buffer,
    /// per job: totals, then its place in the buffers
    draws: wgpu::Buffer,
    indirect: wgpu::Buffer,
    uniforms: wgpu::Buffer,
    udata: Vec<u8>,
    used: [u64; 3],
    slot: u32,
    tess_pipe: wgpu::ComputePipeline,
    count_pipe: wgpu::ComputePipeline,
    layout_pipe: wgpu::ComputePipeline,
    align: u64,
    ualign: usize,
    /// per slot: vsout, patch constants, hs control points ranges and the
    /// adjacency buffer
    ds_inputs: Vec<(Range, Range, Range, wgpu::Buffer)>,
    max_storage: u64,
    pub overflowed: bool,
    /// dispatches recorded since the last `flush`
    pending: Vec<Dispatch>,
    /// VS outputs already computed this frame: (mesh, program, component)
    vs_done: std::collections::HashMap<(usize, usize, usize), Range>,
    /// While passes share their tessellation (`share`): the slot of each
    /// (draw, hull shader) recorded so far.
    pub shared: std::collections::HashMap<(usize, usize), (u32, u32)>,
    /// The frame's first pass (the base pass) is being recorded: its
    /// tessellation is kept for the passes after it.
    leading: bool,
    /// the slot of each draw tessellated by the first pass
    pub lead: std::collections::HashMap<usize, u32>,
    /// per slot: patch constants, where the four factors are in them
    /// (register, component), registers a patch, patches, the HS's greatest
    /// factor
    info: Vec<(Range, [u32; 8], u32, u32, u32)>,
    /// (slot, the first pass's slot of the same draw)
    pub pairs: Vec<(u32, u32)>,
    sharing: bool,
}

impl Tess {
    pub fn new(gpu: &Gpu) -> Self {
        let lim = gpu.device.limits();
        let max_storage = (lim.max_storage_buffer_binding_size as u64).min(lim.max_buffer_size);
        let max_buffer = lim.max_buffer_size;
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tessellator"),
            source: wgpu::ShaderSource::Wgsl(include_str!("tess.wgsl").into()),
        });
        let mk = |e: &str| {
            gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(e),
                layout: None,
                module: &module,
                entry_point: Some(e),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Tess {
            layouts: Layouts::new(gpu),
            vsout: storage(gpu, "vsout", VSOUT_SIZE.min(max_buffer), wgpu::BufferUsages::empty()),
            patch: storage(gpu, "patch constants", PATCH_SIZE.min(max_buffer), wgpu::BufferUsages::COPY_SRC),
            hscp: storage(gpu, "hs control points", HSCP_SIZE.min(max_buffer), wgpu::BufferUsages::empty()),
            points: storage(gpu, "domain points", (MAX_POINTS * 16).min(max_buffer), wgpu::BufferUsages::empty()),
            indices: storage(gpu, "tess indices", (MAX_INDICES * 4).min(max_buffer), wgpu::BufferUsages::INDEX),
            counters: storage(gpu, "tess counters", 16, wgpu::BufferUsages::COPY_SRC),
            jobs: storage(gpu, "tess jobs", SLOTS * JOB as u64 * 4, wgpu::BufferUsages::empty()),
            job_data: Vec::new(),
            job_first: 0,
            pass_patches: 0,
            places: storage(gpu, "tess places", MAX_PATCHES * 8, wgpu::BufferUsages::empty()),
            draws: storage(gpu, "tess draws", SLOTS * 16, wgpu::BufferUsages::empty()),
            indirect: storage(gpu, "tess indirect", SLOTS * 20, wgpu::BufferUsages::INDIRECT),
            uniforms: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tess uniforms"),
                size: 4 << 20,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            udata: Vec::new(),
            used: [0; 3],
            slot: 0,
            tess_pipe: mk("main"),
            count_pipe: mk("count"),
            layout_pipe: mk("arrange"),
            align: lim.min_storage_buffer_offset_alignment as u64,
            ualign: lim.min_uniform_buffer_offset_alignment as usize,
            ds_inputs: Vec::new(),
            max_storage,
            overflowed: false,
            vs_done: Default::default(),
            pending: Vec::new(),
            shared: Default::default(),
            leading: true,
            lead: Default::default(),
            info: Vec::new(),
            pairs: Vec::new(),
            sharing: false,
        }
    }

    /// Starts a frame: the counters are cleared by the queue before this
    /// frame's commands, the uniforms written by `upload` after recording.
    pub fn reset(&mut self, gpu: &Gpu) {
        gpu.queue.write_buffer(&self.counters, 0, &[0u8; 16]);
        self.udata.clear();
        self.job_data.clear();
        self.job_first = 0;
        self.pass_patches = 0;
        self.used = [0; 3];
        self.slot = 0;
        self.ds_inputs.clear();
        self.overflowed = false;
        self.vs_done.clear();
        self.share(false);
        self.leading = true;
        self.lead.clear();
        self.info.clear();
        self.pairs.clear();
    }

    pub fn leading(&self) -> bool {
        self.leading
    }

    /// The passes that follow run the same shaders on the same patches (the
    /// cascades of a shadow): what one of them recorded serves the next,
    /// which only adds the draws it is first to see.
    pub fn share(&mut self, on: bool) {
        self.sharing = on;
        self.shared.clear();
    }

    pub fn sharing(&self) -> bool {
        self.sharing
    }

    pub fn upload(&self, gpu: &Gpu) {
        if !self.udata.is_empty() {
            gpu.queue.write_buffer(&self.uniforms, 0, &self.udata);
        }
        if !self.job_data.is_empty() {
            gpu.queue.write_buffer(&self.jobs, 0, bytemuck::cast_slice(&self.job_data));
        }
    }

    fn uniform(&mut self, bytes: &[u8]) -> Option<Range> {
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

    fn ubind(&self, r: Range) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &self.uniforms, offset: r.0, size: std::num::NonZero::new(r.1) })
    }

    fn alloc(&mut self, k: usize, size: u64, cap: u64) -> Option<Range> {
        let off = self.used[k].next_multiple_of(self.align);
        if off + size > cap || size > self.max_storage {
            if std::env::var_os("APOLLO_TESS_DEBUG").is_some() {
                eprintln!("tess buffer {k}: {off} + {size} > {cap} (max binding {})", self.max_storage);
            }
            return None;
        }
        self.used[k] = off + size;
        Some((off, size))
    }

    /// Encodes the recorded tessellation work in one compute pass. Call it
    /// before the render pass that draws it.
    pub fn flush(&mut self, gpu: &Gpu, enc: &mut wgpu::CommandEncoder) {
        if self.pending.is_empty() {
            return;
        }
        // The first pass of a frame starts the buffers; the passes after it
        // add to them, since they draw what earlier ones tessellated.
        if self.leading {
            enc.clear_buffer(&self.counters, 0, None);
        }
        self.leading = false;
        // The pass's tessellator dispatches, after every draw's VS and HS.
        let jobs = self.job_data.len() / JOB - self.job_first;
        let patches = self.pass_patches;
        let mut tessellator = Vec::new();
        if jobs > 0 {
            let pass = [self.job_first as u32, jobs as u32, patches, MAX_POINTS as u32, MAX_INDICES as u32, 0, 0, 0];
            if let Some(u) = self.uniform(bytemuck::cast_slice(&pass)) {
                enc.clear_buffer(&self.draws, self.job_first as u64 * 16, Some(jobs as u64 * 16));
                let all: [(u32, wgpu::BindingResource); 9] = [
                    (0, self.patch.as_entire_binding()),
                    (1, self.points.as_entire_binding()),
                    (2, self.indices.as_entire_binding()),
                    (3, self.counters.as_entire_binding()),
                    (4, self.ubind(u)),
                    (5, self.jobs.as_entire_binding()),
                    (6, self.places.as_entire_binding()),
                    (7, self.draws.as_entire_binding()),
                    (8, self.indirect.as_entire_binding()),
                ];
                // each stage's layout has the bindings it uses
                let stage = |pipe: &wgpu::ComputePipeline, uses: &[u32], n: u32| {
                    let entries: Vec<_> = all.iter().filter(|e| uses.contains(&e.0)).map(|(binding, resource)| wgpu::BindGroupEntry { binding: *binding, resource: resource.clone() }).collect();
                    let g = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipe.get_bind_group_layout(0), entries: &entries });
                    (pipe.clone(), g, n)
                };
                let groups = patches.div_ceil(64);
                tessellator.push(stage(&self.count_pipe, &[0, 4, 5, 6, 7], groups));
                tessellator.push(stage(&self.layout_pipe, &[3, 4, 5, 7, 8], 1));
                tessellator.push(stage(&self.tess_pipe, &[0, 1, 2, 4, 5, 6, 7], groups));
            } else {
                self.overflowed = true;
            }
        }
        self.job_first = self.job_data.len() / JOB;
        self.pass_patches = 0;
        let all: Vec<_> = self.pending.drain(..).collect();
        // checks: the stages apart (`APOLLO_PROFILE`; a draw's VS still runs
        // before its HS)
        let apart = crate::gpu::timing().is_some() && std::env::var_os("APOLLO_TESS_SPLIT").is_some();
        let parts: &[(&'static str, Option<bool>, bool)] =
            if apart { &[("tess vs", Some(true), false), ("tess hs", Some(false), false), ("tessellator", None, true)] } else { &[("tessellation", None, true)] };
        for &(label, vs, tess) in parts {
            let mut c = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some(label), timestamp_writes: crate::gpu::stamp_compute(label) });
            if !(apart && tess) {
                for (pipe, groups, n, is_vs) in &all {
                    if vs.is_none_or(|v| v == *is_vs) {
                        c.set_pipeline(pipe);
                        for (i, g) in groups {
                            c.set_bind_group(*i, g, &[]);
                        }
                        c.dispatch_workgroups(*n, 1, 1);
                    }
                }
            }
            if tess {
                for (pipe, group, n) in &tessellator {
                    c.set_pipeline(pipe);
                    c.set_bind_group(0, group, &[]);
                    c.dispatch_workgroups(*n, 1, 1);
                }
            }
        }
    }

    /// Points, indices and draws that did not fit, of the last frame (blocks).
    pub fn read_counters(&self, gpu: &Gpu) -> [u32; 3] {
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
        [v[0], v[1], v[2]]
    }

    /// Checks what drawing a pass with the first pass's tessellation rests
    /// on: of the last frame's patches drawn by both, how many there were,
    /// and how many had another factor (or greatest factor) in the later
    /// pass's hull shader (blocks).
    pub fn factor_differences(&self, gpu: &Gpu) -> (u64, u64) {
        let size = self.used[1].next_multiple_of(4).max(4);
        let b = gpu.device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut e = gpu.device.create_command_encoder(&Default::default());
        e.copy_buffer_to_buffer(&self.patch, 0, &b, 0, size);
        gpu.queue.submit([e.finish()]);
        b.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let d = b.slice(..).get_mapped_range().unwrap();
        let v: &[u32] = bytemuck::cast_slice(&d);
        let factors = |slot: u32, patch: u32| -> [u32; 4] {
            let (pr, at, regs, _, _) = &self.info[slot as usize];
            std::array::from_fn(|k| v[pr.0 as usize / 4 + ((patch * regs + at[k * 2]) * 4 + at[k * 2 + 1]) as usize])
        };
        let (mut all, mut differ) = (0, 0);
        for &(a, b) in &self.pairs {
            let (ia, ib) = (&self.info[a as usize], &self.info[b as usize]);
            for p in 0..ia.3.min(ib.3) {
                all += 1;
                if factors(a, p) != factors(b, p) || ia.3 != ib.3 || ia.4 != ib.4 {
                    differ += 1;
                }
            }
        }
        (all, differ)
    }

    pub fn index_buffer(&self) -> &wgpu::Buffer {
        &self.indices
    }
    pub fn indirect_buffer(&self) -> &wgpu::Buffer {
        &self.indirect
    }

    /// Records the compute work of one tessellated draw (triangles
    /// `first_tri..first_tri + tris`); returns its slot for `ds_group` and
    /// the indirect draw at `slot * 20`.
    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &mut self,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        prog: &Program,
        mesh: &TessMesh,
        section: usize,
        first_tri: u32,
        tris: u32,
        vs_group: &wgpu::BindGroup,
        hs_group: &wgpu::BindGroup,
        vs_key: (usize, usize, usize),
        reuse: Option<u32>,
    ) -> Option<u32> {
        let t = prog.tess.as_ref()?;
        if self.slot as u64 >= SLOTS || tris == 0 {
            return None;
        }
        let regs = t.link.cp.regs.max(1) as u64;
        let pcs = t.link.pc.regs.max(1) as u64;
        let hcp = t.link.hcp.regs.max(1) as u64 * t.link.out_cps.max(1) as u64;
        let (vsc, pcc, hcc) = (self.vsout.size(), self.patch.size(), self.hscp.size());
        let (vfirst, vcount) = if std::env::var_os("APOLLO_TESS_FULL").is_some() { (0, mesh.count) } else { mesh.ranges.get(section).copied().unwrap_or((0, mesh.count)) };
        let cached = if std::env::var_os("APOLLO_NO_VS_CACHE").is_some() { None } else { self.vs_done.get(&vs_key).copied() };
        if cached.is_none() && std::env::var_os("APOLLO_TESS_DEBUG").is_some() {
            eprintln!("tessvs {vcount} x {regs}");
        }
        let (Some(vr), Some(pr), Some(hr)) = (
            cached.or_else(|| self.alloc(0, (vcount as u64 * regs * 16).max(16), vsc)),
            self.alloc(1, (tris as u64 * pcs * 16).max(16), pcc),
            self.alloc(2, (tris as u64 * hcp * 16).max(16), hcc),
        ) else {
            self.overflowed = true;
            return None;
        };
        let slot = self.slot;
        self.slot += 1;

        // Vertex fetch table for the VS run as compute.
        let mut fetch = vec![0u32; 4 + 64];
        fetch[0] = mesh.stride;
        fetch[1] = vcount;
        fetch[2] = regs as u32;
        fetch[3] = vfirst;
        for (reg, sem, idx, _ct, _m) in &t.vs_buf.reflect.inputs {
            let a = if sem == "ATTRIBUTE" { *idx as usize } else { continue };
            if let Some(&(off, f)) = mesh.attrs.get(a) {
                let r = *reg as usize;
                if r < 16 {
                    fetch[4 + r * 4] = off;
                    fetch[4 + r * 4 + 1] = f;
                    fetch[4 + r * 4 + 2] = 1;
                }
            }
        }
        let fetch_u = self.uniform(bytemuck::cast_slice(&fetch))?;
        let hs_u = self.uniform(bytemuck::cast_slice(&[tris, first_tri, vfirst, 0]))?;
        // Tessellator parameters: where the four factors are.
        let find = |name: &str, index: u32| -> [u32; 2] {
            t.hs.shader.pcsg.iter().find(|e| e.name.eq_ignore_ascii_case(name) && e.index == index).map_or([0, 0], |e| [e.reg, e.mask.trailing_zeros()])
        };
        let maxf = t
            .hs
            .shader
            .ins
            .iter()
            .find(|i| i.op == crate::shader::dxbc::op::DCL_HS_MAX_TESSFACTOR)
            .and_then(|i| i.extra.first())
            .map_or(64.0, |b| f32::from_bits(*b));
        let mut at = Vec::new();
        for (n, i) in [("SV_TessFactor", 0), ("SV_TessFactor", 1), ("SV_TessFactor", 2), ("SV_InsideTessFactor", 0)] {
            at.extend_from_slice(&find(n, i));
        }
        self.info.push((pr, at[..8].try_into().unwrap(), pcs as u32, tris, maxf.to_bits()));

        let bg = |layout: &wgpu::BindGroupLayout, e: Vec<(u32, wgpu::BindingResource)>| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &e.into_iter().map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource }).collect::<Vec<_>>(),
            })
        };
        let g_vs = bg(&self.layouts.vs, vec![(0, range(&self.vsout, &vr)), (1, mesh.vertices.as_entire_binding()), (2, self.ubind(fetch_u))]);
        let g_hs = bg(
            &self.layouts.hs,
            vec![
                (0, range(&self.vsout, &vr)),
                (1, mesh.adjacency.as_entire_binding()),
                (2, range(&self.patch, &pr)),
                (3, self.ubind(hs_u)),
                (4, range(&self.hscp, &hr)),
            ],
        );

        let groups = |n: u32| n.div_ceil(64);
        // Queued for one compute pass (`flush`): every dispatch is its own
        // usage scope, so storage writes are visible to the next dispatch.
        let _ = &enc;
        if cached.is_none() {
            self.pending.push((t.vs_pipe.clone(), vec![(0, vs_group.clone()), (2, g_vs)], groups(vcount), true));
        }
        self.pending.push((t.hs_pipe.clone(), vec![(0, hs_group.clone()), (2, g_hs)], groups(tris), false));
        // `reuse`: another slot's points and indices are drawn with this
        // one's shader outputs. Otherwise the pass's tessellator makes them.
        if reuse.is_none() {
            if self.pass_patches as u64 + tris as u64 > MAX_PATCHES {
                self.overflowed = true;
                return None;
            }
            self.job_data.extend_from_slice(&at);
            self.job_data.extend_from_slice(&[tris, first_tri, (pr.0 / 16) as u32, pcs as u32, maxf.to_bits(), self.pass_patches, slot, 0]);
            self.pass_patches += tris;
        }
        self.vs_done.insert(vs_key, vr);
        self.ds_inputs.push((vr, pr, hr, mesh.adjacency.clone()));
        Some(slot)
    }

    /// The DS's tessellation group for a recorded slot.
    pub fn ds_group(&self, gpu: &Gpu, slot: u32) -> wgpu::BindGroup {
        let (vr, pr, hr, adj) = &self.ds_inputs[slot as usize];
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layouts.ds,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: range(&self.vsout, vr) },
                wgpu::BindGroupEntry { binding: 1, resource: adj.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: range(&self.patch, pr) },
                wgpu::BindGroupEntry { binding: 3, resource: self.points.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: range(&self.hscp, hr) },
            ],
        })
    }
}
