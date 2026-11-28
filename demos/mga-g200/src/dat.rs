//! Matrox.dat, the demo's "cLib!317" archive (FUN_00417640, FUN_00417100):
//! a directory obscured with a 1 KiB pad, contents enciphered in 8-byte
//! blocks (a LOKI-style cipher, FUN_00416cb0 with tables FUN_00416920 and
//! keys FUN_00417bf0) and deflated.

use crate::Error;

const PAD_KEY: &[u8] = b"98ru91nb98fH98ufkfQkRAnf09i09kmvVnSjzAc9iu28rir09akdnBCn289ua9f09aRFnf029ur09akQRtanmzlkAvjb983ur9jaopVAkfmlzrWknlRzxc90i3r09uqtARankfnQdf";
const KEY_SALT: [u8; 40] = [
    0x98, 0x7c, 0xc7, 0x4a, 0x17, 0x1d, 0x31, 0x3b, 0xc3, 0x3f, 0x1f, 0xf3, 0xdd, 0xd1, 0xc9, 0x34, 0x24, 0x81, 0xb9, 0x7d,
    0x59, 0xed, 0x0e, 0x37, 0xb1, 0x1f, 0x07, 0x50, 0x90, 0xdc, 0x81, 0x89, 0x5b, 0x39, 0xc2, 0x7e, 0xac, 0xf4, 0xc9, 0xd9,
];
const XOR_ROW: [[u32; 4]; 4] = [[131, 133, 155, 205], [204, 167, 173, 65], [75, 46, 212, 51], [234, 203, 46, 4]];
const POLY_ROW: [[u32; 4]; 4] = [[333, 313, 505, 369], [379, 375, 319, 391], [361, 445, 451, 397], [397, 425, 395, 505]];
const PERM: [u32; 32] = [
    1, 128, 1024, 8192, 524288, 2097152, 16777216, 1073741824, 8, 32, 256, 16384, 65536, 8388608, 67108864, 536870912, 4,
    16, 512, 32768, 131072, 4194304, 134217728, 268435456, 2, 64, 2048, 4096, 262144, 1048576, 33554432, 2147483648,
];
const ORDER: [usize; 8] = [0, 1, 2, 3, 2, 1, 3, 0];

/// FUN_00416a60.
fn gmul(mut a: u32, mut b: u32, p: u32) -> u32 {
    let mut r = 0;
    while b != 0 {
        if b & 1 != 0 {
            r ^= a;
        }
        a <<= 1;
        b >>= 1;
        if 0xff < a {
            a ^= p;
        }
    }
    r
}

/// FUN_00416a10: x^7 in the field of `p`.
fn gexp(x: u32, p: u32) -> u32 {
    if x == 0 {
        return 0;
    }
    let a = gmul(x, x, p);
    let a = gmul(x, a, p);
    let a = gmul(a, a, p);
    gmul(x, a, p)
}

/// FUN_00416a90.
fn perm(mut v: u32) -> u32 {
    let mut r = 0;
    let mut i = 0;
    while v != 0 {
        if v & 1 != 0 {
            r |= PERM[i];
        }
        v >>= 1;
        i += 1;
    }
    r
}

struct Cipher {
    t: [Vec<u32>; 4],
    keys: [[u32; 3]; 8],
}

impl Cipher {
    fn new() -> Cipher {
        // FUN_00416920
        let mut t: [Vec<u32>; 4] = Default::default();
        for (k, tab) in t.iter_mut().enumerate() {
            *tab = (0..1024u32)
                .map(|i| {
                    let row = ((i >> 8) & 2 | (i & 1)) as usize;
                    let col = (i >> 1) & 0xff;
                    perm(gexp(XOR_ROW[k][row] ^ col, POLY_ROW[k][row]) << (24 - 8 * k as u32))
                })
                .collect();
        }
        // FUN_00417bf0 then FUN_00416f40 / FUN_00416e60.
        let mut key = [0x7f, 0x2d, 0x1d, 0x3b, 0x44, 0xc7, 0xfe, 0x86u8];
        for (i, b) in KEY_SALT.iter().enumerate() {
            key[i & 7] ^= b;
        }
        let mut kw = [0u16; 4];
        for i in 0..4 {
            kw[3 - i] = u16::from_be_bytes([key[2 * i], key[2 * i + 1]]);
        }
        let mut keys = [[0u32; 3]; 8];
        for (r, sk) in keys.iter_mut().enumerate() {
            for k in 0..15 {
                for j in 0..4 {
                    let idx = (j + ORDER[r]) & 3;
                    let bit = (kw[idx] & 1) as u32;
                    sk[k % 3] = sk[k % 3] << 1 | bit;
                    kw[idx] = ((!bit as u16) << 15) | kw[idx] >> 1;
                }
            }
        }
        Cipher { t, keys }
    }

