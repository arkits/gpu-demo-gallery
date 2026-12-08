//! wgpu device, texture uploads and samplers for the cooked assets.

use crate::ue::tex::{Format, Texture};

mod bcn;

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub bc: bool,
    /// set by `Gpu::new`
    pub adapter: Option<wgpu::Adapter>,
    /// Buffers of one frame's commands, by usage and size, and how many of
    /// each the frame has taken (`frame_buffer`).
    frame_pool: std::cell::RefCell<std::collections::HashMap<(u32, u64), (Vec<wgpu::Buffer>, usize)>>,
}

/// Checks: the GPU time of each pass of a frame, where the adapter has
/// timestamp queries and `APOLLO_PROFILE` is set (`examples/bench.rs`).
pub struct Timing {
    set: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    labels: std::cell::RefCell<Vec<&'static str>>,
}

thread_local! {
    static TIMING: std::cell::Cell<Option<&'static Timing>> = const { std::cell::Cell::new(None) };
}

pub fn timing() -> Option<&'static Timing> {
    TIMING.with(|t| t.get())
}

/// A render pass's timestamps, when passes are timed.
pub fn stamp(label: &'static str) -> Option<wgpu::RenderPassTimestampWrites<'static>> {
    let t = timing()?;
    let i = t.next(label)?;
    Some(wgpu::RenderPassTimestampWrites { query_set: &t.set, beginning_of_pass_write_index: Some(i), end_of_pass_write_index: Some(i + 1) })
}

pub fn stamp_compute(label: &'static str) -> Option<wgpu::ComputePassTimestampWrites<'static>> {
    let t = timing()?;
    let i = t.next(label)?;
    Some(wgpu::ComputePassTimestampWrites { query_set: &t.set, beginning_of_pass_write_index: Some(i), end_of_pass_write_index: Some(i + 1) })
}

impl Timing {
    const MOST: u32 = 512;

    fn next(&self, label: &'static str) -> Option<u32> {
        let mut l = self.labels.borrow_mut();
        let i = l.len() as u32 * 2;
        if i + 2 > Self::MOST {
            return None;
        }
        l.push(label);
        Some(i)
    }

    /// Ends a frame's commands: its timestamps go to the buffer `read` reads.
    pub fn resolve(&self, enc: &mut wgpu::CommandEncoder) {
        let n = self.labels.borrow().len() as u32 * 2;
        if n > 0 {
            enc.resolve_query_set(&self.set, 0..n, &self.resolved, 0);
        }
    }

    /// Milliseconds of each pass of the frame resolved last, passes of one
    /// label added up, in the order they first ran (blocks). Starts over.
    pub fn read(&self, g: &Gpu) -> Vec<(&'static str, f64, usize)> {
        let labels = std::mem::take(&mut *self.labels.borrow_mut());
        let size = Self::MOST as u64 * 8;
        let b = g.device.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut e = g.device.create_command_encoder(&Default::default());
        e.copy_buffer_to_buffer(&self.resolved, 0, &b, 0, size);
        g.queue.submit([e.finish()]);
        b.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = g.device.poll(wgpu::PollType::wait_indefinitely());
        let d = b.slice(..).get_mapped_range().unwrap();
        let t: &[u64] = bytemuck::cast_slice(&d);
        let period = g.queue.get_timestamp_period() as f64;
        let mut out: Vec<(&'static str, f64, usize)> = Vec::new();
        let each = std::env::var_os("APOLLO_PROFILE").is_some_and(|v| v == "each");
        for (i, l) in labels.iter().enumerate() {
            let ms = t[i * 2 + 1].saturating_sub(t[i * 2]) as f64 * period / 1e6;
            if each {
                // every pass: when it began and ended after the frame's first
                eprintln!("{:8.2} to {:8.2} ms  {l}", t[i * 2].saturating_sub(t[0]) as f64 * period / 1e6, t[i * 2 + 1].saturating_sub(t[0]) as f64 * period / 1e6);
            }
            match out.iter_mut().find(|o| o.0 == *l) {
                Some(o) => {
                    o.1 += ms;
                    o.2 += 1;
                }
                None => out.push((l, ms, 1)),
            }
        }
        out
    }

    /// Forgets the passes recorded since the last `read`.
    pub fn restart(&self) {
        self.labels.borrow_mut().clear();
    }
}

pub const REQUIRED_LIMITS: wgpu::Limits = wgpu::Limits {
    max_bind_groups: 4,
    max_sampled_textures_per_shader_stage: 16,
    max_samplers_per_shader_stage: 16,
    max_uniform_buffers_per_shader_stage: 12,
    max_storage_buffers_per_shader_stage: 8,
    max_color_attachments: 8,
    ..wgpu::Limits::downlevel_defaults()
};

impl Gpu {
    pub async fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Gpu, String> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface,
                force_fallback_adapter: false,
                ..Default::default()
            })
            .await
            .map_err(|e| format!("no adapter: {e}"))?;
        let have = adapter.features();
        let mut want = wgpu::Features::empty();
        for f in [
            wgpu::Features::TEXTURE_COMPRESSION_BC,
            wgpu::Features::FLOAT32_FILTERABLE,
            wgpu::Features::DEPTH32FLOAT_STENCIL8,
            wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES,
            wgpu::Features::RG11B10UFLOAT_RENDERABLE,
            wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER,
        ] {
            if have.contains(f) {
                want |= f;
            }
        }
        let timed = std::env::var_os("APOLLO_PROFILE").is_some() && have.contains(wgpu::Features::TIMESTAMP_QUERY);
        if timed {
            want |= wgpu::Features::TIMESTAMP_QUERY;
        }
        let al = adapter.limits();
        let limits = wgpu::Limits {
            max_texture_dimension_2d: al.max_texture_dimension_2d.min(16384),
            max_texture_dimension_3d: al.max_texture_dimension_3d.min(2048),
            max_storage_buffer_binding_size: al.max_storage_buffer_binding_size,
            max_buffer_size: al.max_buffer_size,
            max_storage_textures_per_shader_stage: al.max_storage_textures_per_shader_stage.min(8),
            max_compute_workgroup_storage_size: al.max_compute_workgroup_storage_size,
            max_compute_invocations_per_workgroup: al.max_compute_invocations_per_workgroup,
            max_compute_workgroup_size_x: al.max_compute_workgroup_size_x,
            max_compute_workgroup_size_y: al.max_compute_workgroup_size_y,
            max_compute_workgroup_size_z: al.max_compute_workgroup_size_z,
            max_uniform_buffer_binding_size: al.max_uniform_buffer_binding_size,
            max_inter_stage_shader_variables: al.max_inter_stage_shader_variables,
            max_color_attachment_bytes_per_sample: al.max_color_attachment_bytes_per_sample,
            max_vertex_attributes: al.max_vertex_attributes.min(16),
            max_sampled_textures_per_shader_stage: al.max_sampled_textures_per_shader_stage.min(32),
            ..REQUIRED_LIMITS
        };
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("apollo-11"),
                required_features: want,
                required_limits: limits,
                ..Default::default()
            })
            .await
            .map_err(|e| format!("device: {e}"))?;
        if timed {
            let t = Timing {
                set: device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("pass times"), ty: wgpu::QueryType::Timestamp, count: Timing::MOST }),
                resolved: device.create_buffer(&wgpu::BufferDescriptor { label: Some("pass times"), size: Timing::MOST as u64 * 8, usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC, mapped_at_creation: false }),
                labels: Default::default(),
            };
            TIMING.with(|c| c.set(Some(Box::leak(Box::new(t)))));
        }
        Ok(Gpu {
            device,
            queue,
            bc: want.contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            adapter: Some(adapter),
            frame_pool: Default::default(),
        })
    }

    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue) -> Gpu {
        let bc = device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        Gpu { device, queue, bc, adapter: None, frame_pool: Default::default() }
    }

    /// Features the renderer uses when the adapter has them.
    pub fn wanted_features(adapter: &wgpu::Adapter) -> wgpu::Features {
        adapter.features()
            & (wgpu::Features::TEXTURE_COMPRESSION_BC
                | wgpu::Features::FLOAT32_FILTERABLE
                | wgpu::Features::DEPTH32FLOAT_STENCIL8
                | wgpu::Features::RG11B10UFLOAT_RENDERABLE
                | wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER)
    }

    pub fn buffer(&self, label: &str, data: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        use wgpu::util::DeviceExt;
        let mut d = data.to_vec();
        while d.len() % 4 != 0 || d.is_empty() {
            d.push(0);
        }
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: &d,
                usage,
            })
    }

    /// A buffer for the current frame's commands only, written with
    /// `write_buffer` into one kept from earlier frames. wgpu 30 on the web
    /// frees nothing when a buffer is dropped, so the hundred a frame made
    /// with `buffer` piled up until Chrome refused `mappedAtCreation`
    /// ("size (576) is too large for the implementation") and iOS Safari
    /// mapped short ranges ("Length out of range of buffer"). Valid until
    /// `next_frame`.
    pub fn frame_buffer(&self, label: &str, data: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let mut d = data.to_vec();
        while d.len() % 4 != 0 || d.is_empty() {
            d.push(0);
        }
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        let size = d.len() as u64;
        let mut pool = self.frame_pool.borrow_mut();
        let (bufs, used) = pool.entry((usage.bits(), size)).or_default();
        if *used == bufs.len() {
            bufs.push(self.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false }));
        }
        let b = bufs[*used].clone();
        *used += 1;
        self.queue.write_buffer(&b, 0, &d);
        b
    }

    /// `uniform` for the current frame only (`frame_buffer`).
    pub fn frame_uniform(&self, label: &str, data: &[u8]) -> wgpu::Buffer {
        let mut d = data.to_vec();
        d.resize(d.len().div_ceil(16).max(1) * 16, 0);
        self.frame_buffer(label, &d, wgpu::BufferUsages::UNIFORM)
    }

    /// Starts a frame: the last frame's commands were submitted, so its
    /// `frame_buffer`s can be written again.
    pub fn next_frame(&self) {
        for (_, used) in self.frame_pool.borrow_mut().values_mut() {
            *used = 0;
        }
    }

    pub fn uniform(&self, label: &str, data: &[u8]) -> wgpu::Buffer {
        // D3D11 constant buffers are multiples of 16 bytes.
        let mut d = data.to_vec();
        d.resize(d.len().div_ceil(16).max(1) * 16, 0);
        self.buffer(
            label,
            &d,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        )
    }
}

