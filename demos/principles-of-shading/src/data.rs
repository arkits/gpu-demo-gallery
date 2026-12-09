//! The demo's own files, from the unpacked folder or a pack. Names are matched
//! without regard to case, as on Windows.
use std::collections::BTreeMap;
use std::io::Read;

use crate::Error;
use crate::model::Model;
use crate::tree::{Node, read_binary, read_text};

/// The models in their order, with the captions' names.
pub const MODELS: [(&str, &str); 3] = [("metal", "shiny"), ("tron", "techy"), ("bump", "bumpy")];
/// What each stage's caption is called.
pub const STAGES: [&str; 6] = ["vert", "wire", "diff", "base", "refl", "all"];
/// Cube map faces: +X, -X, +Y, -Y, +Z, -Z (`logo-cubemap.ifl`).
pub const FACES: [&str; 6] = ["right", "left", "top", "bottom", "front", "back"];

const MAGIC: &[u8; 8] = b"POSPACK1";

#[derive(Default)]
pub struct Files(BTreeMap<String, Vec<u8>>);

impl Files {
    /// Keeps files the demo can use, by their names without directories.
    pub fn insert(&mut self, name: &str, data: Vec<u8>) {
        let name = name
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if [".nmb", ".nma", ".dds"].iter().any(|e| name.ends_with(e)) {
            self.0.insert(name, data);
        }
    }
    pub fn get(&self, name: &str) -> Result<&[u8], Error> {
        let f = self.0.get(&name.to_ascii_lowercase()).map(Vec::as_slice);
        f.ok_or_else(|| format!("missing {name}").into())
    }

    pub fn model(&self, i: usize) -> Result<Model, Error> {
        let name = MODELS[i].0;
        let model = read_binary(self.get(&format!("{name}_logo_dds.nmb"))?)
            .map_err(|e| format!("{name}: {e}"))?;
        let style = |k: usize| -> Result<Node, Error> {
            let file = format!("{name}_logo_dds_{k}.nma");
            let text = String::from_utf8_lossy(self.get(&file)?).into_owned();
            read_text(&text).map_err(|e| format!("{file}: {e}").into())
        };
        Model::new(&model, &[style(0)?, style(1)?, style(2)?])
    }

    /// Everything the demo needs, and nothing else.
    pub fn needed(&self) -> Result<Vec<String>, Error> {
        let mut names = vec!["nvidialogo.dds".to_owned()];
        for (i, (model, caption)) in MODELS.into_iter().enumerate() {
            names.push(format!("{model}_logo_dds.nmb"));
            names.extend((0..3).map(|k| format!("{model}_logo_dds_{k}.nma")));
            names.extend(STAGES.map(|s| format!("{caption}_{s}.dds")));
            let model = self.model(i)?;
            let textures = model.styles.iter().flatten().flat_map(|s| &s.textures);
            names.extend(
                textures
                    .filter(|t| !t.cube)
                    .map(|t| t.file.to_ascii_lowercase()),
            );
        }
        names.extend(FACES.map(|f| format!("sunol_{f}_mipmap.dds")));
        names.sort_unstable();
        names.dedup();
        Ok(names)
    }

    /// Magic, count, then a (name, size) table, then contents.
    pub fn pack(&self) -> Result<Vec<u8>, Error> {
        let names = self.needed()?;
        let mut out = MAGIC.to_vec();
        out.extend((names.len() as u32).to_le_bytes());
        for n in &names {
            out.extend((n.len() as u32).to_le_bytes());
            out.extend(n.as_bytes());
            out.extend((self.get(n)?.len() as u32).to_le_bytes());
        }
        for n in &names {
            out.extend(self.get(n)?);
        }
        Ok(out)
    }

    /// Opens a pack, plain or compressed with xz.
    pub fn open(data: &[u8]) -> Result<Self, Error> {
        if data.starts_with(b"\xfd7zXZ\0") {
            // Each file straight from the decoder: unpacking the whole pack first and then
            // copying the files out of it held the unpacked size twice, which ran phones out
            // of memory.
            return Self::unpack(lzma_rust2::XzReader::new(data, false));
        }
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
            return Err("not a Principles of Shading pack".into());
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
            files.0.insert(name, data);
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
        for sub in ["models", "Textures", "UserInterface"] {
            let sub = dir.join(sub);
            let list = std::fs::read_dir(&sub).map_err(|e| format!("{}: {e}", sub.display()))?;
            for f in list {
                let f = f?;
                files.insert(&f.file_name().to_string_lossy(), std::fs::read(f.path())?);
            }
        }
        Ok(files)
    }
}
