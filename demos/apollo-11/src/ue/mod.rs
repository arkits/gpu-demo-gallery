//! Readers for the demo's cooked Unreal Engine 4 content.

pub mod global;
pub mod mat;
pub mod mesh;
pub mod pak;
pub mod params_table;
pub mod pkg;
pub mod shrec;
pub mod skel;
pub mod sound;
pub mod tex;

use std::collections::HashMap;
use std::rc::Rc;

pub use pkg::{Package, Props, Result, Value, err};

/// Where package bytes come from: the shipped pak (native) or files fetched
/// one by one (web). Paths are pak paths such as `Lunar/Content/moon/moon.umap`.
pub trait Source {
    fn read(&self, path: &str) -> Option<Vec<u8>>;
    fn exists(&self, path: &str) -> bool {
        self.read(path).is_some()
    }
}

/// `/Game/moon/MoonMtl` -> `Lunar/Content/moon/MoonMtl.uasset`
pub fn package_file(pkg: &str) -> Option<String> {
    let (root, rest) = if let Some(r) = pkg.strip_prefix("/Game/") {
        ("Lunar/Content/", r)
    } else if let Some(r) = pkg.strip_prefix("/Engine/") {
        ("Engine/Content/", r)
    } else {
        return None;
    };
    Some(format!("{root}{rest}.uasset"))
}

pub struct Assets {
    pub source: Box<dyn Source>,
    cache: std::cell::RefCell<HashMap<String, Rc<Package>>>,
}

impl Assets {
    pub fn new(source: Box<dyn Source>) -> Self {
        Assets {
            source,
            cache: Default::default(),
        }
    }

    pub fn file(&self, path: &str) -> Result<Rc<Package>> {
        if let Some(p) = self.cache.borrow().get(path) {
            return Ok(p.clone());
        }
        let Some(data) = self.source.read(path) else {
            return err(format!("missing {path}"));
        };
        let p = Rc::new(Package::parse(path, data)?);
        self.cache.borrow_mut().insert(path.to_string(), p.clone());
        Ok(p)
    }

    /// Package by long name (`/Game/moon/MoonMtl`); maps resolve `.umap`.
    pub fn package(&self, name: &str) -> Result<Rc<Package>> {
        let Some(f) = package_file(name) else {
            return err(format!("package {name}"));
        };
        if self.source.exists(&f) {
            self.file(&f)
        } else {
            self.file(&f.replace(".uasset", ".umap"))
        }
    }

    /// Resolve an object path `/Game/moon/MoonMtl.MoonMtl` to (package, export index).
    pub fn object(&self, path: &str) -> Result<(Rc<Package>, i32)> {
        let (pkg, obj) = path
            .split_once('.')
            .unwrap_or((path, path.rsplit('/').next().unwrap_or(path)));
        let p = self.package(pkg)?;
        let Some(i) = p.exports.iter().position(|e| e.name == obj && e.outer == 0) else {
            return err(format!("{path}: no export {obj}"));
        };
        Ok((p, i as i32 + 1))
    }

    pub fn drop_cache(&self) {
        self.cache.borrow_mut().clear();
    }
}

