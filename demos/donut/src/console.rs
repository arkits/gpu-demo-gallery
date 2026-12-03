//! The Glide test library's text console as the program uses it (`0x408450` sets it up,
//! `0x408780` clears it, `0x4085f0` prints, `0x4087c0` draws): a grid of letters over a
//! part of the screen, printed in capitals from a font of 9 by 12 kept in the program.
use glam::Vec4;
use wgpu::BlendFactor as B;

use crate::demo::TEXTURED;
use crate::gl::{Gl, State, Surface, TextureId, Vertex};

/// The font, 128 by 64 of alpha (`0x4158f0`).
pub const FONT: (&str, usize, usize) = ("font.part", 0x4158f0, 128 * 64);
/// The letters of the font, 14 to a row of cells 9 by 12. A character that is not
/// among them takes the first cell, as an unset entry of the program's table does.
const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.,;:*-+/_()<>|[]{}! ";

pub struct Console {
    /// The part of the screen it covers, as fractions from the top left: left, top,
    /// right, bottom.
    area: [f32; 4],
    columns: usize,
    rows: usize,
    cells: Vec<u8>,
    at: (usize, usize),
}

impl Console {
    pub fn new(area: [f32; 4], columns: usize, rows: usize) -> Self {
        Self {
            area,
            columns,
            rows,
            cells: vec![b' '; columns * rows],
            at: (0, 0),
        }
    }

    pub fn clear(&mut self) {
        self.cells.fill(b' ');
        self.at = (0, 0);
    }

    /// Writes on from where the last print stopped; a full last row scrolls up.
    pub fn print(&mut self, text: &str) {
        for c in text.bytes().map(|c| c.to_ascii_uppercase()) {
            match c {
                b'\n' => self.at = (self.at.0 + 1, 0),
                b'\r' => self.at.1 = 0,
                _ => {
                    if self.at.1 >= self.columns {
                        self.at = (self.at.0 + 1, 0);
                    }
                }
            }
            if self.at.0 >= self.rows {
                self.cells.copy_within(self.columns.., 0);
                let last = (self.rows - 1) * self.columns;
                self.cells[last..].fill(b' ');
                self.at.0 = self.rows - 1;
            }
            if c != b'\n' && c != b'\r' {
                self.cells[self.at.0 * self.columns + self.at.1] = c;
                self.at.1 += 1;
            }
        }
    }

    /// The letters in `ink`, blended by the font's alpha.
    pub fn draw(&self, gl: &mut Gl, font: TextureId, ink: [f32; 4]) {
        let [left, top, right, bottom] = self.area;
        let (wide, high) = (
            (right - left) / self.columns as f32,
            (bottom - top) / self.rows as f32,
        );
        let at =
            |x: f32, y: f32| Vertex::new(Vec4::new(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0), ink);
        let write = State::new(TEXTURED).blend(B::SrcAlpha, B::OneMinusSrcAlpha);
        let letters = Surface::textures(&[font]);
        for (i, &c) in self.cells.iter().enumerate() {
            if c == b' ' {
                continue;
            }
            let cell = LETTERS.find(c as char).unwrap_or(0);
            let (u, v) = (
                (cell % 14) as f32 * 18.0 / 256.0,
                (cell / 14) as f32 * 24.0 / 128.0,
            );
            let (u1, v1) = (u + 18.0 / 256.0, v + 24.0 / 128.0);
            let (x, y) = (
                left + (i % self.columns) as f32 * wide,
                top + (i / self.columns) as f32 * high,
            );
            let corners = [
                at(x, y).uv(0, u, v),
                at(x + wide, y).uv(0, u1, v),
                at(x + wide, y + high).uv(0, u1, v1),
                at(x, y + high).uv(0, u, v1),
            ];
            gl.quad(write, &letters, corners);
        }
    }
}

/// A colour as the program gives it, 0xAABBGGRR.
pub fn ink(abgr: u32) -> [f32; 4] {
    [0, 8, 16, 24].map(|s| ((abgr >> s) & 0xff) as f32 / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_in_capitals_and_scrolls() {
        let mut c = Console::new([0.0, 0.0, 1.0, 1.0], 4, 2);
        c.print("ab\ncdefg");
        assert_eq!(&c.cells, b"CDEFG   ");
        c.clear();
        c.print("\n\n\nx");
        assert_eq!(&c.cells, b"    X   ");
        assert_eq!(ink(0xff00007f), [127.0 / 255.0, 0.0, 0.0, 1.0]);
    }
}
