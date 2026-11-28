//! The music as Dawning.ras keeps it: Microsoft ADPCM in a WAV file.

/// Microsoft ADPCM blocks of `align` bytes, the standard seven coefficient pairs.
pub fn ms_adpcm(d: &[u8], channels: usize, align: usize) -> Option<Vec<f32>> {
    const C1: [i32; 7] = [256, 512, 0, 192, 240, 460, 392];
    const C2: [i32; 7] = [0, -256, 0, 64, 0, -208, -232];
    const ADAPT: [i32; 16] = [
        230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
    ];
    if !(1..=2).contains(&channels) || align < 7 * channels {
        return None;
    }
    let mut out = Vec::new();
    for block in d.chunks(align) {
        if block.len() < 7 * channels {
            break;
        }
        let i16_at = |o: usize| i16::from_le_bytes([block[o], block[o + 1]]) as i32;
        let mut pred = [0usize; 2];
        let mut delta = [0i32; 2];
        let mut s1 = [0i32; 2];
        let mut s2 = [0i32; 2];
        for c in 0..channels {
            pred[c] = (block[c] as usize).min(6);
            delta[c] = i16_at(channels + 2 * c);
            s1[c] = i16_at(3 * channels + 2 * c);
            s2[c] = i16_at(5 * channels + 2 * c);
        }
        for c in 0..channels {
            out.push(s2[c] as f32 / 32768.0);
        }
        for c in 0..channels {
            out.push(s1[c] as f32 / 32768.0);
        }
        let mut c = 0;
        for &b in &block[7 * channels..] {
            for nib in [b >> 4, b & 15] {
                let signed = if nib >= 8 {
                    nib as i32 - 16
                } else {
                    nib as i32
                };
                let p = (s1[c] * C1[pred[c]] + s2[c] * C2[pred[c]]) / 256 + signed * delta[c];
                let p = p.clamp(-32768, 32767);
                s2[c] = s1[c];
                s1[c] = p;
                delta[c] = (ADAPT[nib as usize] * delta[c] / 256).max(16);
                out.push(p as f32 / 32768.0);
                c = (c + 1) % channels;
            }
        }
    }
    Some(out)
}

/// An ADPCM WAV as 16-bit PCM WAV, for players that only take PCM; others as they are.
pub fn pcm_wav(d: &[u8]) -> Vec<u8> {
    let int =
        |o: usize| -> Option<u32> { Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?)) };
    let convert = || -> Option<Vec<u8>> {
        let (mut at, mut fmt) = (12usize, None);
        loop {
            let (name, size) = (d.get(at..at + 4)?, int(at + 4)? as usize);
            let body = at + 8;
            match name {
                b"fmt " => fmt = Some(body),
                b"data" => {
                    let f = fmt?;
                    let (kind, rate, align) = (int(f)?, int(f + 4)?, int(f + 12)? & 0xffff);
                    if kind & 0xffff != 2 {
                        return None;
                    }
                    let channels = (kind >> 16) as usize;
                    let end = body.checked_add(size)?.min(d.len());
                    let s = ms_adpcm(&d[body..end], channels, align as usize)?;
                    let bytes = (s.len() * 2) as u32;
                    let mut o = Vec::with_capacity(44 + s.len() * 2);
                    o.extend(b"RIFF");
                    o.extend((36 + bytes).to_le_bytes());
                    o.extend(b"WAVEfmt ");
                    o.extend(16u32.to_le_bytes());
                    o.extend(1u16.to_le_bytes());
                    o.extend((channels as u16).to_le_bytes());
                    o.extend(rate.to_le_bytes());
                    o.extend((rate * channels as u32 * 2).to_le_bytes());
                    o.extend((channels as u16 * 2).to_le_bytes());
                    o.extend(16u16.to_le_bytes());
                    o.extend(b"data");
                    o.extend(bytes.to_le_bytes());
                    for v in s {
                        o.extend(((v * 32768.0).clamp(-32768.0, 32767.0) as i16).to_le_bytes());
                    }
                    return Some(o);
                }
                _ => {}
            }
            at = body.checked_add(size)? + size % 2;
        }
    };
    convert().unwrap_or_else(|| d.to_vec())
}
