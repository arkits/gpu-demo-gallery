//! The opening (`0x4010e0`, `0x4013e0`, `0x402b80`): a wall of bricks kept as heights,
//! drawn embossed under a light that circles the screen, on which a pen writes the demo's
//! name and rubs it out again. It stays until Space or Escape.
use glam::Vec4;
use wgpu::BlendFactor as B;

use crate::Error;
use crate::data::Files;
use crate::demo::{EMBOSS, PLAIN, TEXTURED};
use crate::gl::{Gl, Gpu, Sampling, State, Surface, TextureId, Vertex};
use crate::image::Image;

/// The wall's four pictures, a quarter each: left and right of the lower half, then of
/// the upper half.
pub const PICTURES: [&str; 4] = ["intro0.dat", "intro1.dat", "intro2.dat", "intro3.dat"];
/// The Glide test library's console font, 128 by 64 of alpha (`0x4158f0`).
pub const FONT: (&str, usize, usize) = ("font.part", 0x4158f0, 128 * 64);
/// The function that sets the pen's points (`0x403390`), as its bytes.
pub const PEN: (&str, usize, usize) = ("pen.part", 0x403390, 0x810);

const SIDE: usize = 512;
/// The screen the program opens, and the one the pen's points were set down on.
const SCREEN: (f32, f32) = (640.0, 480.0);
const SET_DOWN_ON: (f32, f32) = (800.0, 600.0);
/// Where the points are kept, and how many.
const POINTS_AT: u32 = 0x41a550;
const POINTS: usize = 100;
/// The font's letters, 14 to a row of cells 9 by 12 (`0x408450`).
const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.,;:*-+/_()<>|[]{}! ";
const MESSAGE: &str = "PRESS THE SPACE KEY TO CONTINUE...";
/// Lines at each edge that fade to black.
const EDGE: f32 = 40.0;
const ONCE: Sampling = Sampling {
    clamp: [true; 2],
    mips: false,
    linear: true,
    anisotropy: 1,
};

pub struct Opening {
    /// The wall's heights, the bottom row first, and as they were before the pen.
    heights: Vec<u8>,
    untouched: Vec<u8>,
    quarters: [TextureId; 4],
    changed: [bool; 4],
    glow: TextureId,
    font: TextureId,
    /// The pen's way: cubic curves, four points each, on the screen.
    points: Vec<[f32; 2]>,
    /// How far along it the pen is, 40 a curve (`0x41a53c`).
    along: f32,
    /// Odd: the pen takes back what it wrote (`0x41a534`).
    turn: u8,
    seconds: f64,
}

/// The points out of the function that sets them: `mov dword ptr [address], value`,
/// 200 times.
fn points(code: &[u8]) -> Option<Vec<[f32; 2]>> {
    let mut found = vec![None; POINTS * 2];
    for w in code.windows(10).filter(|w| w[..2] == [0xc7, 0x05]) {
        let address = u32::from_le_bytes(w[2..6].try_into().ok()?);
        let slot = address.checked_sub(POINTS_AT).filter(|o| o % 4 == 0);
        if let Some(f) = slot.and_then(|o| found.get_mut(o as usize / 4)) {
            *f = Some(f32::from_le_bytes(w[6..10].try_into().ok()?));
        }
    }
    let found: Vec<f32> = found.into_iter().collect::<Option<_>>()?;
    // Set down on 800 by 600, brought to the screen (the end of `0x403390`).
    let on_screen = |p: &[f32]| {
        [
            p[0] * SCREEN.0 / SET_DOWN_ON.0,
            p[1] * SCREEN.1 / SET_DOWN_ON.1,
        ]
    };
    Some(found.chunks_exact(2).map(on_screen).collect())
}

/// The picture of one quarter of the wall, its top row first.
fn quarter(heights: &[u8], i: usize) -> Image {
    let (left, bottom) = ((i & 1) * 256, (i >> 1) * 256);
    let mut rgba = Vec::with_capacity(256 * 256 * 4);
    for row in (0..256).rev() {
        let at = (bottom + row) * SIDE + left;
        for &h in &heights[at..at + 256] {
            rgba.extend([h, h, h, 255]);
        }
    }
    Image {
        width: 256,
        height: 256,
        rgba,
    }
}

/// Brightest in the middle, falling evenly to nothing 128 away (`0x403ba0`).
fn glow() -> Image {
    let mut rgba = Vec::with_capacity(256 * 256 * 4);
    for y in 0..256i32 {
        for x in 0..256i32 {
            let d2 = (x - 128) * (x - 128) + (y - 128) * (y - 128);
            let i = match d2 < 0x4001 {
                true => 255 - ((d2 as f32 * 6.103_515_6e-5).sqrt() * 255.0) as i32,
                false => 0,
            };
            rgba.extend([i as u8, i as u8, i as u8, 255]);
        }
    }
    Image {
        width: 256,
        height: 256,
        rgba,
    }
}

