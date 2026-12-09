//! The demo's own files: an unpacked folder or a pack. Files are keyed by their
//! lowercase path below the demo folder (the one holding `bin`, `models`,
//! `textures`), with `/` separators, as Windows would find them.
use std::collections::BTreeMap;
use std::io::Read;

use crate::Error;
use crate::files::FILES;

const MAGIC: &[u8; 8] = b"DEMOPAK3";

#[derive(Default)]
pub struct Files(BTreeMap<String, Vec<u8>>);

/// Presets live in `presets/`, any name ending in `.roc`.
pub fn wanted(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    FILES.contains(&p.as_str()) || (p.starts_with("presets/") && p.ends_with(".roc"))
}

impl Files {
    pub fn insert(&mut self, path: &str, data: Vec<u8>) {
        let p = path.replace('\\', "/").to_ascii_lowercase();
        if wanted(&p) {
            self.0.insert(p, data);
        }
    }

    pub fn get(&self, path: &str) -> Result<&[u8], Error> {
        let p = path.replace('\\', "/").to_ascii_lowercase();
        let f = self.0.get(&p).map(Vec::as_slice);
        f.ok_or_else(|| format!("missing {path}").into())
    }

    pub fn has(&self, path: &str) -> bool {
        self.get(path).is_ok()
    }

    /// Paths of the presets, sorted as `FindFirstFile` lists them on NTFS
    /// (names compared upper-cased).
    pub fn presets(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .0
            .keys()
            .filter(|k| k.starts_with("presets/") && k.ends_with(".roc"))
            .cloned()
            .collect();
        v.sort_by_key(|k| k.to_ascii_uppercase());
        v
    }

    /// Fails with the name of what is missing. Sounds are optional.
    pub fn check(&self) -> Result<(), Error> {
        let need = FILES.iter().filter(|f| !f.starts_with("audio/"));
        need.clone().try_for_each(|f| self.get(f).map(|_| ()))
    }

    pub fn names(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }

    pub fn pack_some(&self, names: &[String]) -> Result<Vec<u8>, Error> {
        let mut out = MAGIC.to_vec();
        out.extend((names.len() as u32).to_le_bytes());
        for n in names {
            out.extend((n.len() as u32).to_le_bytes());
            out.extend(n.as_bytes());
            out.extend((self.get(n)?.len() as u32).to_le_bytes());
        }
        for n in names {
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

    /// Adds every file of another pack. Packs are split for the web.
    pub fn extend(&mut self, data: &[u8]) -> Result<(), Error> {
        for (name, data) in Self::open(data)?.0 {
            self.0.insert(name, data);
        }
        Ok(())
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
            return Err("not a pack of this demo".into());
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

    /// The demo folder (found by `models/sceneBS.nma` up to three levels down), or a pack.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_path(path: &std::path::Path) -> Result<Self, Error> {
        use std::path::{Path, PathBuf};
        fn root(p: &Path, depth: usize) -> Option<PathBuf> {
            let has = |d: &Path| {
                let models = std::fs::read_dir(d.join("models")).ok()?;
                let found = models.flatten().any(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("scenebs.nma")
                });
                found.then_some(())
            };
            if has(p).is_some() {
                return Some(p.to_path_buf());
            }
            if depth == 0 {
                return None;
            }
            let mut dirs: Vec<_> = std::fs::read_dir(p)
                .ok()?
                .flatten()
                .map(|e| e.path())
                .collect();
            dirs.sort();
            dirs.iter()
                .filter(|d| d.is_dir())
                .find_map(|d| root(d, depth - 1))
        }
        fn walk(files: &mut Files, base: &Path, path: &Path, depth: usize) -> Result<(), Error> {
            let failed = |e| format!("{}: {e}", path.display());
            if !path.is_dir() {
                let rel = path
                    .strip_prefix(base)?
                    .to_string_lossy()
                    .replace('\\', "/");
                if wanted(&rel) {
                    files.insert(&rel, std::fs::read(path).map_err(failed)?);
                }
                return Ok(());
            }
            if depth > 4 {
                return Ok(());
            }
            for f in std::fs::read_dir(path).map_err(failed)? {
                walk(files, base, &f?.path(), depth + 1)?;
            }
            Ok(())
        }
        if path.extension().is_some_and(|e| e == "pack" || e == "xz") {
            return Self::open(&std::fs::read(path)?);
        }
        let base =
            root(path, 3).ok_or_else(|| format!("{}: no models/sceneBS.nma", path.display()))?;
        let mut files = Self::default();
        walk(&mut files, &base, &base, 0)?;
        files.check()?;
        Ok(files)
    }
}