/// Native source: the pak file opened directly.
#[cfg(not(target_arch = "wasm32"))]
pub struct PakFile {
    file: std::cell::RefCell<std::fs::File>,
    index: HashMap<String, (u64, u64)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PakFile {
    pub fn open(path: &std::path::Path) -> std::io::Result<PakFile> {
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(path)?;
        let len = f.seek(SeekFrom::End(0))?;
        let mut footer = vec![0u8; 44];
        f.seek(SeekFrom::Start(len - 44))?;
        f.read_exact(&mut footer)?;
        let mut read_at = |off: u64, n: usize| -> std::io::Result<Vec<u8>> {
            let mut v = vec![0u8; n];
            f.seek(SeekFrom::Start(off))?;
            f.read_exact(&mut v)?;
            Ok(v)
        };
        let idx =
            pak::Index::parse(&footer, &mut read_at).map_err(|e| std::io::Error::other(e.0))?;
        let index = idx
            .entries
            .into_iter()
            .map(|e| (e.path, (e.offset, e.size)))
            .collect();
        Ok(PakFile {
            file: std::cell::RefCell::new(f),
            index,
        })
    }
    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.index.keys()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Source for PakFile {
    fn exists(&self, path: &str) -> bool {
        self.index.contains_key(path)
    }
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        let &(off, size) = self.index.get(path)?;
        let mut f = self.file.borrow_mut();
        let mut v = vec![0u8; size as usize];
        f.seek(SeekFrom::Start(off)).ok()?;
        f.read_exact(&mut v).ok()?;
        Some(v)
    }
}

/// Files already in memory (the web build fetches them into this). A read
/// hands the bytes over (packages are parsed once and cached), keeping one
/// copy of the content in the browser's memory.
#[derive(Default)]
pub struct MemSource {
    files: std::cell::RefCell<HashMap<String, Vec<u8>>>,
    /// bytes still to arrive per file
    pending: HashMap<String, usize>,
}
impl Source for MemSource {
    fn exists(&self, path: &str) -> bool {
        self.files.borrow().contains_key(path)
    }
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.files.borrow_mut().get_mut(path).map(std::mem::take)
    }
}

/// Web pack part: `"A11P"`, u32 count, then per piece u32 name length, name,
/// u32 file length, u32 offset, u32 piece length, bytes. A large file is split
/// over parts; parts may be added in any order. Made by `examples/pack.rs`.
pub fn write_pack(pieces: &[(&str, usize, usize, &[u8])]) -> Vec<u8> {
    let mut out = b"A11P".to_vec();
    out.extend((pieces.len() as u32).to_le_bytes());
    for (n, total, off, d) in pieces {
        out.extend((n.len() as u32).to_le_bytes());
        out.extend(n.as_bytes());
        for v in [*total, *off, d.len()] {
            out.extend((v as u32).to_le_bytes());
        }
        out.extend(*d);
    }
    out
}

impl MemSource {
    /// Adds a pack part, xz-compressed or not.
    pub fn add_pack(&mut self, part: &[u8]) -> std::result::Result<usize, String> {
        let raw;
        let data = if part.starts_with(b"\xfd7zXZ\0") {
            use std::io::Read;
            let mut v = Vec::new();
            lzma_rust2::XzReader::new(part, false).read_to_end(&mut v).map_err(|e| e.to_string())?;
            raw = v;
            &raw[..]
        } else {
            part
        };
        let bad = || "bad pack part".to_string();
        if data.get(..4) != Some(b"A11P") {
            return Err(bad());
        }
        let u32_at = |o: usize| -> std::result::Result<usize, String> {
            Ok(u32::from_le_bytes(data.get(o..o + 4).ok_or_else(bad)?.try_into().unwrap()) as usize)
        };
        let n = u32_at(4)?;
        let mut o = 8;
        let files = self.files.get_mut();
        for _ in 0..n {
            let nl = u32_at(o)?;
            let name = std::str::from_utf8(data.get(o + 4..o + 4 + nl).ok_or_else(bad)?).map_err(|_| bad())?.to_string();
            o += 4 + nl;
            let (total, off, len) = (u32_at(o)?, u32_at(o + 4)?, u32_at(o + 8)?);
            o += 12;
            let d = data.get(o..o + len).ok_or_else(bad)?;
            o += len;
            let f = files.entry(name.clone()).or_insert_with(|| vec![0; total]);
            f.get_mut(off..off + len).ok_or_else(bad)?.copy_from_slice(d);
            let left = self.pending.entry(name.clone()).or_insert(total);
            *left = left.saturating_sub(len);
            if *left == 0 {
                self.pending.remove(&name);
            }
        }
        Ok(n)
    }
    pub fn len(&self) -> usize {
        self.files.borrow().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Files not yet complete.
    pub fn incomplete(&self) -> Vec<String> {
        self.pending.keys().cloned().collect()
    }
}
