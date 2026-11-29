//! The demo's bundles (`bundle/<hash>`): uncompressed BitSquid archives.
//!
//! Layout: u32 count, count × (type u64, name u64), then per file: type u64,
//! name u64, u32 variant count, variants × (language u32, size u32), and the
//! variants' data in order.

use std::collections::HashMap;
use std::sync::Arc;

use super::reader::Rd;

pub mod kind {
    use crate::res::hash::h64;
    pub fn lua() -> u64 {
        h64("lua")
    }
    pub fn texture() -> u64 {
        h64("texture")
    }
    pub fn unit() -> u64 {
        h64("unit")
    }
    pub fn material() -> u64 {
        h64("material")
    }
    pub fn shader_library() -> u64 {
        h64("shader_library")
    }
    pub fn config() -> u64 {
        h64("config")
    }
    pub fn package() -> u64 {
        h64("package")
    }
    pub fn font() -> u64 {
        h64("font")
    }
    pub fn animation() -> u64 {
        h64("animation")
    }
    pub fn bones() -> u64 {
        h64("bones")
    }
    pub fn state_machine() -> u64 {
        h64("state_machine")
    }
    pub fn particles() -> u64 {
        h64("particles")
    }
    pub fn wav() -> u64 {
        h64("wav")
    }
    pub fn physics_properties() -> u64 {
        h64("physics_properties")
    }
    /// The cinematic camera's animation ("units/cinematic_camera/cinematic_camera_dof").
    pub const CAMERA_ANIMATION: u64 = 0x2a8f_7ca4_2287_a45f;
}

/// One resource: where its bytes are.
#[derive(Clone)]
struct Entry {
    file: usize,
    off: usize,
    len: usize,
}

/// All bundles of the demo, indexed by (type, name).
#[derive(Default)]
pub struct Bundles {
    files: Vec<Arc<Vec<u8>>>,
    index: HashMap<(u64, u64), Entry>,
}

impl Bundles {
    /// Adds one bundle file's bytes. Returns false if it is not a bundle.
    pub fn add(&mut self, data: Vec<u8>) -> bool {
        let file = self.files.len();
        let mut r = Rd::new(&data);
        let n = r.u32() as usize;
        if n == 0 || n * 16 + 4 > data.len() {
            return false;
        }
        r.p += n * 16;
        let mut found = Vec::new();
        for _ in 0..n {
            let t = r.u64();
            let name = r.u64();
            let nv = r.u32() as usize;
            let vs: Vec<(u32, usize)> = (0..nv).map(|_| (r.u32(), r.u32() as usize)).collect();
            for (lang, size) in vs {
                let off = r.p;
                r.p += size;
                if lang == 0 {
                    found.push((
                        (t, name),
                        Entry {
                            file,
                            off,
                            len: size,
                        },
                    ));
                }
            }
            if r.p > data.len() {
                return false;
            }
        }
        self.files.push(Arc::new(data));
        for (k, e) in found {
            self.index.entry(k).or_insert(e);
        }
        true
    }

    pub fn get(&self, kind: u64, name: u64) -> Option<&[u8]> {
        let e = self.index.get(&(kind, name))?;
        Some(&self.files[e.file][e.off..e.off + e.len])
    }

    pub fn get_named(&self, kind: u64, name: &str) -> Option<&[u8]> {
        self.get(kind, super::hash::h64(name))
    }

    pub fn names_of(&self, kind: u64) -> Vec<u64> {
        let mut v: Vec<u64> = self
            .index
            .keys()
            .filter(|k| k.0 == kind)
            .map(|k| k.1)
            .collect();
        v.sort_unstable();
        v
    }

    /// Every (type, name) held.
    pub fn keys(&self) -> Vec<(u64, u64)> {
        let mut v: Vec<(u64, u64)> = self.index.keys().copied().collect();
        v.sort_unstable();
        v
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }
}
