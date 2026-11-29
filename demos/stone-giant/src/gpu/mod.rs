//! wgpu plumbing: textures from DDS, samplers from D3D11 sampler states, and a
//! per-frame arena for constant buffers.

pub mod dds;

use std::collections::HashMap;

use crate::res::shaderlib::{States, rs};

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// BC1/BC3/BC5 sampling is available.
    pub bc: bool,
    samplers: std::cell::RefCell<HashMap<Vec<(u32, u32)>, wgpu::Sampler>>,
}

pub struct Texture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// sRGB view (diffuse and material maps are sampled with srgb = 1).
    pub srgb: Option<wgpu::TextureView>,
    pub size: [u32; 2],
}

fn wformat(f: dds::Format, bc: bool) -> (wgpu::TextureFormat, Option<wgpu::TextureFormat>) {
    use wgpu::TextureFormat as T;
    match f {
        dds::Format::Bc1 if bc => (T::Bc1RgbaUnorm, Some(T::Bc1RgbaUnormSrgb)),
        dds::Format::Bc3 if bc => (T::Bc3RgbaUnorm, Some(T::Bc3RgbaUnormSrgb)),
        dds::Format::Bc5 if bc => (T::Bc5RgUnorm, None),
        dds::Format::Bgra8 => (T::Bgra8Unorm, Some(T::Bgra8UnormSrgb)),
        dds::Format::Rgba16f => (T::Rgba16Float, None),
        _ => (T::Rgba8Unorm, Some(T::Rgba8UnormSrgb)),
    }
}

impl Gpu {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let bc = device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        Gpu {
            device,
            queue,
            bc,
            samplers: Default::default(),
        }
    }

    pub fn texture(&self, label: &str, d: &dds::Dds) -> Texture {
        let (format, srgb) = wformat(d.format, self.bc);
        let decode = !self.bc
            && matches!(
                d.format,
                dds::Format::Bc1 | dds::Format::Bc3 | dds::Format::Bc5
            );
        // Compressed formats need whole blocks: skip mips smaller than 4 when the
        // top level isn't a multiple of 4 (never the case in this demo).
        let mips = d.mips;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: d.width,
                height: d.height,
                depth_or_array_layers: d.faces,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: srgb.as_slice(),
        });
        for (face, mip, w, h, bytes) in d.levels() {
            let (pw, ph) = if format.is_compressed() {
                (w.div_ceil(4) * 4, h.div_ceil(4) * 4)
            } else {
                (w, h)
            };
            let (data, bpr, rows);
            let owned;
            if decode {
                owned = decode_rgba(d.format, w, h, bytes);
                data = &owned[..];
                bpr = w * 4;
                rows = h;
            } else {
                data = bytes;
                let (bb, bs) = d.format.block();
                bpr = (w.div_ceil(bs as u32)) * bb as u32;
                rows = h.div_ceil(bs as u32);
            }
            let _ = (pw, ph);
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: mip,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: face,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(rows),
                },
                wgpu::Extent3d {
                    width: if decode { w } else { pw },
                    height: if decode { h } else { ph },
                    depth_or_array_layers: 1,
                },
            );
        }
        let dim = if d.faces == 6 {
            wgpu::TextureViewDimension::Cube
        } else {
            wgpu::TextureViewDimension::D2
        };
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(dim),
            ..Default::default()
        });
        let srgb = srgb.map(|f| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(f),
                dimension: Some(dim),
                ..Default::default()
            })
        });
        Texture {
            texture,
            view,
            srgb,
            size: [d.width, d.height],
        }
    }

    /// A sampler for D3D11 sampler states (engine ids in `res::shaderlib::rs`).
    pub fn sampler(&self, states: &States) -> wgpu::Sampler {
        let mut key: Vec<(u32, u32)> = states.iter().copied().filter(|s| s.0 != rs::SRGB).collect();
        key.sort_unstable();
        if let Some(s) = self.samplers.borrow().get(&key) {
            return s.clone();
        }
        let get = |id: u32| key.iter().find(|s| s.0 == id).map(|s| s.1);
        let addr = |v: Option<u32>| match v {
            Some(2) => wgpu::AddressMode::MirrorRepeat,
            Some(3) => wgpu::AddressMode::ClampToEdge,
            Some(4) => wgpu::AddressMode::ClampToBorder,
            Some(5) => wgpu::AddressMode::MirrorRepeat,
            Some(1) => wgpu::AddressMode::Repeat,
            // D3D11's default sampler state is clamp.
            _ => wgpu::AddressMode::ClampToEdge,
        };
        // D3D11_FILTER: bit 0 mip linear, bit 2 mag linear, bit 4 min linear,
        // 0x55 anisotropic, 0x80 comparison. Default: min/mag/mip linear.
        let filter = get(rs::FILTER).unwrap_or(0x15);
        let lin = |b: u32| {
            if filter & b != 0 || filter & 0x40 != 0 {
                wgpu::FilterMode::Linear
            } else {
                wgpu::FilterMode::Nearest
            }
        };
        let aniso = if filter & 0x40 != 0 {
            get(5).unwrap_or(16).clamp(1, 16) as u16
        } else {
            1
        };
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: None,
            address_mode_u: addr(get(rs::ADDRESS_U)),
            address_mode_v: addr(get(rs::ADDRESS_V)),
            address_mode_w: addr(get(rs::ADDRESS_W)),
            mag_filter: lin(4),
            min_filter: lin(0x10),
            mipmap_filter: if filter & 1 != 0 || filter & 0x40 != 0 {
                wgpu::MipmapFilterMode::Linear
            } else {
                wgpu::MipmapFilterMode::Nearest
            },
            lod_min_clamp: 0.0,
            lod_max_clamp: 32.0,
            compare: if filter & 0x80 != 0 {
                Some(wgpu::CompareFunction::LessEqual)
            } else {
                None
            },
            anisotropy_clamp: aniso,
            border_color: Some(wgpu::SamplerBorderColor::TransparentBlack),
        });
        self.samplers.borrow_mut().insert(key, sampler.clone());
        sampler
    }
}

