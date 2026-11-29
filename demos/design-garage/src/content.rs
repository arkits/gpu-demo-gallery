//! Access to the original Design Garage files: a directory holding the installed program
//! (native) or the packed copy served by the web build.

use std::collections::HashMap;

use crate::Error;

/// Files looked up by their path below the Design Garage folder, case-insensitively (the
/// shipped scene files spell `Uptown.mf` and `Downtown.mf` for `uptown.mf`/`downtown.mf`).
pub trait Files {
    fn read(&self, path: &str) -> Result<Vec<u8>, Error>;
    fn list(&self, dir: &str) -> Vec<String>;
    /// Every file, with its original spelling.
    fn paths(&self) -> Vec<String>;
}

pub fn norm(p: &str) -> String {
    p.replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_ascii_lowercase()
}

#[cfg(not(target_arch = "wasm32"))]
pub struct Dir {
    root: std::path::PathBuf,
    index: HashMap<String, std::path::PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Dir {
    pub fn open(root: &std::path::Path) -> Result<Self, Error> {
        let mut index = HashMap::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d)? {
                let p = e?.path();
                if p.is_dir() {
                    stack.push(p);
                } else if let Ok(rel) = p.strip_prefix(root) {
                    index.insert(norm(&rel.to_string_lossy()), p.clone());
                }
            }
        }
        if !index.contains_key("designgarage.exe") {
            return Err(format!("{} does not hold DesignGarage.exe", root.display()).into());
        }
        Ok(Self {
            root: root.to_path_buf(),
            index,
        })
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Files for Dir {
    fn read(&self, path: &str) -> Result<Vec<u8>, Error> {
        let p = self
            .index
            .get(&norm(path))
            .ok_or_else(|| format!("missing file {path}"))?;
        Ok(std::fs::read(p)?)
    }
    fn list(&self, dir: &str) -> Vec<String> {
        let d = norm(dir);
        let mut v: Vec<String> = self
            .index
            .iter()
            .filter(|(k, _)| {
                k.starts_with(&d) && !k[d.len()..].trim_start_matches('/').contains('/')
            })
            .map(|(_, p)| {
                p.strip_prefix(&self.root)
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default()
            })
            .collect();
        v.sort();
        v
    }
    fn paths(&self) -> Vec<String> {
        self.index
            .values()
            .filter_map(|p| {
                p.strip_prefix(&self.root)
                    .ok()
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
            })
            .collect()
    }
}

/// In-memory files (the web pack).
#[derive(Default)]
pub struct Memory {
    pub files: HashMap<String, (String, Vec<u8>)>,
}

impl Memory {
    pub fn insert(&mut self, path: &str, data: Vec<u8>) {
        self.files.insert(norm(path), (path.to_string(), data));
    }

    /// Pack format: repeated {u32 name length, name, u32 data length, data}.
    pub fn unpack(&mut self, b: &[u8]) -> Result<(), Error> {
        let mut o = 0;
        let u32_at = |o: usize| -> Result<usize, Error> {
            Ok(u32::from_le_bytes(b.get(o..o + 4).ok_or("truncated pack")?.try_into()?) as usize)
        };
        while o < b.len() {
            let n = u32_at(o)?;
            let name =
                String::from_utf8(b.get(o + 4..o + 4 + n).ok_or("truncated pack")?.to_vec())?;
            o += 4 + n;
            let len = u32_at(o)?;
            let data = b.get(o + 4..o + 4 + len).ok_or("truncated pack")?.to_vec();
            o += 4 + len;
            self.insert(&name, data);
        }
        Ok(())
    }

    pub fn pack(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (n, d) in files {
            out.extend((n.len() as u32).to_le_bytes());
            out.extend(n.as_bytes());
            out.extend((d.len() as u32).to_le_bytes());
            out.extend(d);
        }
        out
    }
}

impl Files for Memory {
    fn read(&self, path: &str) -> Result<Vec<u8>, Error> {
        self.files
            .get(&norm(path))
            .map(|(_, d)| d.clone())
            .ok_or_else(|| format!("missing file {path}").into())
    }
    fn list(&self, dir: &str) -> Vec<String> {
        let d = norm(dir);
        let mut v: Vec<String> = self
            .files
            .iter()
            .filter(|(k, _)| {
                k.starts_with(&d) && !k[d.len()..].trim_start_matches('/').contains('/')
            })
            .map(|(_, (n, _))| n.clone())
            .collect();
        v.sort();
        v
    }
    fn paths(&self) -> Vec<String> {
        self.files.values().map(|(n, _)| n.clone()).collect()
    }
}

/// Qt resources compiled into DesignGarage.exe (`:/programs/*.rtfx`, `*.cg`, QML). They are
/// zlib streams; each is recognised by its content.
pub struct Resources {
    pub raygen: String,
    pub uber: String,
    pub phong: String,
    pub metal: String,
    pub glass: String,
    pub carpaint: String,
}

pub fn resources(exe: &[u8]) -> Result<Resources, Error> {
    let mut found: HashMap<&'static str, String> = HashMap::new();
    let mut i = 0;
    while i + 2 < exe.len() {
        if exe[i] == 0x78 && exe[i + 1] == 0x9c {
            if let Ok(out) = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
                &exe[i..(i + 4 << 20).min(exe.len())],
                8 << 20,
            ) {
                if out.len() > 200 {
                    let t = String::from_utf8_lossy(&out).into_owned();
                    let key = if t.contains(".entry _Z25montecarlo_ray_generationv") {
                        Some("raygen")
                    } else if t.contains("carpaint_closest_hit_radiance") {
                        Some("carpaint")
                    } else if t.contains("phong_closest_hit_radiance") {
                        Some("phong")
                    } else if t.contains("refractionIndex") && t.contains(".entry") {
                        Some("glass")
                    } else if t.contains("shininess_u") && t.contains(".entry") {
                        Some("metal")
                    } else if t.contains(".entry _Z22montecarlo_closest_hitv") {
                        Some("uber")
                    } else {
                        None
                    };
                    if let Some(k) = key {
                        found.entry(k).or_insert(t);
                    }
                }
            }
        }
        i += 1;
    }
    let mut take = |k: &str| {
        found
            .remove(k)
            .ok_or_else(|| format!("program {k} not found in DesignGarage.exe"))
    };
    Ok(Resources {
        raygen: take("raygen")?,
        uber: take("uber")?,
        phong: take("phong")?,
        metal: take("metal")?,
        glass: take("glass")?,
        carpaint: take("carpaint")?,
    })
}
