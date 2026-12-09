//! The demo's files: Matrox.dat itself, its contents in a folder, or a pack
//! of them.
//! Names are matched without regard to case, as on Windows.
use std::collections::BTreeMap;
use std::io::Read;

use crate::Error;
use crate::image::Image;

const MAGIC: &[u8; 8] = b"DEMOPAK1";

/// Files the demo cannot run without.
pub const REQUIRED: &[&str] = &["landnea.3ds", "skynet.3ds", "seabed.jpg", "globe.3ds", "heaven.3ds", "space.jpg"];
/// Kept out of packs: the browser fetches it as audio.
pub const SOUNDS: &[&str] = &["matrox.wav"];

#[derive(Default, Clone)]
pub struct Files(BTreeMap<String, Vec<u8>>);

impl Files {
    /// Keeps a file; Matrox.dat is opened and its contents kept instead.
    pub fn insert(&mut self, name: &str, data: Vec<u8>) {
        let name = name.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
        if name == "matrox.dat"
            && let Ok(list) = crate::dat::unpack(&data)
        {
            for (n, d) in list {
                self.insert(&n, d);
            }
            return;
        }
        self.0.insert(name, data);
    }

    /// `matrox.dat/name` or `name`.
    pub fn get(&self, name: &str) -> Result<&[u8], Error> {
        let n = name.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
        self.0.get(&n).map(Vec::as_slice).ok_or_else(|| format!("missing {name}").into())
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_ok()
    }

    pub fn image(&self, name: &str) -> Result<Image, Error> {
        Image::jpeg(self.get(name)?).map_err(|e| format!("{name}: {e}").into())
    }

    pub fn check(&self) -> Result<(), Error> {
        REQUIRED.iter().try_for_each(|f| self.get(f).map(|_| ()))
    }

    pub fn names(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }

    /// Magic, count, then a (name, size) table, then contents.
    pub fn pack(&self) -> Result<Vec<u8>, Error> {
        let names: Vec<&String> = self.0.keys().filter(|n| !SOUNDS.contains(&n.as_str())).collect();
        let mut out = MAGIC.to_vec();
        out.extend((names.len() as u32).to_le_bytes());
        for n in &names {
            out.extend((n.len() as u32).to_le_bytes());
            out.extend(n.as_bytes());
            out.extend((self.0[*n].len() as u32).to_le_bytes());
        }
        for n in &names {
            out.extend(&self.0[*n]);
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

    /// A folder of the extracted files, or a pack.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_path(path: &std::path::Path) -> Result<Self, Error> {
        if path.extension().is_some_and(|e| e == "pack" || e == "xz") {
            return Self::open(&std::fs::read(path)?);
        }
        fn walk(files: &mut Files, path: &std::path::Path, depth: usize) -> Result<(), Error> {
            for f in std::fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))? {
                let p = f?.path();
                if p.is_dir() && depth < 3 {
                    walk(files, &p, depth + 1)?;
                } else if p.is_file() {
                    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let lower = name.to_ascii_lowercase();
                    let wanted = [".3ds", ".jpg", ".wav", ".dat"].iter().any(|e| lower.ends_with(e));
                    if wanted {
                        files.insert(&name, std::fs::read(&p)?);
                    }
                }
            }
            Ok(())
        }
        let mut files = Self::default();
        walk(&mut files, path, 0)?;
        files.check()?;
        Ok(files)
    }
}
