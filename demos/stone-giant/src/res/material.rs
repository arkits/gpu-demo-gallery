//! Material resources, version 4: per material its shader, textures and constants.

use super::reader::Rd;

#[derive(Clone, Debug)]
pub struct Variable {
    /// 0 scalar, 1 vector2, 2 vector3, 3 vector4 ([I]).
    pub kind: u32,
    pub name: u32,
    pub offset: u32,
}

#[derive(Clone, Debug)]
pub struct Material {
    pub name: u32,
    pub shader: u32,
    pub textures: Vec<(u32, String)>,
    pub variables: Vec<Variable>,
    pub values: Vec<u8>,
}

impl Material {
    pub fn floats(&self, name: u32) -> Option<Vec<f32>> {
        let v = self.variables.iter().find(|v| v.name == name)?;
        let n = [1, 2, 3, 4].get(v.kind as usize).copied().unwrap_or(4);
        let o = v.offset as usize;
        let b = self.values.get(o..o + 4 * n)?;
        Some(
            b.chunks_exact(4)
                .map(|c| f32::from_le_bytes(c.try_into().unwrap()))
                .collect(),
        )
    }
}

pub fn parse(d: &[u8]) -> Result<Vec<Material>, String> {
    let mut r = Rd::new(d);
    let v = r.u32();
    if v != 4 {
        return Err(format!("material version {v}"));
    }
    let out = r.list(|r| {
        let name = r.u32();
        let shader = r.u32();
        let textures = r.list(|r| (r.u32(), r.string()));
        let variables = r.list(|r| {
            let kind = r.u32();
            r.u32();
            Variable {
                kind,
                name: r.u32(),
                offset: r.u32(),
            }
        });
        let values = r.blob().to_vec();
        Material {
            name,
            shader,
            textures,
            variables,
            values,
        }
    });
    if !r.done() {
        return Err(format!("material parse ended at {} of {}", r.p, d.len()));
    }
    Ok(out)
}
