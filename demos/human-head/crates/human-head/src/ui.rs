//! The menus of `menu.nma` as NVDemoView draws them: every widget is placed from a window
//! corner (`0x4404f0`: upper_left, lower_left, upper_right, lower_right; y runs down), in
//! window pixels when `unitsInPixels` (divided by the window's size), with a size of 0
//! meaning its picture's size (`0x4405a0`). A widget is a quad from (2x − 1, 1 − 2y) down to
//! (2(x + w) − 1, 1 − 2(y + h)) (`0x441750`), drawn with the built-in `_scr_tex` and
//! `_tex_mod_color` (buttons in their on or off colour, sliders in their colour) or `_texture`
//! (icons), alpha blended, last in the window pass.
//!
//! A slider's knob is as tall as its bar and as wide as the knob picture's aspect makes it;
//! a click or drag sets value = clamp((x − left − knob/2) / (bar − knob), 0, 1) (`0x440a50`).
//! Sliders range 0–1 (NVSlider's +0x124/+0x128).
use nv_scene::Node;

use crate::render::{Prepared, ProgramMap, Renderer};
use crate::scene::Scene;

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Static,
    DropDown {
        open: bool,
        auto_close: bool,
        image: Option<String>,
        open_pos: [f32; 2],
        open_size: [f32; 2],
    },
    OnOff {
        on: bool,
        on_color: [f32; 4],
        off_color: [f32; 4],
        image: Option<String>,
        callback: String,
    },
    Slider {
        value: f32,
        color: [f32; 4],
        bar: Option<String>,
        knob: Option<String>,
        callback: String,
    },
    Icon {
        image: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Widget {
    pub name: String,
    pub kind: Kind,
    pub visible: bool,
    pub corner: u32,
    pub pixels: bool,
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub children: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Button {
        callback: String,
        name: String,
        on: bool,
    },
    Slider {
        callback: String,
        value: f32,
    },
}

pub struct Ui {
    pub widgets: Vec<Widget>,
    pub roots: Vec<usize>,
    /// Window size in the menus' pixels.
    pub px: (f32, f32),
    dragging: Option<usize>,
    /// Picture sizes by texture name.
    sizes: std::collections::HashMap<String, (u32, u32)>,
}

fn v(n: &Node, f: &str, k: usize, d: f32) -> f32 {
    n.vector(f).and_then(|v| v.get(k).copied()).unwrap_or(d)
}

fn color(n: &Node, f: &str, d: [f32; 4]) -> [f32; 4] {
    match n.vector(f) {
        Some(c) => [
            c.first().copied().unwrap_or(d[0]),
            c.get(1).copied().unwrap_or(d[1]),
            c.get(2).copied().unwrap_or(d[2]),
            c.get(3).copied().unwrap_or(1.0),
        ],
        None => d,
    }
}

fn corner(n: &Node) -> u32 {
    match n.word("corner") {
        Some("lower_left") => 1,
        Some("upper_right") => 2,
        Some("lower_right") => 3,
        _ => 0,
    }
}

impl Ui {
    pub fn new(menu: &Node, _scene: &Scene) -> Result<Ui, crate::Error> {
        let mut ui = Ui {
            widgets: vec![],
            roots: vec![],
            px: (1920.0, 1200.0),
            dragging: None,
            sizes: Default::default(),
        };
        fn add(ui: &mut Ui, n: &Node) -> Result<usize, crate::Error> {
            let s = |f: &str| n.str(f).map(str::to_owned);
            let kind = match n.kind {
                "StaticMenu" => Kind::Static,
                "DropDownMenu" => Kind::DropDown {
                    open: v(n, "initiallyOpen", 0, 0.0) != 0.0,
                    auto_close: v(n, "autoClose", 0, 0.0) != 0.0,
                    image: s("buttonImage"),
                    open_pos: [v(n, "openPosition", 0, 0.0), v(n, "openPosition", 1, 0.0)],
                    open_size: [v(n, "openSize", 0, 0.0), v(n, "openSize", 1, 0.0)],
                },
                "OnOffButton" => Kind::OnOff {
                    on: v(n, "initial", 0, 0.0) != 0.0,
                    on_color: color(n, "onColor", [1.0; 4]),
                    off_color: color(n, "offColor", [1.0; 4]),
                    image: s("buttonImage"),
                    callback: s("callback").unwrap_or_default(),
                },
                "Slider" => Kind::Slider {
                    value: v(n, "value", 0, 0.0),
                    color: color(n, "sliderColor", [1.0; 4]),
                    bar: s("slider"),
                    knob: s("knob"),
                    callback: s("callback").unwrap_or_default(),
                },
                "Icon" => Kind::Icon { image: s("image") },
                k => return Err(format!("menu item {k} not supported").into()),
            };
            let at = ui.widgets.len();
            ui.widgets.push(Widget {
                name: n.name.clone(),
                kind,
                visible: true,
                corner: corner(n),
                pixels: v(n, "unitsInPixels", 0, 0.0) != 0.0,
                pos: [v(n, "position", 0, 0.0), v(n, "position", 1, 0.0)],
                size: [v(n, "size", 0, 0.0), v(n, "size", 1, 0.0)],
                children: vec![],
            });
            let kids = n
                .many("menuItems")
                .iter()
                .map(|c| add(ui, c))
                .collect::<Result<Vec<_>, _>>()?;
            ui.widgets[at].children = kids;
            Ok(at)
        }
        for m in menu.many("menus") {
            let r = add(&mut ui, m)?;
            ui.roots.push(r);
        }
        // 0x40e520: the help box starts hidden.
        ui.set_visible("box_help", false);
        Ok(ui)
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.widgets.iter().position(|w| w.name == name)
    }

    pub fn set_visible(&mut self, name: &str, on: bool) {
        if let Some(i) = self.find(name) {
            self.widgets[i].visible = on;
        }
    }

    pub fn set_on(&mut self, name: &str, on: bool) {
        if let Some(i) = self.find(name)
            && let Kind::OnOff { on: o, .. } = &mut self.widgets[i].kind
        {
            *o = on;
        }
    }

    pub fn is_visible(&self, name: &str) -> bool {
        self.find(name).is_some_and(|i| self.widgets[i].visible)
    }

    fn pic(&self, name: &Option<String>) -> (f32, f32) {
        name.as_ref()
            .and_then(|n| self.sizes.get(n))
            .map_or((0.0, 0.0), |&(w, h)| (w as f32, h as f32))
    }

    /// (x, y, w, h) in window fractions from the top left (`0x4404f0`, `0x4405a0`).
    fn rect(
        &self,
        corner: u32,
        pixels: bool,
        pos: [f32; 2],
        size: [f32; 2],
        pic: (f32, f32),
    ) -> [f32; 4] {
        let (ox, oy) = match corner {
            1 => (0.0, 1.0),
            2 => (1.0, 0.0),
            3 => (1.0, 1.0),
            _ => (0.0, 0.0),
        };
        let (x, y) = if pixels {
            (ox + pos[0] / self.px.0, oy + pos[1] / self.px.1)
        } else {
            (ox + pos[0], oy + pos[1])
        };
        let (w, h) = if size[0] == 0.0 {
            (pic.0 / self.px.0, pic.1 / self.px.1)
        } else if pixels {
            (size[0] / self.px.0, size[1] / self.px.1)
        } else {
            (size[0], size[1])
        };
        [x, y, w, h]
    }

    fn widget_rect(&self, i: usize) -> [f32; 4] {
        let w = &self.widgets[i];
        let pic = match &w.kind {
            Kind::OnOff { image, .. } | Kind::Icon { image } => self.pic(image),
            Kind::Slider { bar, .. } => self.pic(bar),
            _ => (0.0, 0.0),
        };
        self.rect(w.corner, w.pixels, w.pos, w.size, pic)
    }

    fn button_rect(&self, i: usize) -> Option<[f32; 4]> {
        let w = &self.widgets[i];
        if let Kind::DropDown {
            image,
            open_pos,
            open_size,
            ..
        } = &w.kind
        {
            Some(self.rect(w.corner, w.pixels, *open_pos, *open_size, self.pic(image)))
        } else {
            None
        }
    }

    /// Visible widgets in drawing order (depth first; a drop-down's items when it is open).
    fn order(&self) -> Vec<usize> {
        fn go(ui: &Ui, i: usize, out: &mut Vec<usize>) {
            let w = &ui.widgets[i];
            if !w.visible {
                return;
            }
            out.push(i);
            let open = match w.kind {
                Kind::DropDown { open, .. } => open,
                _ => true,
            };
            if open {
                for &c in &w.children {
                    go(ui, c, out);
                }
            }
        }
        let mut out = Vec::new();
        for &r in &self.roots {
            go(self, r, &mut out);
        }
        out
    }

    fn hit(r: [f32; 4], x: f32, y: f32) -> bool {
        x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3]
    }

    fn slider_value(&self, i: usize, x: f32) -> f32 {
        let r = self.widget_rect(i);
        let Kind::Slider { knob, .. } = &self.widgets[i].kind else {
            return 0.0;
        };
        let (kw, kh) = self.pic(knob);
        let knob_w = if kh > 0.0 { kw / kh * r[3] } else { 0.0 };
        (((x - r[0]) - knob_w * 0.5) / (r[2] - knob_w)).clamp(0.0, 1.0)
    }

    /// A left press at window fractions (x, y): whether a menu took it, and what it did.
    pub fn press(&mut self, x: f32, y: f32) -> (bool, Vec<Event>) {
        let order = self.order();
        let mut events = Vec::new();
        for &i in order.iter().rev() {
            if let Some(b) = self.button_rect(i)
                && Self::hit(b, x, y)
            {
                if let Kind::DropDown { open, .. } = &mut self.widgets[i].kind {
                    *open = !*open;
                }
                return (true, events);
            }
            let r = self.widget_rect(i);
            if !Self::hit(r, x, y) {
                continue;
            }
            match self.widgets[i].kind.clone() {
                Kind::OnOff { on, callback, .. } => {
                    let on = !on;
                    if let Kind::OnOff { on: o, .. } = &mut self.widgets[i].kind {
                        *o = on;
                    }
                    events.push(Event::Button {
                        callback,
                        name: self.widgets[i].name.clone(),
                        on,
                    });
                }
                Kind::Slider { callback, .. } => {
                    let v = self.slider_value(i, x);
                    if let Kind::Slider { value, .. } = &mut self.widgets[i].kind {
                        *value = v;
                    }
                    self.dragging = Some(i);
                    events.push(Event::Slider { callback, value: v });
                }
                Kind::Icon { .. } | Kind::Static | Kind::DropDown { .. } => continue,
            }
            // Drop-downs that close when one of their items is used.
            for p in 0..self.widgets.len() {
                if self.widgets[p].children.contains(&i)
                    && let Kind::DropDown {
                        open,
                        auto_close: true,
                        ..
                    } = &mut self.widgets[p].kind
                    && self.dragging.is_none()
                {
                    *open = false;
                }
            }
            return (true, events);
        }
        (false, events)
    }

    pub fn drag(&mut self, x: f32) -> Vec<Event> {
        let Some(i) = self.dragging else {
            return vec![];
        };
        let v = self.slider_value(i, x);
        if let Kind::Slider {
            value, callback, ..
        } = &mut self.widgets[i].kind
        {
            *value = v;
            return vec![Event::Slider {
                callback: callback.clone(),
                value: v,
            }];
        }
        vec![]
    }

    pub fn dragging(&self) -> bool {
        self.dragging.is_some()
    }

    pub fn release(&mut self) {
        if let Some(i) = self.dragging.take() {
            for p in 0..self.widgets.len() {
                if self.widgets[p].children.contains(&i)
                    && let Kind::DropDown {
                        open,
                        auto_close: true,
                        ..
                    } = &mut self.widgets[p].kind
                {
                    *open = false;
                }
            }
        }
    }

    /// The menus' draws for the end of the window pass.
    pub fn prepare(
        &mut self,
        r: &mut Renderer,
        scene: &Scene,
        progs: &ProgramMap,
    ) -> Result<Vec<Prepared>, crate::Error> {
        if self.sizes.is_empty() {
            for (i, t) in scene.textures.iter().enumerate() {
                if let Some(tex) = &r.textures[i] {
                    self.sizes.insert(t.name.clone(), tex.size);
                }
            }
        }
        let vs = *progs.get("_scr_tex").ok_or("no _scr_tex")?;
        let fs_color = *progs.get("_tex_mod_color").ok_or("no _tex_mod_color")?;
        let fs_tex = *progs.get("_texture").ok_or("no _texture")?;
        let mut out = Vec::new();
        let mut quad = |r: &mut Renderer,
                        rect: [f32; 4],
                        tex: &Option<String>,
                        color: Option<[f32; 4]>|
         -> Result<(), crate::Error> {
            let Some(t) = tex.as_ref().and_then(|t| scene.texture(t)) else {
                return Ok(());
            };
            let (x0, x1) = (2.0 * rect[0] - 1.0, 2.0 * (rect[0] + rect[2]) - 1.0);
            let (y0, y1) = (1.0 - 2.0 * (rect[1] + rect[3]), 1.0 - 2.0 * rect[1]);
            let fs = if color.is_some() { fs_color } else { fs_tex };
            out.push(r.quad(vs, fs, [x0, y0, x1, y1], t, color)?);
            Ok(())
        };
        for i in self.order() {
            let w = self.widgets[i].clone();
            if let Some(b) = self.button_rect(i)
                && let Kind::DropDown { image, open, .. } = &w.kind
            {
                // [I] The drop-down's own button: white when open, 0.7 grey when closed, as in
                // the 2003 viewers.
                let c = if *open {
                    [1.0; 4]
                } else {
                    [0.7, 0.7, 0.7, 1.0]
                };
                quad(r, b, image, Some(c))?;
            }
            let rect = self.widget_rect(i);
            match &w.kind {
                Kind::OnOff {
                    on,
                    on_color,
                    off_color,
                    image,
                    ..
                } => quad(
                    r,
                    rect,
                    image,
                    Some(if *on { *on_color } else { *off_color }),
                )?,
                Kind::Slider {
                    value,
                    color,
                    bar,
                    knob,
                    ..
                } => {
                    quad(r, rect, bar, Some(*color))?;
                    let (kw, kh) = self.pic(knob);
                    let knob_w = if kh > 0.0 { kw / kh * rect[3] } else { 0.0 };
                    quad(
                        r,
                        [
                            rect[0] + value * (rect[2] - knob_w),
                            rect[1],
                            knob_w,
                            rect[3],
                        ],
                        knob,
                        Some(*color),
                    )?;
                }
                Kind::Icon { image } => quad(r, rect, image, None)?,
                _ => {}
            }
        }
        Ok(out)
    }
}
