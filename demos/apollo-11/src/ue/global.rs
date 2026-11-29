//! `Engine/GlobalShaderCache-PCD3D_SM5.bin`: magic 'BMSG', shader count, then
//! per shader: FString type name, absolute end offset, record (bindings,
//! hashes, DXBC). Global shaders have no vertex factory or material.

use super::pkg::{Reader, Result, err};

pub struct GlobalShader {
    pub ty: String,
    pub dxbc: Vec<u8>,
    pub record: Vec<u8>,
}

pub struct GlobalShaders {
    pub shaders: Vec<GlobalShader>,
}

impl GlobalShaders {
    pub fn parse(data: &[u8]) -> Result<GlobalShaders> {
        if &data[..4] != b"BMSG" {
            return err("global shader cache magic");
        }
        let mut r = Reader::new(data, 4);
        let n = r.count()?;
        let mut shaders = Vec::with_capacity(n);
        for _ in 0..n {
            let ty = r.fstr()?;
            let end = r.count()?;
            let rec = &data[r.o..end];
            let Some(at) = rec.windows(4).position(|w| w == b"DXBC") else {
                return err(format!("global shader {ty}: no DXBC"));
            };
            let len = u32::from_le_bytes(rec[at + 24..at + 28].try_into().unwrap()) as usize;
            shaders.push(GlobalShader {
                ty,
                dxbc: rec[at..at + len].to_vec(),
                record: rec.to_vec(),
            });
            r.o = end;
        }
        Ok(GlobalShaders { shaders })
    }

    pub fn get(&self, ty: &str) -> Option<&GlobalShader> {
        self.shaders.iter().find(|s| s.ty == ty)
    }
}
