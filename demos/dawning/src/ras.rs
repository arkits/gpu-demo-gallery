//! Dawning.ras, the demo's archive (R_File in e2mfc.dll): a header and two name tables
//! scrambled with a seeded byte cipher, then every file, most packed with LZSS.
use crate::Error;

fn int(d: &[u8], at: usize) -> Result<u32, Error> {
    let b = d.get(at..at + 4).ok_or("archive is cut short")?;
    Ok(u32::from_le_bytes(b.try_into()?))
}

/// R_File::decryptWithSeed.
fn decode(data: &[u8], mut seed: i64) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for (i, &b) in data.iter().enumerate() {
        let shift = (i % 5) as u32;
        seed = seed * 171 - (seed / 177) * 30269;
        let rotated = (b as u32) << shift | (b as u32) >> (8 - shift);
        let x = (rotated ^ (6 * (i as u32 + 3))) as i64 + seed;
        out.push(x as u8);
    }
    out
}

/// R_File::decompress: "RA->", the size, the packed length, then LZSS with a 4 KiB
/// window that starts as spaces.
fn expand(d: &[u8]) -> Result<Vec<u8>, Error> {
    if d.get(..4) != Some(b"RA->") {
        return Err("packed file has no mark".into());
    }
    let size = int(d, 4)? as usize;
    if int(d, 8)? as usize != d.len() - 12 {
        return Err("packed file has the wrong length".into());
    }
    let mut window = [b' '; 4096];
    window[4078..].fill(0);
    let mut cursor = 4078usize;
    let mut out = Vec::with_capacity(size);
    let mut p = 12;
    while p < d.len() {
        let flags = d[p];
        p += 1;
        for bit in 0..8 {
            if p >= d.len() {
                break;
            }
            if flags & (1 << bit) != 0 {
                let b = d[p];
                p += 1;
                out.push(b);
                window[cursor] = b;
                cursor = (cursor + 1) & 4095;
            } else {
                let (lo, hi) = (d[p] as usize, *d.get(p + 1).ok_or("cut short")? as usize);
                p += 2;
                let offset = lo | (hi & 0xf0) << 4;
                for k in 0..(hi & 15) + 3 {
                    let b = window[(offset + k) & 4095];
                    out.push(b);
                    window[cursor] = b;
                    cursor = (cursor + 1) & 4095;
                }
            }
        }
    }
    if out.len() != size {
        return Err("packed file has the wrong size".into());
    }
    Ok(out)
}

fn crc32(d: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in d {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                c >> 1 ^ 0xedb8_8320
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// (name, value fields) records: a zero-terminated name, then `fields` dwords.
fn records(t: &[u8], count: usize, fields: usize) -> Result<Vec<(String, Vec<u32>)>, Error> {
    let mut out = Vec::with_capacity(count);
    let mut p = 0;
    for _ in 0..count {
        let end = p + t[p..]
            .iter()
            .position(|&c| c == 0)
            .ok_or("bad name table")?;
        let name: String = t[p..end].iter().map(|&c| c as char).collect();
        let values = (0..fields)
            .map(|k| int(t, end + 1 + 4 * k))
            .collect::<Result<Vec<_>, _>>()?;
        out.push((name, values));
        p = end + 1 + 4 * fields;
    }
    Ok(out)
}

/// Every file in the archive with its path, lower case, '/' between folders.
pub fn read(d: &[u8]) -> Result<Vec<(String, Vec<u8>)>, Error> {
    if d.get(..4) != Some(b"RAS\0") {
        return Err("not a RAS archive".into());
    }
    let seed = int(d, 4)? as i32 as i64;
    let h = decode(d.get(8..40).ok_or("cut short")?, seed);
    let (nf, nd, fs, ds) = (
        int(&h, 0)?,
        int(&h, 4)?,
        int(&h, 8)? as usize,
        int(&h, 12)? as usize,
    );
    let (fc, dc) = (int(&h, 24)?, int(&h, 28)?);
    let files = decode(d.get(40..40 + fs).ok_or("cut short")?, seed);
    let dirs = decode(d.get(40 + fs..40 + fs + ds).ok_or("cut short")?, seed);
    if f32::from_bits(int(&h, 16)?) != 1.0 || crc32(&files) != fc || crc32(&dirs) != dc {
        return Err("RAS directory is damaged".into());
    }
    let dirs: Vec<String> = records(&dirs, nd as usize, 4)?
        .into_iter()
        .map(|r| r.0)
        .collect();
    let mut p = 40 + fs + ds;
    let mut out = Vec::new();
    for (name, v) in records(&files, nf as usize, 10)? {
        let (size, stored, crc, dir, mode) = (v[0] as usize, v[1] as usize, v[2], v[3], v[5]);
        let block = d.get(p..p + stored).ok_or("archive is cut short")?;
        p += stored;
        if crc32(block) != crc {
            return Err(format!("{name} is damaged").into());
        }
        let content = match mode {
            1 => expand(block)?,
            3 => block.to_vec(),
            _ => return Err(format!("{name}: unknown packing {mode}").into()),
        };
        if content.len() != size {
            return Err(format!("{name} has the wrong size").into());
        }
        let folder = dirs.get(dir as usize).ok_or("bad folder")?;
        let path = format!("{folder}{name}").replace('\\', "/");
        out.push((path.trim_matches('/').to_ascii_lowercase(), content));
    }
    Ok(out)
}
