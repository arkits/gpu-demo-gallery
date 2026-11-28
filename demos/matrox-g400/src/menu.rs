//! The menu (menu.cpp, 0x445b80, 0x4460c0): a picture with five buttons and the arrow,
//! in 640x480 coordinates scaled to the screen (0x446d70). Start runs the show; the
//! instructions, credits and rally buttons open a panel that grows from the button.
use crate::d3d::{self, Device, Source, TextureId, Vertex};

/// back, meny1..4, pil, ins, cred2, cred1, rally (DAT_004b9b98..).
pub const PICTURES: [&str; 10] = [
    "meny1.iff",
    "meny2.iff",
    "meny3.iff",
    "meny4.iff",
    "pil.iff",
    "back.iff",
    "ins.iff",
    "cred2.iff",
    "cred1.iff",
    "rally.iff",
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Start (0) or quit (3): chosen at once.
    Choice(u32),
    /// A picture panel (ins, rally).
    Panel(usize),
    /// The scrolling credits.
    Credits,
}

struct Button {
    kind: Kind,
    /// Hit rectangle, then the rectangle it grows to.
    rect: [f32; 4],
    grown: [f32; 4],
    time: f32,
    scroll: f32,
}

pub struct Menu {
    tex: Vec<TextureId>,
    buttons: Vec<Button>,
    active: Option<usize>,
    closing: Option<usize>,
    /// The arrow (0x445a10): x, y, held, clicked this frame, over a button.
    pub cursor: [f32; 2],
    held: bool,
    clicked: bool,
    over: bool,
    dt: f32,
}

impl Menu {
    pub fn new(tex: Vec<TextureId>) -> Self {
        let b = |kind, rect, grown| Button {
            kind,
            rect,
            grown,
            time: 0.0,
            scroll: 0.0,
        };
        let panel = [0.0, 0.0, 448.0, 480.0];
        Self {
            tex,
            buttons: vec![
                b(Kind::Choice(0), [192.0, 96.0, 368.0, 128.0], [0.0; 4]),
                b(Kind::Choice(3), [192.0, 368.0, 448.0, 400.0], [0.0; 4]),
                b(Kind::Panel(6), [192.0, 224.0, 448.0, 256.0], panel),
                b(Kind::Credits, [192.0, 288.0, 448.0, 320.0], panel),
                b(Kind::Panel(9), [456.0, 392.0, 535.0, 471.0], panel),
            ],
            active: None,
            closing: None,
            cursor: [100.0, 100.0],
            held: false,
            clicked: false,
            over: false,
            dt: 0.0,
        }
    }

    pub fn reset(&mut self) {
        self.active = None;
        self.closing = None;
    }

    /// The pointer in 640x480 menu coordinates.
    pub fn pointer(&mut self, x: f32, y: f32, down: bool) {
        self.cursor = [x.clamp(0.0, 640.0), y.clamp(0.0, 480.0)];
        if down && !self.held {
            self.clicked = true;
        }
        self.held = down;
    }

    /// One frame (0x4460c0): returns 0 to start the show, 3 to quit.
    pub fn step(&mut self, dt: f32) -> Option<u32> {
        self.dt = dt;
        let [x, y] = self.cursor;
        let click = std::mem::take(&mut self.clicked);
        let inside = |r: [f32; 4]| x >= r[0] && y >= r[1] && x <= r[2] && y <= r[3];
        let mut chosen = None;
        self.over = false;
        if let Some(i) = self.active {
            let b = &mut self.buttons[i];
            b.time += dt;
            if click && inside(b.grown) {
                b.time = 0.0;
                self.closing = Some(i);
                self.active = None;
            }
        } else if let Some(i) = self.closing {
            let b = &mut self.buttons[i];
            b.time += dt;
            if 1.0 - b.time * 4.0 < 0.0 {
                self.closing = None;
            }
        } else {
            for (i, b) in self.buttons.iter_mut().enumerate() {
                if inside(b.rect) {
                    if click {
                        b.time = 0.0;
                        match b.kind {
                            Kind::Choice(c) => chosen = Some(c),
                            _ => self.active = Some(i),
                        }
                    } else {
                        self.over = true;
                    }
                }
            }
        }
        chosen
    }