impl Opening {
    /// None if the program's parts are not as expected: the demo then starts at once,
    /// as the original does when its opening fails.
    pub fn new(gpu: &Gpu, gl: &mut Gl, files: &Files) -> Result<Option<Self>, Error> {
        let Some(points) = points(files.get(PEN.0)?) else {
            return Ok(None);
        };
        // A picture's red is its height (`0x4076e0`, alpha and intensity); its first row
        // is the bottom one.
        let mut heights = vec![0; SIDE * SIDE];
        for (i, name) in PICTURES.iter().enumerate() {
            let image = files.image(name)?;
            if (image.width, image.height) != (256, 256) {
                return Ok(None);
            }
            let (left, bottom) = ((i & 1) * 256, (i >> 1) * 256);
            for row in 0..256 {
                for x in 0..256 {
                    heights[(bottom + row) * SIDE + left + x] = image.rgba[(row * 256 + x) * 4];
                }
            }
        }
        let alpha = files.get(FONT.0)?;
        let font = Image {
            width: 128,
            height: 64,
            rgba: alpha.iter().flat_map(|&a| [a; 4]).collect(),
        };
        Ok(Some(Self {
            quarters: std::array::from_fn(|i| gl.texture(gpu, &quarter(&heights, i), ONCE)),
            changed: [false; 4],
            glow: gl.texture(gpu, &glow(), ONCE),
            font: gl.texture(gpu, &font, ONCE),
            untouched: heights.clone(),
            heights,
            points,
            along: 0.0,
            turn: 0,
            seconds: 0.0,
        }))
    }

    pub fn pass(&mut self, seconds: f64) {
        self.seconds += seconds;
    }

    /// A frame of the pen (`0x402b80`): five pixels on along its way, and a round dent
    /// 8 wide pressed into the wall there, or the wall put back as it was.
    pub fn step(&mut self) {
        let curves = self.points.len() / 4;
        let (whole, each) = (curves as f32 * 40.0, 40.0);
        let curve = ((self.along / each) as usize).min(curves - 1);
        let u = (self.along - curve as f32 * each) / each;
        let p = &self.points[curve * 4..curve * 4 + 4];
        let v = 1.0 - u;
        let place = [v * v * v, 3.0 * u * v * v, 3.0 * u * u * v, u * u * u];
        let pace = [
            -3.0 * v * v,
            9.0 * u * u - 12.0 * u + 3.0,
            6.0 * u - 9.0 * u * u,
            3.0 * u * u,
        ];
        let sum = |w: &[f32; 4], c: usize| (0..4).map(|k| w[k] * p[k][c]).sum::<f32>();
        let speed = sum(&pace, 0).hypot(sum(&pace, 1));
        self.along += 200.0 / speed;
        // The wall is 512 each way whatever the screen is, its rows from the bottom.
        let x = (sum(&place, 0) * SIDE as f32 / SCREEN.0) as i32;
        let y = ((SCREEN.1 - sum(&place, 1)) * SIDE as f32 / SCREEN.1) as i32;
        let within = |v: i32| v.clamp(0, SIDE as i32 - 1);
        for py in within(y - 8)..within(y + 8) {
            for px in within(x - 8)..within(x + 8) {
                let d2 = (px - x) * (px - x) + (py - y) * (py - y);
                if d2 >= 64 {
                    continue;
                }
                let at = py as usize * SIDE + px as usize;
                self.heights[at] = match self.turn & 1 {
                    // 50 deep in the middle, nothing at the rim.
                    0 => (i32::from(self.heights[at]) - ((d2 * -0xc7ce) >> 16) - 50).clamp(0, 255)
                        as u8,
                    _ => self.untouched[at],
                };
                self.changed[(py as usize >> 8) * 2 + (px as usize >> 8)] = true;
            }
        }
        if self.along >= whole || !self.along.is_finite() {
            self.along = 0.0;
            self.turn = (self.turn + 1) & 3;
        }
    }

