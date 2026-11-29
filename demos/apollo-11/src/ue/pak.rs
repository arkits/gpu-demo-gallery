//! `Lunar-WindowsNoEditor.pak` (pak version 2, every entry stored, none
//! compressed or encrypted). Footer: magic 0x5A6F12E1, version, index
//! offset/size, SHA-1. Index: mount point, entry count, then per entry the
//! path and an FPakEntry (offset, size, uncompressed size, compression, sha1),
//! which is repeated in front of the data.

use super::pkg::{Reader, Result, err};

pub struct Entry {
    pub path: String,
    pub offset: u64,
    pub size: u64,
}

pub struct Index {
    pub entries: Vec<Entry>,
}

/// Bytes in front of each entry's data (its repeated FPakEntry, version 2).
pub const ENTRY_HEADER: u64 = 8 + 8 + 8 + 4 + 20;

impl Index {
    pub fn parse(
        footer: &[u8],
        read_at: &mut dyn FnMut(u64, usize) -> std::io::Result<Vec<u8>>,
    ) -> Result<Index> {
        let mut r = Reader::new(footer, footer.len() - 44);
        let magic = r.u32()?;
        let ver = r.u32()?;
        if magic != 0x5A6F12E1 || ver != 2 {
            return err(format!("pak magic {magic:#x} version {ver}"));
        }
        let off = r.i64()? as u64;
        let size = r.i64()? as usize;
        let idx = read_at(off, size).map_err(|e| super::pkg::Error(e.to_string()))?;
        let mut r = Reader::new(&idx, 0);
        let mount = r.fstr()?;
        let n = r.count()?;
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            let name = r.fstr()?;
            let offset = r.i64()? as u64;
            let size = r.i64()? as u64;
            let _usize = r.i64()?;
            let comp = r.u32()?;
            r.skip(20)?;
            if comp != 0 {
                return err(format!("{name}: compressed pak entry"));
            }
            let path = format!("{mount}{name}").replace("../../../", "");
            entries.push(Entry {
                path,
                offset: offset + ENTRY_HEADER,
                size,
            });
        }
        Ok(Index { entries })
    }
}
