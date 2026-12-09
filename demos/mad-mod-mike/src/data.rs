//! Read the extracted assets or the same files in a losslessly compressed pack.
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use crate::{Error, demo, model::CUBE_FACE_FIELDS, tree, tree::read_binary};

const MAGIC: &[u8; 8] = b"NVVIEWR1";

/// Paths in scene files are relative to the original viewer executable.
pub(crate) fn asset_name(path: &str) -> String {
    path.replace('\\', "/")
        .trim_start_matches("../")
        .trim_start_matches("./")
        .to_ascii_lowercase()
}

#[derive(Default)]
pub struct Files(BTreeMap<String, Vec<u8>>);

impl Files {
    pub fn insert(&mut self, name: &str, data: Vec<u8>) {
        let name = asset_name(name);
        if [
            ".nmb", ".nma", ".dds", ".tga", ".t3d", ".txt", ".fp30", ".vp30", ".fp20", ".vp20",
        ]
        .iter()
        .any(|e| name.ends_with(e))
        {
            self.0.insert(name, data);
        }
    }

    pub fn get(&self, name: &str) -> Result<&[u8], Error> {
        self.0
            .get(&asset_name(name))
            .map(Vec::as_slice)
            .ok_or_else(|| format!("missing {name}").into())
    }

    pub fn text(&self, name: &str) -> Result<String, Error> {
        Ok(String::from_utf8_lossy(self.get(name)?).into_owned())
    }

    pub fn binary(&self, name: &str) -> Result<tree::Node, Error> {
        read_binary(self.get(name)?).map_err(|e| format!("{name}: {e}").into())
    }

    pub fn scene(&self, name: &str) -> Result<tree::Node, Error> {
        // `particles.nma` ends with a corrupt two-token tail after its closed
        // Scene (see ENGINE.md); everything before it is strict.
        if asset_name(name) == "models/particles.nma" {
            let text = self.text(name)?;
            let (node, rest) = tree::read_text_first(&text)?;
            if rest != ["0", "o3"] {
                return Err(format!("{name}: unexpected tail {rest:?}").into());
            }
            return Ok(node);
        }
        let text = self.text(name)?;
        tree::read_text(&text).map_err(|e| format!("{name}: {e}").into())
    }

    /// The scenes, and the textures, shaders, hair and UI that they name.
    pub fn needed(&self) -> Result<Vec<String>, Error> {
        let mut names = BTreeSet::new();
        for file in demo::MODELS {
            let root = if file.ends_with(".nmb") {
                self.binary(file)?
            } else if *file == demo::PARTICLES {
                // `particles.nma` ends with a corrupt two-token tail after its
                // closed Scene; everything before it is strict (see ENGINE.md).
                let text = self.text(file)?;
                let (node, rest) = tree::read_text_first(&text)?;
                if rest != ["0", "o3"] {
                    return Err(format!("{file}: unexpected tail {rest:?}").into());
                }
                node
            } else {
                self.scene(file)?
            };
            names.insert((*file).to_owned());
            for t in root.nodes("textures") {
                if !t.text("filename").is_empty() {
                    names.insert(asset_name(t.text("filename")));
                }
                if t.kind == "CubicTexture" {
                    let faces = CUBE_FACE_FIELDS.map(|field| asset_name(t.text(field)));
                    // Older loose and packed asset sets can use the live probe.
                    if faces.iter().all(|face| self.0.contains_key(face)) {
                        names.extend(faces);
                    }
                }
            }
            for s in root.nodes("shaders") {
                if !s.text("filename").is_empty() {
                    names.insert(asset_name(s.text("filename")));
                }
            }
        }
        for extra in demo::HAIR_FILES.iter().chain(demo::TEXT_FILES.iter()) {
            names.insert((*extra).to_owned());
        }
        for n in &names {
            self.get(n)?;
        }
        Ok(names.into_iter().collect())
    }

    pub fn pack(&self) -> Result<Vec<u8>, Error> {
        let names = self.needed()?;
        let mut out = MAGIC.to_vec();
        out.extend(u32::try_from(names.len())?.to_le_bytes());
        for n in &names {
            out.extend(u32::try_from(n.len())?.to_le_bytes());
            out.extend(n.as_bytes());
            out.extend(u32::try_from(self.get(n)?.len())?.to_le_bytes());
        }
        for n in &names {
            out.extend(self.get(n)?);
        }
        Ok(out)
    }

    pub fn open(data: &[u8]) -> Result<Self, Error> {
        if data.starts_with(b"\xfd7zXZ\0") {
            // Each file straight from the decoder: unpacking the whole pack first and then
            // copying the files out of it held the unpacked size twice, which ran phones out
            // of memory.
            return Self::unpack(lzma_rust2::XzReader::new(data, false));
        }
        // Split web packs are concatenated in order.
        Self::unpack(data)
    }

    fn unpack(mut d: impl Read) -> Result<Self, Error> {
        fn take(d: &mut impl Read, n: usize) -> Result<Vec<u8>, Error> {
            let mut a = Vec::new();
            a.try_reserve_exact(n)?;
            d.take(n as u64).read_to_end(&mut a)?;
            if a.len() < n {
                return Err("pack is cut short".into());
            }
            Ok(a)
        }
        fn int(d: &mut impl Read) -> Result<usize, Error> {
            let b = take(d, 4)?;
            Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
        }
        if take(&mut d, 8)? != MAGIC {
            return Err("unrecognized pack".into());
        }
        let mut table = Vec::new();
        for _ in 0..int(&mut d)? {
            let n = int(&mut d)?;
            let name = String::from_utf8(take(&mut d, n)?)?;
            table.push((name, int(&mut d)?));
        }
        let mut files = Self::default();
        for (name, size) in table {
            let data = take(&mut d, size)?;
            if files.0.insert(name, data).is_some() {
                return Err("duplicate entry in asset pack".into());
            }
        }
        // Reading on to the end also checks the stream's index and checksums.
        if d.read(&mut [0])? != 0 {
            return Err("pack has extra bytes".into());
        }
        Ok(files)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_dir(dir: &std::path::Path) -> Result<Self, Error> {
        let mut files = Self::default();
        for item in std::fs::read_dir(dir)? {
            let item = item?;
            let name = item.file_name().to_string_lossy().to_ascii_lowercase();
            if !item.file_type()?.is_dir()
                || !matches!(
                    name.as_str(),
                    "models" | "textures" | "shaders" | "bin" | "ui" | "audio"
                )
            {
                continue;
            }
            if name == "audio" {
                continue;
            }
            for file in walk(item.path()) {
                let rel = file
                    .strip_prefix(dir)
                    .unwrap_or(&file)
                    .to_string_lossy()
                    .replace('\\', "/");
                files.insert(&rel, std::fs::read(&file)?);
            }
        }
        return Ok(files);

        #[cfg(not(target_arch = "wasm32"))]
        fn walk(dir: std::path::PathBuf) -> Vec<std::path::PathBuf> {
            let mut out = Vec::new();
            let Ok(items) = std::fs::read_dir(&dir) else {
                return out;
            };
            for item in items.flatten() {
                let path = item.path();
                if path.is_dir() {
                    out.extend(walk(path));
                } else if path.is_file() {
                    out.push(path);
                }
            }
            out
        }
    }
}
