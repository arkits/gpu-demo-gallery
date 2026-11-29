//! Native BC1/BC3 textures with the mip levels authored for the demo.
use crate::{
    Error,
    assets::{Assets, Reader},
};

#[derive(Clone, Copy)]
struct MapFormat {
    name: &'static str,
    width: u32,
    fourcc: [u8; 4],
    format: wgpu::TextureFormat,
    block_bytes: u32,
}

const FORMATS: [MapFormat; 2] = [
    MapFormat {
        name: "norm",
        width: 2048,
        fourcc: *b"DXT1",
        format: wgpu::TextureFormat::Bc1RgbaUnorm,
        block_bytes: 8,
    },
    MapFormat {
        name: "disp",
        width: 1024,
        fourcc: *b"DXT5",
        format: wgpu::TextureFormat::Bc3RgbaUnorm,
        block_bytes: 16,
    },
];
const START_SIZE: u32 = 256;

struct Dds<'a> {
    data: &'a [u8],
    width: u32,
    count: u32,
    block_bytes: u32,
}

impl<'a> Dds<'a> {
    fn read(bytes: &'a [u8], format: MapFormat) -> Result<Self, Error> {
        let mut input = Reader::new(bytes);
        input.tag(u32::from_le_bytes(*b"DDS "))?;
        input.tag(124)?;
        input.u32()?;
        let height = input.u32()?;
        let width = input.u32()?;
        input.take(8)?;
        let count = input.u32()?;
        input.take(52)?;
        let code = input.take(4)?;
        input.take(40)?;
        if width != height
            || ![START_SIZE, format.width].contains(&width)
            || count != width.ilog2() + 1
            || code != format.fourcc
        {
            return Err(format!("Invalid {} DDS header", format.name).into());
        }
        let data = input.take(input.remaining())?;
        let expected: usize = (0..count)
            .map(|mip| {
                let blocks = (width >> mip).div_ceil(4);
                (blocks * blocks * format.block_bytes) as usize
            })
            .sum();
        if data.len() != expected {
            return Err(format!("Invalid {} DDS mip-chain length", format.name).into());
        }
        Ok(Self {
            data,
            width,
            count,
            block_bytes: format.block_bytes,
        })
    }

    fn upload(&self, queue: &wgpu::Queue, target: &wgpu::Texture, layer: u32, skip_tail: bool) {
        let base = target.width().ilog2() - self.width.ilog2();
        let mut offset = 0;
        for mip in 0..self.count {
            let dim = self.width >> mip;
            if skip_tail && dim <= START_SIZE {
                break;
            }
            let blocks = dim.div_ceil(4);
            let pitch = blocks * self.block_bytes;
            let end = offset + (pitch * blocks) as usize;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: target,
                    mip_level: base + mip,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &self.data[offset..end],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(blocks),
                },
                wgpu::Extent3d {
                    width: blocks * 4,
                    height: blocks * 4,
                    depth_or_array_layers: 1,
                },
            );
            offset = end;
        }
    }
}

pub struct DetailMaps {
    textures: [wgpu::Texture; 2],
    loaded: [Vec<bool>; 2],
}

impl DetailMaps {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        assets: &Assets,
        names: &[String],
    ) -> Result<Self, Error> {
        let textures = FORMATS.map(|f| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(f.name),
                size: wgpu::Extent3d {
                    width: f.width,
                    height: f.width,
                    depth_or_array_layers: names.len() as u32,
                },
                mip_level_count: f.width.ilog2() + 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: f.format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        });
        for (i, f) in FORMATS.into_iter().enumerate() {
            for (layer, name) in names.iter().enumerate() {
                let bytes = assets.get(&format!("{name}_{}.dds", f.name))?;
                let dds = Dds::read(bytes, f)?;
                if dds.width != START_SIZE {
                    return Err("Expected an authored 256-pixel mip tail".into());
                }
                dds.upload(queue, &textures[i], layer as u32, false);
            }
        }
        Ok(Self {
            textures,
            loaded: std::array::from_fn(|_| vec![false; names.len()]),
        })
    }

    pub fn views(&self, full: bool) -> [wgpu::TextureView; 2] {
        std::array::from_fn(|i| {
            self.textures[i].create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                base_mip_level: if full {
                    0
                } else {
                    FORMATS[i].width.ilog2() - START_SIZE.ilog2()
                },
                ..Default::default()
            })
        })
    }

    pub fn append(
        &mut self,
        queue: &wgpu::Queue,
        names: &[String],
        pack: &[u8],
    ) -> Result<bool, Error> {
        let mut assets = Assets::default();
        assets.append(pack)?;
        for (key, bytes) in assets.entries() {
            let (i, f, name) = FORMATS
                .into_iter()
                .enumerate()
                .find_map(|(i, f)| {
                    key.strip_suffix(&format!("_{}.dds", f.name))
                        .map(|name| (i, f, name))
                })
                .ok_or_else(|| format!("Unexpected detail member {key}"))?;
            let layer = names
                .iter()
                .position(|v| v == name)
                .ok_or_else(|| format!("Unknown part map {key}"))?;
            let dds = Dds::read(bytes, f)?;
            if dds.width != f.width {
                return Err(format!("Expected full-resolution {key}").into());
            }
            dds.upload(queue, &self.textures[i], layer as u32, true);
            self.loaded[i][layer] = true;
        }
        Ok(self.loaded.iter().flatten().all(|&ready| ready))
    }
}
