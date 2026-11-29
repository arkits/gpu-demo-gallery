//! USoundWave cooked audio: after the properties, u32 bCooked, then the
//! compressed format container (count, then FName format + bulk data each);
//! the PC cook holds one "OGG" entry, an Ogg Vorbis stream.

use super::pkg::{Package, Result, err};

pub fn ogg(pkg: &Package, exp: i32) -> Result<Vec<u8>> {
    if pkg.class_name(pkg.export(exp)) != "SoundWave" {
        return err(format!("{}: not a sound wave", pkg.path));
    }
    let (_, mut r) = pkg.read_props(exp)?;
    r.u32()?; // bCooked
    let n = r.count()?;
    for _ in 0..n {
        let format = pkg.fname(&mut r)?;
        let data = pkg.bulk(&mut r)?;
        if format == "OGG" {
            return Ok(data.to_vec());
        }
    }
    err(format!("{}: no OGG data", pkg.path))
}
