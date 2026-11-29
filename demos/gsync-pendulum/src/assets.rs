use wgpu::util::DeviceExt;

use crate::Error;

pub const PARTS: usize = 7;
pub const GROUND: usize = 0;
pub const ROOF: usize = 1;
pub const COLUMNS: usize = 2;
pub const FLOOR: usize = 3;
pub const HINGE: usize = 4;
pub const SWING: usize = 5;
pub const FACE: usize = 6;

pub struct Part {
    pub slot: usize,
    pub indices: std::ops::Range<u32>,
}

pub struct Meshes {
    pub vertices: Vec<wgpu::Buffer>,
    pub indices: wgpu::Buffer,
    pub parts: [Part; PARTS],
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, size: usize) -> Result<&'a [u8], Error> {
        let (head, tail) = self
            .0
            .split_at_checked(size)
            .ok_or("Truncated Pendulum content")?;
        self.0 = tail;
        Ok(head)
    }

    fn word(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }

    fn blob(&mut self) -> Result<&'a [u8], Error> {
        let size = self.word()? as usize;
        self.take(size)
    }
}

impl Meshes {
    pub fn load(device: &wgpu::Device, bytes: &[u8]) -> Result<Self, Error> {
        let mut reader = Bytes(bytes);
        if reader.take(8)? != b"PENDM001" || reader.word()? != 4 || reader.word()? != PARTS as u32 {
            return Err("Invalid Pendulum mesh pack header".into());
        }
        let index_bytes = reader.word()? as usize;
        let mut parts = Vec::with_capacity(PARTS);
        for _ in 0..PARTS {
            let slot = reader.word()? as usize;
            let start = reader.word()?;
            let count = reader.word()?;
            let end = start.checked_add(count).ok_or("Invalid triangle range")?;
            if slot >= 4 || end as usize > index_bytes / 4 || count % 3 != 0 {
                return Err("Invalid triangle range".into());
            }
            parts.push(Part {
                slot,
                indices: start..end,
            });
        }
        let mut vertices = Vec::with_capacity(4);
        for _ in 0..4 {
            let stream = reader.blob()?;
            if stream.is_empty() || stream.len() % 32 != 0 {
                return Err("Invalid vertex data".into());
            }
            vertices.push(
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Scene vertex stream"),
                    contents: stream,
                    usage: wgpu::BufferUsages::VERTEX,
                }),
            );
        }
        let indices = reader.take(index_bytes)?;
        if !reader.0.is_empty() {
            return Err("Unexpected trailing mesh data".into());
        }
        let indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Scene indices"),
            contents: indices,
            usage: wgpu::BufferUsages::INDEX,
        });
        Ok(Self {
            vertices,
            indices,
            parts: parts.try_into().map_err(|_| "Wrong part count")?,
        })
    }
}

pub fn textures(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bytes: &[u8],
) -> Result<Vec<wgpu::TextureView>, Error> {
    let mut reader = Bytes(bytes);
    if reader.take(8)? != b"PENDT001" {
        return Err("Invalid Pendulum texture pack header".into());
    }
    let mut views = Vec::with_capacity(7);
    for name in ["marble", "ao", "ground", "dirt", "sign", "vignette"] {
        let mips = reader.word()?;
        if !(1..=12).contains(&mips) {
            return Err("Invalid texture mip count".into());
        }
        let mut texture: Option<wgpu::Texture> = None;
        for level in 0..mips {
            let mut png = png::Decoder::new(std::io::Cursor::new(reader.blob()?)).read_info()?;
            let mut rgba = vec![0; png.output_buffer_size().ok_or("PNG size overflow")?];
            let meta = png.next_frame(&mut rgba)?;
            let extent = wgpu::Extent3d {
                width: meta.width,
                height: meta.height,
                depth_or_array_layers: 1,
            };
            if meta.color_type != png::ColorType::Rgba
                || meta.bit_depth != png::BitDepth::Eight
                || meta.width == 0
                || meta.height == 0
                || meta.width.max(meta.height) > 2048
            {
                return Err("Unexpected texture layout".into());
            }
            let texture = texture.get_or_insert_with(|| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(name),
                    size: extent,
                    mip_level_count: mips,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: if matches!(name, "ao" | "vignette") {
                        wgpu::TextureFormat::Rgba8Unorm
                    } else {
                        wgpu::TextureFormat::Rgba8UnormSrgb
                    },
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            });
            if texture
                .size()
                .mip_level_size(level, wgpu::TextureDimension::D2)
                != extent
            {
                return Err("Incorrect texture mip dimensions".into());
            }
            upload(queue, texture, level, 0, extent, 4, &rgba);
        }
        views.push(
            texture
                .ok_or("Missing scene texture")?
                .create_view(&Default::default()),
        );
    }
    let environment = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("76a environment"),
        size: wgpu::Extent3d {
            width: 256,
            height: 256,
            depth_or_array_layers: 6,
        },
        mip_level_count: 9,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for face in 0..6 {
        for level in 0..9 {
            let size = 256 >> level;
            let extent = wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            };
            let data = reader.take((size * size * 8) as usize)?;
            upload(queue, &environment, level, face, extent, 8, data);
        }
    }
    if !reader.0.is_empty() {
        return Err("Unexpected trailing texture data".into());
    }
    views.push(environment.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    }));
    Ok(views)
}

fn upload(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    level: u32,
    layer: u32,
    size: wgpu::Extent3d,
    stride: u32,
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: level,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: layer,
            },
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * stride),
            rows_per_image: Some(size.height),
        },
        size,
    );
}
