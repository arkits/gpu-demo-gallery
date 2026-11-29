//! The device, and textures and samplers made from the demo's files.
use wgpu::util::DeviceExt;

use crate::Error;
use crate::image::{Image, Kind, Volume};

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    pub async fn from_adapter(adapter: &wgpu::Adapter) -> Result<Self, Error> {
        let mut limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        limits.max_storage_buffers_per_shader_stage = 8;
        limits.max_storage_buffer_binding_size = adapter.limits().max_storage_buffer_binding_size;
        limits.max_buffer_size = adapter.limits().max_buffer_size;
        limits.max_texture_dimension_3d = 2048;
        limits.max_compute_invocations_per_workgroup = 256;
        limits.max_compute_workgroup_size_x = 256;
        limits.max_compute_workgroup_size_y = 256;
        limits.max_compute_workgroups_per_dimension = 65535;
        limits.max_sampled_textures_per_shader_stage = 16;
        limits.max_uniform_buffer_binding_size = 65536;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("cascades"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                ..Default::default()
            })
            .await?;
        Ok(Self { device, queue })
    }

    pub fn buffer(&self, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: size.max(16).next_multiple_of(16),
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn buffer_init(&self, label: &str, data: &[u8], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let mut d = data.to_vec();
        d.resize(d.len().max(16).next_multiple_of(16), 0);
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: &d,
                usage: usage | wgpu::BufferUsages::COPY_DST,
            })
    }

    pub fn uniform(&self, label: &str, size: u64) -> wgpu::Buffer {
        self.buffer(label, size, wgpu::BufferUsages::UNIFORM)
    }

    pub fn image(&self, label: &str, img: &Image) -> wgpu::Texture {
        let format = match img.kind {
            Kind::Rgba8 => wgpu::TextureFormat::Rgba8Unorm,
            Kind::Rg8 => wgpu::TextureFormat::Rg8Unorm,
            Kind::R8 => wgpu::TextureFormat::R8Unorm,
        };
        let t = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: img.width,
                height: img.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: img.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (l, data) in img.levels.iter().enumerate() {
            let (w, h) = img.level_size(l);
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &t,
                    mip_level: l as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * img.kind.bytes() as u32),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        t
    }

    pub fn volume(&self, label: &str, v: &Volume) -> wgpu::Texture {
        let format = match v.texel {
            8 => wgpu::TextureFormat::Rgba16Float,
            _ => wgpu::TextureFormat::Rgba8Unorm,
        };
        let [w, h, d] = v.size;
        let t = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: d,
            },
            mip_level_count: v.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (l, data) in v.levels.iter().enumerate() {
            let [lw, lh, ld] = v.size.map(|s| (s >> l).max(1));
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &t,
                    mip_level: l as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(lw * v.texel),
                    rows_per_image: Some(lh),
                },
                wgpu::Extent3d {
                    width: lw,
                    height: lh,
                    depth_or_array_layers: ld,
                },
            );
        }
        t
    }

    /// A cube from a vertical cross picture (3 faces wide, 4 high): +Y top,
    /// -X +Z +X middle, -Y below, -Z at the bottom turned half a turn. Rows
    /// are as stored (from the bottom); the split is nvImage's.
    pub fn cross_cube(&self, label: &str, img: &Image) -> wgpu::Texture {
        let fw = img.width / 3;
        let fh = img.height / 4;
        let s = fw;
        let px = |x: u32, y: u32| {
            let o = ((y * img.width + x) * 4) as usize;
            [
                img.levels[0][o],
                img.levels[0][o + 1],
                img.levels[0][o + 2],
                img.levels[0][o + 3],
            ]
        };
        let face = |f: usize| -> Vec<u8> {
            let mut out = Vec::with_capacity((s * s * 4) as usize);
            for j in 0..s {
                for i in 0..s {
                    let h = img.height;
                    let (x, y) = match f {
                        0 => (2 * fw + i, h - (fh + j + 1)),
                        1 => (i, h - (fh + j + 1)),
                        2 => (fw + i, 4 * fh - j - 1),
                        3 => (fw + i, 2 * fh - j - 1),
                        4 => (fw + i, h - (fh + j + 1)),
                        _ => (2 * fw - (i + 1), j),
                    };
                    out.extend(px(x.min(img.width - 1), y.min(img.height - 1)));
                }
            }
            out
        };
        let t = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: s,
                height: s,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for f in 0..6 {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &t,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: f as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &face(f),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(s * 4),
                    rows_per_image: Some(s),
                },
                wgpu::Extent3d {
                    width: s,
                    height: s,
                    depth_or_array_layers: 1,
                },
            );
        }
        t
    }

    pub fn target(
        &self,
        label: &str,
        size: [u32; 3],
        format: wgpu::TextureFormat,
        samples: u32,
    ) -> wgpu::Texture {
        let dimension = if size[2] > 1 && format != wgpu::TextureFormat::Rgba16Float {
            wgpu::TextureDimension::D3
        } else {
            wgpu::TextureDimension::D2
        };
        self.target_dim(label, size, format, samples, dimension)
    }

    pub fn target_dim(
        &self,
        label: &str,
        size: [u32; 3],
        format: wgpu::TextureFormat,
        samples: u32,
        dimension: wgpu::TextureDimension,
    ) -> wgpu::Texture {
        let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST;
        if samples == 1 {
            usage |= wgpu::TextureUsages::TEXTURE_BINDING;
        }
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: size[2],
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension,
            format,
            usage,
            view_formats: &[],
        })
    }
}

pub fn sampler(
    gpu: &Gpu,
    filter: wgpu::FilterMode,
    mip: wgpu::MipmapFilterMode,
    wrap: [wgpu::AddressMode; 3],
    aniso: u16,
) -> wgpu::Sampler {
    gpu.device.create_sampler(&wgpu::SamplerDescriptor {
        label: None,
        address_mode_u: wrap[0],
        address_mode_v: wrap[1],
        address_mode_w: wrap[2],
        mag_filter: filter,
        min_filter: filter,
        mipmap_filter: mip,
        anisotropy_clamp: aniso.max(1),
        ..Default::default()
    })
}

/// The samplers the shaders name.
pub struct Samplers {
    pub linear_repeat: wgpu::Sampler,
    pub nearest_repeat: wgpu::Sampler,
    pub linear_clamp: wgpu::Sampler,
    pub lin_cxy_wz: wgpu::Sampler,
    pub near_cxy_wz: wgpu::Sampler,
    pub aniso: wgpu::Sampler,
}

impl Samplers {
    pub fn new(gpu: &Gpu, aniso: u16) -> Self {
        use wgpu::AddressMode::{ClampToEdge as C, Repeat as R};
        use wgpu::FilterMode::{Linear as L, Nearest as N};
        use wgpu::MipmapFilterMode as M;
        Self {
            linear_repeat: sampler(gpu, L, M::Linear, [R; 3], 1),
            nearest_repeat: sampler(gpu, N, M::Nearest, [R; 3], 1),
            linear_clamp: sampler(gpu, L, M::Linear, [C; 3], 1),
            lin_cxy_wz: sampler(gpu, L, M::Linear, [C, C, R], 1),
            near_cxy_wz: sampler(gpu, N, M::Nearest, [C, C, R], 1),
            aniso: sampler(gpu, L, M::Linear, [R; 3], aniso),
        }
    }
}
