//! Binding information stored in an FShader record (material and global).
//!
//! Observed layout of a material shader record:
//!   FMaterialShader members first: Material uniform buffer parameter
//!   (u16 slot, u32 bound), parameter collection buffers (array), then four
//!   arrays of material texture bindings — 2D textures, 2D samplers, cube
//!   textures, cube samplers — each entry `[u32 expression index][u16 slot]
//!   [u16 count]`; shader-specific parameters follow, then the FShader base
//!   part: vertex factory, hashes, type, target and the uniform buffer
//!   parameters as `FString struct name, u16 slot, u32 bound`, then the code.

#[derive(Clone, Debug, Default)]
pub struct Bindings {
    /// (uniform buffer struct name, cbuffer slot)
    pub uniform_buffers: Vec<(String, u32)>,
    /// Material uniform buffer slot, if bound.
    pub material: Option<u32>,
    /// (expression index, texture slot)
    pub textures2d: Vec<(u32, u32)>,
    pub samplers2d: Vec<(u32, u32)>,
    pub cubes: Vec<(u32, u32)>,
    pub cube_samplers: Vec<(u32, u32)>,
    /// FSceneTextureShaderParameters (first part of FDeferredPixelShaderParameters,
    /// right after the material arrays): bound (name, slot)
    pub scene: Vec<(&'static str, u32)>,
}

/// FSceneTextureShaderParameters serialization order.
const SCENE_TEXTURES: [&str; 12] = [
    "SceneColorTexture",
    "SceneColorTextureSampler",
    "SceneAlphaCopyTexture",
    "SceneAlphaCopyTextureSampler",
    "SceneColorSurface",
    "SceneDepthTexture",
    "SceneDepthTextureSampler",
    "SceneDepthSurface",
    "SceneDepthTextureNonMS",
    "CustomDepthTextureNonMS",
    "CustomDepthTexture",
    "CustomDepthTextureSampler",
];

impl Bindings {
    pub fn ub(&self, name: &str) -> Option<u32> {
        self.uniform_buffers
            .iter()
            .find(|u| u.0 == name)
            .map(|u| u.1)
    }
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]]))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
}

/// Uniform buffer parameters: every `FString "F...Uniform..."` followed by
/// u16 slot and u32 bound.
pub fn uniform_buffers(rec: &[u8]) -> Vec<(String, u32)> {
    let mut out: Vec<(String, u32)> = Vec::new();
    let mut i = 4;
    while i + 8 < rec.len() {
        if rec[i] == b'F' {
            if let Some(len) = u32_at(rec, i - 4) {
                let len = len as usize;
                if (10..80).contains(&len) && i + len <= rec.len() && rec[i + len - 1] == 0 {
                    let s = &rec[i..i + len - 1];
                    if s.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                        let name = String::from_utf8_lossy(s).to_string();
                        if name.contains("Uniform") || name.ends_with("Parameters") {
                            let slot = u16_at(rec, i + len).unwrap_or(0) as u32;
                            let bound = u32_at(rec, i + len + 2).unwrap_or(0);
                            if bound == 1 && !out.iter().any(|u| u.0 == name) {
                                out.push((name, slot));
                            }
                            i += len + 6;
                            continue;
                        }
                    }
                }
            }
        }
        i += 1;
    }
    out
}

/// Material shader record: the FMaterialShader members at its start.
pub fn material(rec: &[u8]) -> Option<Bindings> {
    let mut o = 0;
    let slot = u16_at(rec, o)? as u32;
    let bound = u32_at(rec, o + 2)?;
    o += 6;
    let ncoll = u32_at(rec, o)? as usize;
    o += 4 + ncoll * 6;
    let mut arrays: [Vec<(u32, u32)>; 4] = Default::default();
    for a in &mut arrays {
        let n = u32_at(rec, o)? as usize;
        if n > 64 {
            return None;
        }
        o += 4;
        for _ in 0..n {
            let idx = u32_at(rec, o)?;
            let base = u16_at(rec, o + 4)? as u32;
            let num = u16_at(rec, o + 6)?;
            if num > 0 {
                a.push((idx, base));
            }
            o += 8;
        }
    }
    let [textures2d, samplers2d, cubes, cube_samplers] = arrays;
    let scene = SCENE_TEXTURES
        .iter()
        .enumerate()
        .filter_map(|(k, n)| {
            let base = u16_at(rec, o + k * 4)? as u32;
            let num = u16_at(rec, o + k * 4 + 2)?;
            (num > 0).then_some((*n, base))
        })
        .collect();
    Some(Bindings {
        uniform_buffers: uniform_buffers(rec),
        material: if bound != 0 { Some(slot) } else { None },
        textures2d,
        samplers2d,
        cubes,
        cube_samplers,
        scene,
    })
}

/// A decoded shader parameter binding.
#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    /// 'R' resource or 'P' loose constant
    pub kind: char,
    /// resource: slot; constant: byte offset in its cbuffer
    pub slot: u16,
    /// resource: count (0 = unbound); constant: size in bytes (0 = unbound)
    pub size: u16,
    /// constant: cbuffer slot
    pub buffer: u16,
}

impl Param {
    pub fn bound(&self) -> bool {
        self.size > 0
    }
}

pub fn param_list(ty: &str) -> Option<&'static [(char, &'static str)]> {
    super::params_table::PARAMS
        .iter()
        .find(|p| p.0 == ty)
        .map(|p| p.1)
}

/// Decodes a shader type's own parameters starting at `start` in its record.
pub fn params(ty: &str, rec: &[u8], start: usize) -> Option<Vec<Param>> {
    let list = param_list(ty)?;
    let mut o = start;
    let mut out = Vec::with_capacity(list.len());
    for &(kind, name) in list {
        match kind {
            'R' => {
                out.push(Param {
                    name,
                    kind,
                    slot: u16_at(rec, o)?,
                    size: u16_at(rec, o + 2)?,
                    buffer: 0,
                });
                o += 4;
            }
            _ => {
                out.push(Param {
                    name,
                    kind,
                    slot: u16_at(rec, o)?,
                    size: u16_at(rec, o + 2)?,
                    buffer: u16_at(rec, o + 4)?,
                });
                o += 6;
            }
        }
    }
    Some(out)
}

pub fn find<'a>(params: &'a [Param], name: &str) -> Option<&'a Param> {
    params.iter().find(|p| p.name == name && p.bound())
}