    pub fn draw(&mut self, gpu: &Gpu, gl: &mut Gl) {
        for i in 0..4 {
            if std::mem::take(&mut self.changed[i]) {
                gl.replace(gpu, self.quarters[i], &quarter(&self.heights, i));
            }
        }
        gl.begin([0.0, 0.0, 0.0, 1.0]);
        // Fractions of the screen from its top left.
        let at = |x: f32, y: f32, color: [f32; 4]| {
            Vertex::new(Vec4::new(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0), color)
        };
        // The program's clock in 64ths of a second: a degree of the light's round each,
        // and a step of the colour, which goes from cyan to yellow and back.
        let ticks = (self.seconds * 1000.0) as u64 >> 6;
        let (sin, cos) = (ticks as f32).to_radians().sin_cos();
        let c = (ticks & 0xff) as f32 / 255.0;
        let tint = match ticks & 0x100 {
            0 => [c, 1.0, 1.0 - c, 0.0],
            _ => [1.0 - c, 1.0, c, 0.0],
        };
        // Each quarter less itself two texels toward the light, about a middle gray.
        let toward = (2.0 * cos / 256.0, 2.0 * sin / 256.0);
        for (i, &picture) in self.quarters.iter().enumerate() {
            let (x, y) = ((i & 1) as f32 * 0.5, (1 - (i >> 1)) as f32 * 0.5);
            let corner = |u: f32, v: f32| {
                at(x + u * 0.5, y + v * 0.5, tint)
                    .uv(0, u + toward.0, v + toward.1)
                    .uv(1, u, v)
            };
            let corners = [
                corner(0.0, 0.0),
                corner(1.0, 0.0),
                corner(1.0, 1.0),
                corner(0.0, 1.0),
            ];
            let lit = Surface::textures(&[picture, picture]).param(0, [1.0, 0.0, 0.0, 0.0]);
            gl.quad(State::new(EMBOSS), &lit, corners);
        }
        // Forty lines at each edge darken to black: left, right, top, bottom.
        let (black, white) = ([0.0, 0.0, 0.0, 1.0], [1.0; 4]);
        let (w, h) = (EDGE / SCREEN.0, EDGE / SCREEN.1);
        let darken = State::new(PLAIN).blend(B::Dst, B::Zero);
        let none = Surface::textures(&[]);
        for (from, to) in [(0.0, w), (1.0, 1.0 - w)] {
            let corners = [
                at(from, 0.0, black),
                at(to, 0.0, white),
                at(to, 1.0, white),
                at(from, 1.0, black),
            ];
            gl.quad(darken, &none, corners);
        }
        for (from, to) in [(0.0, h), (1.0, 1.0 - h)] {
            let corners = [
                at(0.0, from, black),
                at(1.0, from, black),
                at(1.0, to, white),
                at(0.0, to, white),
            ];
            gl.quad(darken, &none, corners);
        }
        // The light: half the screen's height from the middle, a quarter of its width
        // each way, brightening what is under it.
        let (x, y) = (0.5 + cos * 0.5 * SCREEN.1 / SCREEN.0, 0.5 + sin * 0.5);
        let (w, h) = (0.25, 0.25 * SCREEN.0 / SCREEN.1);
        let corner = |u: f32, v: f32| {
            at(x + (u - 0.5) * 2.0 * w, y + (v - 0.5) * 2.0 * h, white).uv(0, u, v)
        };
        let corners = [
            corner(0.0, 0.0),
            corner(1.0, 0.0),
            corner(1.0, 1.0),
            corner(0.0, 1.0),
        ];
        let brighten = State::new(TEXTURED).blend(B::Dst, B::One);
        gl.quad(brighten, &Surface::textures(&[self.glow]), corners);
        // The console (`0x408450`, `0x4087c0`): one row of 40 letters from a tenth to
        // half of the width, near the bottom, in dark blue.
        let ink = [0.0, 0.0, 127.0 / 255.0, 1.0];
        let write = State::new(TEXTURED).blend(B::SrcAlpha, B::OneMinusSrcAlpha);
        let letters = Surface::textures(&[self.font]);
        let (wide, top, bottom) = (0.4 / 40.0, 0.94, 0.98);
        for (k, letter) in MESSAGE.chars().enumerate() {
            let Some(cell) = LETTERS.find(letter).filter(|_| letter != ' ') else {
                continue;
            };
            let (u, v) = (
                (cell % 14) as f32 * 18.0 / 256.0,
                (cell / 14) as f32 * 24.0 / 128.0,
            );
            let (u1, v1) = (u + 18.0 / 256.0, v + 24.0 / 128.0);
            let x = 0.1 + k as f32 * wide;
            let corners = [
                at(x, top, ink).uv(0, u, v),
                at(x + wide, top, ink).uv(0, u1, v),
                at(x + wide, bottom, ink).uv(0, u1, v1),
                at(x, bottom, ink).uv(0, u, v1),
            ];
            gl.quad(write, &letters, corners);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_come_out_of_the_code_that_sets_them() {
        let mut code = vec![0x90; 3];
        for i in 0..POINTS as u32 * 2 {
            code.extend([0xc7, 0x05]);
            code.extend((POINTS_AT + i * 4).to_le_bytes());
            code.extend((i as f32 * 10.0).to_le_bytes());
        }
        let p = points(&code).unwrap();
        assert_eq!(p.len(), POINTS);
        assert_eq!(p[1], [20.0 * 0.8, 30.0 * 0.8]);
        code.truncate(code.len() - 10);
        assert!(points(&code).is_none());
    }

    #[test]
    fn the_glow_fades_from_the_middle() {
        let g = glow();
        let at = |x: usize, y: usize| g.rgba[(y * 256 + x) * 4];
        assert_eq!(at(128, 128), 255);
        assert_eq!(at(0, 0), 0);
        assert!(at(128, 64) > 120 && at(128, 64) < 135);
    }
}
