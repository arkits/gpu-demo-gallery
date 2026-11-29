//! wgpu device, texture uploads and samplers for the cooked assets.

use crate::ue::tex::{Format, Texture};

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub bc: bool,
    /// set by `Gpu::new`
    pub adapter: Option<wgpu::Adapter>,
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
        Ok(Gpu {
            device,
            queue,
            bc: want.contains(wgpu::Features::TEXTURE_COMPRESSION_BC),
            adapter: Some(adapter),
        })
    }

    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue) -> Gpu {
        let bc = device.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        Gpu { device, queue, bc, adapter: None }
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
    let format = format_of(t.format, srgb);
    let layers = if t.cube { 6 } else { 1 };
    let skip = skip_mips.min(t.mips.len() - 1);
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