    fn f(&self, r: u32, k: &[u32; 3]) -> u32 {
        let a = ((r & 0x3ff00) << 2) | (r & 0x3ff);
        let b = (((r >> 2) & 0xffc000) | (r & 0xff00_3fff)) >> 14 | (r & 3) << 18;
        let m = (a ^ b) & k[2];
        let a = m ^ a ^ k[1];
        let b = m ^ b ^ k[0];
        let t = &self.t;
        t[0][(b >> 10) as usize] | t[2][(a >> 10) as usize] | t[1][(b & 0x3ff) as usize] | t[3][(a & 0x3ff) as usize]
    }

    /// FUN_00416cb0.
    fn block(&self, d: &mut [u8]) {
        let mut l = u32::from_be_bytes([d[0], d[1], d[2], d[3]]);
        let mut r = u32::from_be_bytes([d[4], d[5], d[6], d[7]]);
        let mut i = 7usize;
        for _ in 0..4 {
            l ^= self.f(r, &self.keys[i]);
            r ^= self.f(l, &self.keys[i - 1]);
            i = i.wrapping_sub(2);
        }
        d[..4].copy_from_slice(&r.to_be_bytes());
        d[4..8].copy_from_slice(&l.to_be_bytes());
    }
}

/// FUN_00416750: the 1 KiB pad.
fn pad() -> Vec<u8> {
    let k = PAD_KEY;
    let mut p: Vec<u8> = (0..1024).map(|i| i as u8).collect();
    let mut j = 0usize;
    for round in 0..7u8 {
        for i in 0..1024 {
            p[i] = p[i].wrapping_add(round).wrapping_add(0x11);
            let back = k.len() - j;
            p[i] = k[j].wrapping_mul(p[i]);
            j += 1;
            let at = (i + 0x13d) & 0x3ff;
            p[at] = p[at].wrapping_add(k[back - 1]).wrapping_add(p[i]);
            if k.len() <= j {
                j = 0;
            }
        }
    }
    p
}

/// Every file in the archive, by name.
pub fn unpack(d: &[u8]) -> Result<Vec<(String, Vec<u8>)>, Error> {
    if !d.starts_with(b"cLib!317") {
        return Err("not Matrox.dat".into());
    }
    let pad = pad();
    let xor = |b: &mut [u8]| {
        for (i, c) in b.iter_mut().enumerate() {
            *c ^= pad[i & 0x3ff];
        }
    };
    let c = Cipher::new();
    let mut out = vec![];
    let mut off = 8usize;
    while off + 0x13c <= d.len() {
        let mut e = d[off..off + 0x13c].to_vec();
        xor(&mut e);
        let w = |e: &[u8], i: usize| u32::from_le_bytes(e[i * 4..i * 4 + 4].try_into().expect("word"));
        let mut h = [0u32; 7];
        for (k, v) in h.iter_mut().enumerate() {
            *v = w(&e, k) ^ w(&e, 0x48 + k);
        }
        let [flags, at, size, full, next, ..] = h;
        let name = e[0x1c..0x1c + 0x104].split(|&b| b == 0).next().unwrap_or(&[]);
        let name = String::from_utf8_lossy(name).into_owned();
        let (at, size) = (at as usize, size as usize);
        let mut b = d.get(at..at + size).ok_or("Matrox.dat is cut short")?.to_vec();
        if flags & 1 != 0 {
            for blk in b.chunks_exact_mut(8) {
                c.block(blk);
            }
        }
        xor(&mut b);
        if flags & 2 != 0 {
            b = miniz_oxide::inflate::decompress_to_vec_zlib(&b).map_err(|e| format!("{name}: {e:?}"))?;
        }
        if b.len() != full as usize {
            return Err(format!("{name}: size").into());
        }
        out.push((name, b));
        if (next as usize) <= off {
            break;
        }
        off = next as usize;
    }
    Ok(out)
}