pub fn format_of(f: Format, srgb: bool) -> wgpu::TextureFormat {
    use wgpu::TextureFormat as T;
    match (f, srgb) {
        (Format::Dxt1, false) => T::Bc1RgbaUnorm,
        (Format::Dxt1, true) => T::Bc1RgbaUnormSrgb,
        (Format::Dxt5, false) => T::Bc3RgbaUnorm,
        (Format::Dxt5, true) => T::Bc3RgbaUnormSrgb,
        (Format::Bc5, _) => T::Bc5RgUnorm,
        (Format::G8, _) => T::R8Unorm,
        (Format::Bgra8, false) => T::Bgra8Unorm,
        (Format::Bgra8, true) => T::Bgra8UnormSrgb,
        (Format::FloatRgba, _) => T::Rgba16Float,
    }
}

/// Uploads a cooked texture (all mips, cube faces as layers). G8 and BGRA
/// ignore sRGB the way UE does for grayscale (`PF_G8` stays linear).
pub fn upload(gpu: &Gpu, t: &Texture, skip_mips: usize) -> wgpu::Texture {
    let srgb = t.srgb() && !matches!(t.format, Format::Bc5 | Format::G8 | Format::FloatRgba);
    // Without BC support (phones) the blocks are decoded here to RGBA8, which takes
    // four to eight times the memory, so large textures drop their top level.
    let decode = !gpu.bc && matches!(t.format, Format::Dxt1 | Format::Dxt5 | Format::Bc5);
    let format = match (decode, srgb) {
        (true, false) => wgpu::TextureFormat::Rgba8Unorm,
        (true, true) => wgpu::TextureFormat::Rgba8UnormSrgb,
        (false, _) => format_of(t.format, srgb),
    };
    let layers = if t.cube { 6 } else { 1 };
    let big = decode && t.mips.len() > 1 && t.mips[0].width.max(t.mips[0].height) > 1024;
    let skip = (skip_mips + usize::from(big)).min(t.mips.len() - 1);
    let mips = &t.mips[skip..];
    let (w, h) = (mips[0].width, mips[0].height);
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(&t.name),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: layers,
        },
        mip_level_count: mips.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let (bw, bb) = t.format.block();
    for (level, m) in mips.iter().enumerate() {
        if decode {
            let face = (m.width.div_ceil(bw) * bb * m.height.div_ceil(bw)) as usize;
            // Levels below a block are stored at 4x4; the texture's level is smaller.
            let (lw, lh) = ((w >> level).max(1), (h >> level).max(1));
            for l in 0..layers as usize {
                let full = bcn::decode(t.format, m.width, m.height, &m.data[face * l..face * (l + 1)]);
                let rgba: Vec<u8> = full
                    .chunks_exact(m.width as usize * 4)
                    .take(lh as usize)
                    .flat_map(|row| &row[..lw as usize * 4])
                    .copied()
                    .collect();
                gpu.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &tex,
                        mip_level: level as u32,
                        origin: wgpu::Origin3d { x: 0, y: 0, z: l as u32 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    &rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(lw * 4),
                        rows_per_image: Some(lh),
                    },
                    wgpu::Extent3d { width: lw, height: lh, depth_or_array_layers: 1 },
                );
            }
            continue;
        }
        // BC mips smaller than a block still occupy a whole block.
        let (pw, ph) = if bw > 1 {
            (
                m.width.max(4).div_ceil(4) * 4,
                m.height.max(4).div_ceil(4) * 4,
            )
        } else {
            (m.width, m.height)
        };
        let row = m.width.div_ceil(bw) * bb;
        let rows = m.height.div_ceil(bw);
        let face = (row * rows) as usize;
        for l in 0..layers {
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: l },
                    aspect: wgpu::TextureAspect::All,
                },
                &m.data[face * l as usize..face * (l as usize + 1)],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(rows),
                },
                wgpu::Extent3d {
                    width: pw.min(w.max(pw)),
                    height: ph,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
    tex
}