    pub fn draw(&mut self, dev: &mut Device, w: f32, h: f32) {
        let dt = self.dt;
        // States of 0x445ee0.
        dev.set_render_state(d3d::SHADEMODE, 2);
        dev.set_render_state(d3d::ZENABLE, 0);
        dev.set_render_state(d3d::ZWRITEENABLE, 1);
        dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
        dev.set_render_state(d3d::ALPHATESTENABLE, 0);
        dev.set_render_state(d3d::SRCBLEND, 5);
        dev.set_render_state(d3d::DESTBLEND, 6);
        dev.set_render_state(d3d::FOGENABLE, 0);
        dev.set_texture_stage_state(0, d3d::COLOROP, d3d::MODULATE);
        dev.set_texture_stage_state(0, d3d::COLORARG1, 2);
        dev.set_texture_stage_state(0, d3d::COLORARG2, 0);
        dev.set_texture_stage_state(0, d3d::ALPHAOP, d3d::MODULATE);
        dev.set_texture_stage_state(0, d3d::ALPHAARG1, 2);
        dev.set_texture_stage_state(0, d3d::ALPHAARG2, 0);
        dev.set_texture_stage_state(0, d3d::MAGFILTER, 2);
        dev.set_texture_stage_state(0, d3d::MINFILTER, 2);
        dev.set_texture_stage_state(0, d3d::MIPFILTER, 1);
        dev.set_texture_stage_state(0, d3d::ADDRESS, 3);
        for s in 1..3 {
            dev.set_texture(s, None);
            dev.set_texture_stage_state(s, d3d::COLOROP, 1);
            dev.set_texture_stage_state(s, d3d::ALPHAOP, 1);
        }
        let t = &self.tex;
        let white = 0xffff_ffff;
        sprite(dev, w, h, [0.0, 0.0, 640.0, 480.0], white, Some(t[5]));
        sprite(dev, w, h, [384.0, 224.0, 640.0, 480.0], white, Some(t[3]));
        sprite(dev, w, h, [192.0, 32.0, 448.0, 160.0], white, Some(t[0]));
        sprite(dev, w, h, [192.0, 160.0, 448.0, 288.0], white, Some(t[1]));
        sprite(dev, w, h, [192.0, 288.0, 448.0, 416.0], white, Some(t[2]));
        let lerp =
            |a: [f32; 4], b: [f32; 4], f: f32| [0, 1, 2, 3].map(|k| a[k] * (1.0 - f) + b[k] * f);
        let alpha = |f: f32| ((f * 255.0) as u32).min(255) << 24 | 0x00ff_ffff;
        if let Some(i) = self.active {
            let b = &mut self.buttons[i];
            let f = (b.time * 4.0).min(1.0);
            dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
            sprite(dev, w, h, lerp(b.rect, b.grown, f), alpha(f), None);
            match b.kind {
                Kind::Panel(p) => sprite(dev, w, h, [0.0, 0.0, 512.0, 512.0], alpha(f), Some(t[p])),
                Kind::Credits => {
                    // Two pictures scrolling up at 20 pixels a second (0x4468d0).
                    if b.time - dt <= 0.0 {
                        b.scroll = -1024.0;
                    }
                    b.scroll += dt * 20.0;
                    if h < b.scroll {
                        b.scroll = -1024.0;
                    }
                    let y = -b.scroll;
                    sprite(dev, w, h, [0.0, y, 512.0, y + 512.0], alpha(f), Some(t[7]));
                    sprite(
                        dev,
                        w,
                        h,
                        [0.0, y + 512.0, 512.0, y + 1024.0],
                        alpha(f),
                        Some(t[8]),
                    );
                }
                Kind::Choice(_) => {}
            }
            dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
        } else if let Some(i) = self.closing {
            let b = &self.buttons[i];
            let f = 1.0 - b.time * 4.0;
            if f >= 0.0 {
                dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
                sprite(
                    dev,
                    w,
                    h,
                    lerp(b.rect, [0.0, 0.0, 512.0, 512.0], f),
                    alpha(f),
                    None,
                );
                dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
            }
        }
        // The arrow (0x445a30), blue over a button.
        dev.set_render_state(d3d::ALPHABLENDENABLE, 1);
        let [x, y] = self.cursor;
        let c = if self.over { 0xff00_00ff } else { white };
        sprite(dev, w, h, [x, y, x + 32.0, y + 32.0], c, Some(t[4]));
        dev.set_render_state(d3d::ALPHABLENDENABLE, 0);
    }
}

/// A picture in 640x480 coordinates (0x446d70).
pub fn sprite(dev: &mut Device, w: f32, h: f32, r: [f32; 4], color: u32, tex: Option<TextureId>) {
    let (sx, sy) = (w * 0.001_562_5, h * 0.002_083_333_4);
    let v = |x: f32, y: f32, u: f32, vv: f32| {
        let mut t = Vertex::screen(x * sx, y * sy, 0.5, 2.0)
            .color(color)
            .specular(0xff7f_ffff);
        t.uv[0] = [u, vv];
        t
    };
    let q = [
        v(r[0], r[1], 0.0, 0.0),
        v(r[2], r[1], 1.0, 0.0),
        v(r[2], r[3], 1.0, 1.0),
        v(r[0], r[3], 0.0, 1.0),
    ];
    dev.set_texture(0, tex);
    dev.draw(
        d3d::TRIANGLELIST,
        0x1c4,
        Source::Data(&q),
        Some(&[0, 1, 2, 0, 2, 3]),
    );
}
