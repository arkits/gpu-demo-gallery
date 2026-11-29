//! A `font` resource (assets/gui/arial): f32 size, line height, base, atlas
//! width and height, u32 glyph count, then per glyph u32 code and f32 x, y, w,
//! h (atlas pixels from the top left), x offset, y offset (from the line's
//! top) and advance.

use super::reader::Rd;

#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub rect: [f32; 4],
    pub offset: [f32; 2],
    pub advance: f32,
}

#[derive(Clone, Debug)]
pub struct Font {
    pub size: f32,
    pub base: f32,
    pub atlas: [f32; 2],
    pub glyphs: std::collections::HashMap<u32, Glyph>,
}

pub fn parse(d: &[u8]) -> Option<Font> {
    let mut r = Rd::new(d);
    let size = r.f32();
    let _line = r.f32();
    let base = r.f32();
    let atlas = [r.f32(), r.f32()];
    let n = r.u32() as usize;
    if n > d.len() / 32 {
        return None;
    }
    let glyphs = (0..n)
        .map(|_| {
            let code = r.u32();
            let rect = [r.f32(), r.f32(), r.f32(), r.f32()];
            let offset = [r.f32(), r.f32()];
            (
                code,
                Glyph {
                    rect,
                    offset,
                    advance: r.f32(),
                },
            )
        })
        .collect();
    (!r.bad).then_some(Font {
        size,
        base,
        atlas,
        glyphs,
    })
}
