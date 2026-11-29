//! Content packs for the browser: `NVVIEWR1`, a table of (name, size), then the bytes;
//! xz-compressed by `scripts/pack.sh`. Names are lower-case paths below the install root.

use crate::scene::{Fs, MemFs};
use std::io::Read;

const MAGIC: &[u8; 8] = b"NVVIEWR1";

pub fn pack(fs: &dyn Fs, names: &[String]) -> Result<Vec<u8>, String> {
    let mut head = MAGIC.to_vec();
    let mut body = Vec::new();
    head.extend((names.len() as u32).to_le_bytes());
    for n in names {
        let d = fs.read(n).ok_or_else(|| format!("missing {n}"))?;
        head.extend((n.len() as u32).to_le_bytes());
        head.extend(n.as_bytes());
        head.extend((d.len() as u32).to_le_bytes());
        body.extend(d);
    }
    head.extend(body);
    Ok(head)
}

pub fn unpack(data: &[u8]) -> Result<MemFs, String> {
    let raw;
    let mut d: &[u8] = if data.starts_with(b"\xfd7zXZ\0") {
        let mut v = Vec::new();
        lzma_rust2::XzReader::new(data, false)
            .read_to_end(&mut v)
            .map_err(|e| e.to_string())?;
        raw = v;
        &raw
    } else {
        data
    };
    fn take<'a>(d: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
        let (a, b) = d.split_at_checked(n).ok_or("pack is cut short")?;
        *d = b;
        Ok(a)
    }
    fn int(d: &mut &[u8]) -> Result<usize, String> {
        Ok(u32::from_le_bytes(take(d, 4)?.try_into().unwrap()) as usize)
    }
    if take(&mut d, 8)? != MAGIC {
        return Err("unrecognized pack".into());
    }
    let mut table = Vec::new();
    for _ in 0..int(&mut d)? {
        let n = int(&mut d)?;
        let name = String::from_utf8_lossy(take(&mut d, n)?).into_owned();
        table.push((name, int(&mut d)?));
    }
    let mut fs = MemFs::default();
    for (name, size) in table {
        fs.files.insert(name, take(&mut d, size)?.to_vec());
    }
    if !d.is_empty() {
        return Err("pack has extra bytes".into());
    }
    Ok(fs)
}
