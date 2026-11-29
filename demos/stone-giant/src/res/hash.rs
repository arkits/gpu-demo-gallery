//! BitSquid's resource and string hashes: MurmurHash64A with seed 0. The engine's
//! 32-bit ids (`IdString32`) are the top half of the 64-bit hash.

const M: u64 = 0xc6a4_a793_5bd1_e995;

pub fn murmur64(data: &[u8]) -> u64 {
    let n = data.len();
    let mut h = (n as u64).wrapping_mul(M);
    let mut chunks = data.chunks_exact(8);
    for c in &mut chunks {
        let mut k = u64::from_le_bytes(c.try_into().unwrap());
        k = k.wrapping_mul(M);
        k ^= k >> 47;
        k = k.wrapping_mul(M);
        h ^= k;
        h = h.wrapping_mul(M);
    }
    let rest = chunks.remainder();
    if !rest.is_empty() {
        for (i, b) in rest.iter().enumerate().rev() {
            h ^= (*b as u64) << (8 * i);
        }
        h = h.wrapping_mul(M);
    }
    h ^= h >> 47;
    h = h.wrapping_mul(M);
    h ^= h >> 47;
    h
}

pub fn h64(s: &str) -> u64 {
    murmur64(s.as_bytes())
}

pub fn h32(s: &str) -> u32 {
    (murmur64(s.as_bytes()) >> 32) as u32
}

#[cfg(test)]
mod tests {
    #[test]
    fn known() {
        assert_eq!(super::h64("lua"), 0xa14e_8dfa_2cd1_17e2);
        assert_eq!(super::h32("world_view_proj"), 0xa17a_e7b4);
    }
}