fn decode_rgba(f: dds::Format, w: u32, h: u32, b: &[u8]) -> Vec<u8> {
    let (bb, _) = f.block();
    let bw = w.div_ceil(4) as usize;
    let bh = h.div_ceil(4) as usize;
    let mut out = vec![0u8; (w * h * 4) as usize];
    let mut px = [[0u8; 4]; 16];
    for by in 0..bh {
        for bx in 0..bw {
            let o = (by * bw + bx) * bb;
            let Some(blk) = b.get(o..o + bb) else {
                continue;
            };
            dds::decode_block(f, blk, &mut px);
            for y in 0..4 {
                for x in 0..4 {
                    let (px_x, px_y) = (bx * 4 + x, by * 4 + y);
                    if px_x < w as usize && px_y < h as usize {
                        let i = (px_y * w as usize + px_x) * 4;
                        out[i..i + 4].copy_from_slice(&px[y * 4 + x]);
                    }
                }
            }
        }
    }
    out
}

/// Per-frame constant-buffer arena: draws push their constants here and bind
/// ranges of one buffer; the whole frame uploads in one write.
pub struct Arena {
    pub buffer: wgpu::Buffer,
    pub data: Vec<u8>,
    align: usize,
}

impl Arena {
    pub fn new(gpu: &Gpu, size: u64) -> Self {
        let align = gpu.device.limits().min_uniform_buffer_offset_alignment as usize;
        Arena {
            buffer: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("arena"),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            data: Vec::new(),
            align,
        }
    }
    pub fn reset(&mut self) {
        self.data.clear();
    }
    /// Returns the offset; None if the arena is full this frame.
    pub fn push(&mut self, bytes: &[u8]) -> Option<u64> {
        let o = self.data.len().next_multiple_of(self.align);
        if (o + bytes.len()) as u64 > self.buffer.size() {
            return None;
        }
        self.data.resize(o, 0);
        self.data.extend_from_slice(bytes);
        Some(o as u64)
    }
    pub fn upload(&self, gpu: &Gpu) {
        if !self.data.is_empty() {
            let n = self.data.len().next_multiple_of(4);
            let mut d = self.data.clone();
            d.resize(n, 0);
            gpu.queue.write_buffer(&self.buffer, 0, &d);
        }
    }
}
