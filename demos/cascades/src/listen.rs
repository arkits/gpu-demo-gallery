//! How loud the waterfalls are where the camera is (0x415c40's tail): now and
//! then the water particles are tallied into an 8x8x24 volume
//! (UpdateWaterReadbackVolPass), read back, and summed by distance into the
//! waterfall and splash volumes, which also hush the insects.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use glam::Vec3;

use crate::gpu::Gpu;

const W: usize = 8;
const H: usize = 8;
const D: usize = 24;

pub struct Listen {
    vol: wgpu::Buffer,
    readback: wgpu::Buffer,
    pipe: wgpu::ComputePipeline,
    bgs: [wgpu::BindGroup; 2],
    ready: Arc<AtomicBool>,
    /// 1: tally copied this frame; 2: being mapped.
    stage: u8,
    /// A tally waits in `cells`.
    mapped: bool,
    cells: Vec<f32>,
    /// demo+0x13004, +0x13008, +0x13014: when and where the last read-back
    /// was taken, and whether a tally is waiting to be read.
    last: f32,
    last_eye: Vec3,
    pending: bool,
    /// World height of each z layer of the volume (demo+0x12ffc).
    ys: [f32; D],
    prev: [f32; 2],
    new: [f32; 2],
    /// Tally this frame.
    pub run: bool,
}

/// What a frame hears: demo+0x12fe8, and the waterfall and splash volumes.
pub struct Heard {
    pub water: f32,
    pub volumes: [f32; 2],
}

