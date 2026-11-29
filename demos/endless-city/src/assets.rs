use std::collections::HashMap;

use crate::Error;

#[cfg(not(target_arch = "wasm32"))]
pub const PACKS: [&str; 3] = ["scene.bin", "norm.bin", "disp.bin"];
#[cfg(not(target_arch = "wasm32"))]
pub const AUDIO: [&str; 5] = [
    "city_music_loop.mp3",
    "dronemachine02.mp3",
    "preload_dronemystery.mp3",
    "preload_dronesci-fi01.mp3",
    "preload_dronewind03.mp3",
];

#[derive(Default)]
pub struct Assets {
    entries: HashMap<String, Vec<u8>>,
}

impl Assets {
    pub fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let mut input = Reader::new(bytes);
        if input.take(8)? != b"ECITY001" {
            return Err("Invalid Endless City content pack".into());
        }
        let count = input.u32()? as usize;
        if count > input.remaining() / 8 {
            return Err("Invalid pack member count".into());
        }
        let mut entries = HashMap::with_capacity(count);
        for _ in 0..count {
            let name = input.u32()? as usize;
            let size = input.u32()? as usize;
            let name = std::str::from_utf8(input.take(name)?)?.to_owned();
            if self.entries.contains_key(&name)
                || entries.insert(name, input.take(size)?.to_vec()).is_some()
            {
                return Err("Duplicate member in Endless City content".into());
            }
        }
        if input.remaining() != 0 {
            return Err("Unexpected bytes after Endless City pack".into());
        }
        self.entries.extend(entries);
        Ok(())
    }

    pub fn get(&self, name: &str) -> Result<&[u8], Error> {
        self.entries
            .get(name)
            .map(Vec::as_slice)
            .ok_or_else(|| format!("Missing demo content: {name}").into())
    }

    pub fn image(&self, name: &str) -> Result<Image, Error> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(self.get(name)?)).read_info()?;
        let size = reader.output_buffer_size().ok_or("Invalid image size")?;
        let mut data = vec![0; size];
        let info = reader.next_frame(&mut data)?;
        if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
            return Err(format!("{name}: expected RGBA8 image").into());
        }
        Ok(Image {
            width: info.width,
            height: info.height,
            data,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_dir(dir: &std::path::Path) -> Result<Self, Error> {
        let mut assets = Self::default();
        for name in PACKS {
            let path = dir.join(name);
            let bytes =
                std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            assets.append(&bytes)?;
        }
        Ok(assets)
    }
}

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

pub struct Reader<'a> {
    tail: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(tail: &'a [u8]) -> Self {
        Self { tail }
    }

    pub fn remaining(&self) -> usize {
        self.tail.len()
    }

    pub fn take(&mut self, size: usize) -> Result<&'a [u8], Error> {
        let (bytes, tail) = self
            .tail
            .split_at_checked(size)
            .ok_or("Truncated content")?;
        self.tail = tail;
        Ok(bytes)
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    pub fn count(&mut self, stride: usize) -> Result<usize, Error> {
        let count = self.u32()? as usize;
        if count > self.remaining() / stride {
            return Err("Invalid array size in original geometry".into());
        }
        Ok(count)
    }

    pub fn name(&mut self) -> Result<String, Error> {
        let size = self.count(1)?;
        Ok(std::str::from_utf8(self.take(size)?)?.to_owned())
    }

    pub fn tag(&mut self, expected: u32) -> Result<(), Error> {
        let tag = self.u32()?;
        if tag != expected {
            return Err(format!("Unexpected NMB tag {tag:#x}, expected {expected:#x}").into());
        }
        Ok(())
    }
}