/// Sampler for a texture's own settings (UE 4.2 `FTexture::GetSamplerFilter`:
/// TF_Default follows the texture group, which is trilinear-anisotropic for
/// world textures in BaseDeviceProfiles; we use 8x aniso like the
/// `TEXTUREGROUP_World` default).
pub fn sampler_desc(t: &Texture) -> wgpu::SamplerDescriptor<'static> {
    let addr = |s: &str| match s {
        "TA_Clamp" => wgpu::AddressMode::ClampToEdge,
        "TA_Mirror" => wgpu::AddressMode::MirrorRepeat,
        _ => wgpu::AddressMode::Repeat,
    };
    let (mag, min, mip, aniso) = match t.filter() {
        "TF_Nearest" => (
            wgpu::FilterMode::Nearest,
            wgpu::FilterMode::Nearest,
            wgpu::MipmapFilterMode::Nearest,
            1,
        ),
        "TF_Bilinear" => (
            wgpu::FilterMode::Linear,
            wgpu::FilterMode::Linear,
            wgpu::MipmapFilterMode::Nearest,
            1,
        ),
        "TF_Trilinear" => (
            wgpu::FilterMode::Linear,
            wgpu::FilterMode::Linear,
            wgpu::MipmapFilterMode::Linear,
            1,
        ),
        _ => (
            wgpu::FilterMode::Linear,
            wgpu::FilterMode::Linear,
            wgpu::MipmapFilterMode::Linear,
            8,
        ),
    };
    wgpu::SamplerDescriptor {
        label: None,
        address_mode_u: addr(t.address("AddressX")),
        address_mode_v: addr(t.address("AddressY")),
        address_mode_w: wgpu::AddressMode::Repeat,
        mag_filter: mag,
        min_filter: min,
        mipmap_filter: mip,
        anisotropy_clamp: aniso,
        ..Default::default()
    }
}