impl Listen {
    pub fn new(
        gpu: &Gpu,
        rock_cb: &wgpu::Buffer,
        parts: [(&wgpu::Buffer, &wgpu::Buffer); 2],
    ) -> Self {
        let bytes = (W * H * D * 4) as u64;
        let vol = gpu.buffer(
            "waterReadbackVolTex",
            bytes,
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
        );
        let readback = gpu.buffer(
            "water readback",
            bytes,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("listen"),
                source: wgpu::ShaderSource::Wgsl(
                    [crate::rock::COMMON, include_str!("../shaders/listen.wgsl")]
                        .concat()
                        .into(),
                ),
            });
        let pipe = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("UpdateWaterReadbackVolPass"),
                layout: None,
                module: &module,
                entry_point: Some("cs_tally"),
                compilation_options: Default::default(),
                cache: None,
            });
        let bgs = parts.map(|(p, c)| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("listen"),
                layout: &pipe.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: rock_cb.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: p.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: c.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: vol.as_entire_binding(),
                    },
                ],
            })
        });
        Self {
            vol,
            readback,
            pipe,
            bgs,
            ready: Arc::new(AtomicBool::new(false)),
            stage: 0,
            mapped: false,
            cells: vec![0.0; W * H * D],
            last: 0.0,
            last_eye: Vec3::ZERO,
            pending: false,
            ys: [0.0; D],
            prev: [0.0; 2],
            new: [0.0; 2],
            run: false,
        }
    }

    /// 'z' (and clearing the waterfalls): listen again on the next frame.
    pub fn soon(&mut self) {
        self.last = -99999.0;
    }

    /// One frame of 0x415c40's listening, before the water draws. `t` is the
    /// animation time, `slot_y` the world height held by each volume slice.
    pub fn frame(&mut self, t: f64, eye: Vec3, slot_y: &[f32], height: f32) -> Heard {
        self.run = false;
        let moved = (eye - self.last_eye).length() > 0.4000000059604645;
        if (t > f64::from(self.last) + 0.36000001430511475 || moved) && !self.pending {
            self.run = true;
            self.pending = true;
            let mut set = [false; D];
            let n = slot_y.len();
            for (s, &y) in slot_y.iter().enumerate() {
                let z = (s as f64 / n as f64 * D as f64) as usize;
                if !set[z] {
                    self.ys[z] = y;
                    set[z] = true;
                } else if (self.ys[z] - y).abs() > height {
                    self.ys[z] = (f64::from(eye.y) + 99999.0) as f32;
                }
            }
        } else if (f64::from(self.last) + 0.6000000238418579 < t || moved)
            && self.pending
            && self.mapped
        {
            self.mapped = false;
            const K: [f32; 2] = [0.11, 0.7];
            const E: [f32; 2] = [1.25, 2.6];
            const OFF: [f32; 2] = [0.001, 0.15];
            let mut sum = [0.0f32; 2];
            let step = (2.0 / W as f64) as f32;
            for z in 0..D {
                let y = self.ys[z];
                for row in 0..H {
                    let pz = ((row as f64 / H as f64) * 2.0 - 1.0) as f32;
                    // The columns start at x = 0, as the original's do.
                    let mut px = 0.0f32;
                    for col in 0..W {
                        let c = self.cells[(z * H + row) * W + col];
                        if f64::from(c) > 9.999999747378752e-05 {
                            let d = (Vec3::new(px, y, pz) - eye).length();
                            let v = c.clamp(0.0, 1.0);
                            for k in 0..2 {
                                let p = f64::from(d).powf(f64::from(E[k])) as f32;
                                let r =
                                    f64::from(K[k] * v) / (f64::from(p) + 0.0010000000474974513);
                                let term = (r - f64::from(OFF[k])) as f32;
                                sum[k] += term.clamp(0.0, 1.0);
                            }
                        }
                        px += step;
                    }
                }
            }
            for k in 0..2 {
                let s = sum[k].clamp(0.0, 1.0);
                self.prev[k] = self.new[k];
                self.new[k] = f64::from(s).powf(0.5) as f32;
            }
            self.pending = false;
            self.last = t as f32;
            self.last_eye = eye;
        }
        let a = (((t - f64::from(self.last)) / 0.5) as f32).clamp(0.0, 1.0);
        let level = [0, 1].map(|k| self.new[k] * a + (1.0 - a) * self.prev[k]);
        Heard {
            water: level[0],
            volumes: [
                ((f64::from(level[0]) - f64::from(level[1]) * 0.20000000298023224) * 1.0) as f32,
                (f64::from(level[1]) * 0.949999988079071) as f32,
            ],
        }
    }

    /// UpdateWaterReadbackVolPass over the water particles `cur` holds.
    pub fn tally(&mut self, enc: &mut wgpu::CommandEncoder, cur: usize) {
        if !self.run || self.stage != 0 {
            return;
        }
        enc.clear_buffer(&self.vol, 0, None);
        {
            let mut p = enc.begin_compute_pass(&Default::default());
            p.set_pipeline(&self.pipe);
            p.set_bind_group(0, &self.bgs[cur], &[]);
            p.dispatch_workgroups(crate::water::CAPACITY.div_ceil(64), 1, 1);
        }
        enc.copy_buffer_to_buffer(&self.vol, 0, &self.readback, 0, (W * H * D * 4) as u64);
        self.stage = 1;
    }

    /// After the frame's submission: start reading the tally, and take it
    /// when it arrives.
    pub fn read(&mut self, gpu: &Gpu) {
        if self.stage == 1 {
            let ready = self.ready.clone();
            self.readback
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |_| {
                    ready.store(true, Ordering::Release)
                });
            self.stage = 2;
        }
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        if self.stage == 2 && self.ready.swap(false, Ordering::Acquire) {
            if let Ok(v) = self.readback.slice(..).get_mapped_range() {
                let n: &[u32] = bytemuck::cast_slice(&v);
                for (c, &k) in self.cells.iter_mut().zip(n) {
                    *c = k as f32 * 0.01;
                }
            }
            self.readback.unmap();
            self.stage = 0;
            self.mapped = true;
        }
    }
}

/// FMOD volumes are whole steps of 1/255 (0x401430).
pub fn fmod_volume(v: f32) -> f32 {
    ((f64::from(v) * 255.0) as i32).clamp(0, 255) as f32 / 255.0
}
