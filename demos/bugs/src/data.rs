//! Read the extracted assets or the same files in a losslessly compressed pack.
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use crate::{Error, demo, model::Model, tree::read_binary};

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
        if [".nmb", ".dds", ".tga", ".ifl", ".png", ".vxp"]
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

    pub(crate) fn text(&self, name: &str) -> Result<String, Error> {
        Ok(String::from_utf8_lossy(self.get(name)?).into_owned())
    }

    pub(crate) fn resolve(&self, name: &str) -> Result<String, Error> {
        if self.get(name).is_ok() {
            return Ok(name.to_owned());
        }
        if let Some((stem, ext)) = name.rsplit_once('.') {
            for alternate in ["dds", "tga"] {
                if alternate != ext {
                    let candidate = format!("{stem}.{alternate}");
                    if self.get(&candidate).is_ok() {
                        return Ok(candidate);
                    }
                }
            }
        }
        Err(format!("missing {name}").into())
    }

    /// Reads the scenes of the demo. Later ones can use what the first has.
    pub fn models(&self) -> Result<Vec<Model>, Error> {
        let mut out: Vec<Model> = Vec::new();
        for name in demo::MODELS {
            let model = self.model(name, out.first())?;
            out.push(model);
        }
        Ok(out)
    }

    fn model(&self, name: &str, shared: Option<&Model>) -> Result<Model, Error> {
        let load = || -> Result<Model, Error> {
            let root = read_binary(self.get(&format!("models/{name}"))?)?;
            Model::new(&root, self, shared)
        };
        load().map_err(|e| format!("{name}: {e}").into())
    }

    /// The IFL cube files are in +X, -X, +Y, -Y, +Z, -Z order.
    pub fn faces(&self, name: &str) -> Result<[String; 6], Error> {
        let paths: Vec<_> = std::str::from_utf8(self.get(name)?)?
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(asset_name)
            .map(|p| self.resolve(&p))
            .collect::<Result<_, _>>()?;
        paths
            .try_into()
            .map_err(|_| format!("{name}: expected six cube faces").into())
    }

    pub fn needed(&self) -> Result<Vec<String>, Error> {
        let mut names: BTreeSet<String> = self
            .0
            .keys()
            .filter(|name| name.starts_with("textures/") || name.starts_with("programs/"))
            .cloned()
            .collect();
        names.insert("userinterface/nvidialogo.dds".to_owned());
        for button in crate::show::MENU {
            names.extend([button.texture(false), button.texture(true)]);
        }
        for file in demo::MODELS.iter().chain(demo::CLIPS) {
            let name = format!("models/{file}");
            read_binary(self.get(&name)?).map_err(|e| format!("{name}: {e}"))?;
            names.insert(name);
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
                || !(name == "models"
                    || name == "programs"
                    || name == "userinterface"
                    || name.starts_with("textures"))
            {
                continue;
            }
            for file in std::fs::read_dir(item.path())? {
                let file = file?;
                if file.file_type()?.is_file() {
                    files.insert(
                        &format!("{name}/{}", file.file_name().to_string_lossy()),
                        std::fs::read(file.path())?,
                    );
                }
            }
        }
        Ok(files)
    }
}
