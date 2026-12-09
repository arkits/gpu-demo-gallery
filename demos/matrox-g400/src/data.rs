//! The demo's own files: an installed folder (with its PDI archive), or a pack. Names are
//! matched without regard to case, as on Windows.
use std::collections::BTreeMap;
use std::io::Read;

use crate::Error;
use crate::demo::{FILES, SOUNDS};
use crate::image::{self, Image};

const MAGIC: &[u8; 8] = b"DEMOPAK1";

#[derive(Default)]
pub struct Files(BTreeMap<String, Vec<u8>>);

impl Files {
    /// Keeps files the demo can use, by their names without directories. Programs are
    /// opened for the pictures and sounds in them.
    pub fn insert(&mut self, name: &str, data: Vec<u8>) {
        let name = name.rsplit(['\\', '/']).next().unwrap_or("");
        let name = name.to_ascii_lowercase();
        if name.ends_with(".pdi") {
            // The demo's archive (D:\Projects\Matrox\Pdi): its files win over the empty
            // placeholders the installer leaves beside it.
            for (name, data) in pdi(&data).unwrap_or_default() {
                self.insert(&name, data);
            }
        } else if data.is_empty() {
        } else if (FILES.is_empty() || FILES.iter().chain(SOUNDS).any(|f| *f == name))
            && !name.ends_with(".dll")
            && !name.ends_with(".exe")
            && !name.ends_with(".cab")
            && !name.ends_with(".ico")
        {
            if name.ends_with(".hrc") && self.0.contains_key(&name) {
                return;
            }
            self.0.insert(name, data);
        }
    }

    pub fn get(&self, name: &str) -> Result<&[u8], Error> {
        let f = self.0.get(&name.to_ascii_lowercase()).map(Vec::as_slice);
        f.ok_or_else(|| format!("missing {name}").into())
    }

    pub fn image(&self, name: &str) -> Result<Image, Error> {
        image::read(name, self.get(name)?)
    }

    /// Fails with the name of what is missing. The demo goes on without sounds.
    pub fn check(&self) -> Result<(), Error> {
        crate::demo::REQUIRED
            .iter()
            .try_for_each(|f| self.get(f).map(|_| ()))
    }

    /// Every file kept, by name.
    pub fn names(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }

    /// Magic, count, then a (name, size) table, then contents.
    pub fn pack(&self) -> Result<Vec<u8>, Error> {
        let names: Vec<&String> = self
            .0
            .keys()
            .filter(|n| !SOUNDS.contains(&n.as_str()))
            .collect();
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

    /// A folder with everything below it, a program, or a pack.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_path(path: &std::path::Path) -> Result<Self, Error> {
        fn walk(files: &mut Files, path: &std::path::Path, depth: usize) -> Result<(), Error> {
            let failed = |e| format!("{}: {e}", path.display());
            if !path.is_dir() {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let lower = name.to_ascii_lowercase();
                let wanted = crate::demo::KINDS.iter().any(|e| lower.ends_with(e))
                    || SOUNDS.contains(&lower.as_str());
                if wanted {
                    files.insert(&name, std::fs::read(path).map_err(failed)?);
                }
                return Ok(());
            }
            if depth > 6 {
                return Ok(());
            }
            for f in std::fs::read_dir(path).map_err(failed)? {
                walk(files, &f?.path(), depth + 1)?;
            }
            Ok(())
        }
        if path.extension().is_some_and(|e| e == "pack" || e == "xz") {
            return Self::open(&std::fs::read(path)?);
        }
        let mut files = Self::default();
        walk(&mut files, path, 0)?;
        files.check()?;
        Ok(files)
    }
}

/// A PDI1 archive (pdi.cpp): a directory of 0x44-byte entries (u16 kind 8 for a file,
/// offset from the data start at +12, size at +16, name at +20), nested archives opened.
fn pdi(d: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    if d.get(..4)? != b"PDI1" {
        return None;
    }
    let (count, dir, start) = (int(d, 8)?, int(d, 16)?, int(d, 20)?);
    let mut out = Vec::new();
    for i in 0..count {
        let e = d.get(dir + i * 0x44..dir + (i + 1) * 0x44)?;
        if u16_at(e, 0)? != 8 {
            continue;
        }
        let (at, size) = (start + int(e, 12)?, int(e, 16)?);
        let name = e[20..60].split(|&b| b == 0).next()?;
        let name = String::from_utf8_lossy(name).to_ascii_lowercase();
        let data = d.get(at..at + size)?.to_vec();
        if name.ends_with(".pdi") {
            out.extend(pdi(&data)?);
        } else {
            out.push((name, data));
        }
    }
    Some(out)
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?))
}

fn int(d: &[u8], o: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?) as usize)
}
