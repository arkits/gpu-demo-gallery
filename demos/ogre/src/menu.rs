//! The scene's own menu (`rootMenu` in `boss_scene_nv31.nmb`): drop-down
//! buttons, radio groups, on/off buttons, two icons and the slider panel.
//! Positions and sizes are fractions of the window from its bottom left, as
//! the scene files them; the program's callbacks are `display`,
//! `navigation`, `controls`, `SetBumpScale` and `SetSpecular`.
use glam::Vec2;

use crate::Error;
use crate::tree::Node;

/// One textured rectangle to draw, tinted.
#[derive(Clone, Debug, PartialEq)]
pub struct Quad {
    pub low: Vec2,
    pub high: Vec2,
    pub texture: String,
    pub tint: [f32; 3],
}

#[derive(Clone, Debug)]
struct Rect {
    at: Vec2,
    size: Vec2,
}

impl Rect {
    fn holds(&self, p: Vec2) -> bool {
        p.cmpge(self.at).all() && p.cmple(self.at + self.size).all()
    }
}

#[derive(Clone, Debug)]
struct Button {
    name: String,
    rect: Rect,
    image: String,
    on: bool,
    on_tint: [f32; 3],
    off_tint: [f32; 3],
}

#[derive(Clone, Debug)]
struct Radio {
    callback: String,
    /// The group's top left; items stack down from it.
    at: Vec2,
    item: Vec2,
    images: Vec<String>,
    picked: usize,
    on_tint: [f32; 3],
    off_tint: [f32; 3],
}

#[derive(Clone, Debug)]
enum Item {
    Button(Button),
    Radio(Radio),
}

#[derive(Clone, Debug)]
struct DropDown {
    rect: Rect,
    image: String,
    open: bool,
    items: Vec<Item>,
}

#[derive(Clone, Debug)]
struct Slider {
    rect: Rect,
    track: String,
    knob: String,
    value: f32,
}

/// What a press or drag did.
pub enum Hit {
    None,
    /// A button or radio item: its action and whether it is now on.
    Action(String, bool),
    /// A slider moved: which, and its value from 0 to 1.
    Slider(usize, f32),
}

#[derive(Clone, Debug, Default)]
pub struct Menu {
    drops: Vec<DropDown>,
    icons: Vec<(Rect, String)>,
    sliders: Vec<Slider>,
    sliders_shown: bool,
    dragging: Option<usize>,
}

fn pair(n: &Node, field: &str) -> Vec2 {
    match n.floats(field) {
        [x, y, ..] => Vec2::new(*x, *y),
        _ => Vec2::ZERO,
    }
}

fn tint(n: &Node, field: &str) -> [f32; 3] {
    match n.floats(field) {
        [r, g, b, ..] => [*r, *g, *b],
        _ => [1.0; 3],
    }
}

/// What each radio item does, by callback and place.
const RADIOS: &[(&str, &[&str])] = &[
    ("display", &["shaded", "wireframe", "points"]),
    ("navigation", &["camera", "light"]),
];

impl Menu {
    /// Reads the first scene's first menu.
    pub fn read(root: &Node) -> Result<Self, Error> {
        let Some(menu) = root.nodes("menus").first() else {
            return Ok(Self::default());
        };
        let mut m = Self::default();
        for item in menu.nodes("menuItems") {
            match item.kind {
                "DropDownMenu" => {
                    let mut items = Vec::new();
                    for i in item.nodes("menuItems") {
                        match i.kind {
                            "OnOffButton" => items.push(Item::Button(Button {
                                name: i.name.trim_end_matches("_button").to_owned(),
                                rect: Rect {
                                    at: pair(i, "position"),
                                    size: pair(i, "size"),
                                },
                                image: i.text("buttonImage").to_owned(),
                                on: i.bool("initial", false),
                                on_tint: tint(i, "onColor"),
                                off_tint: tint(i, "offColor"),
                            })),
                            "OnOffRadioGroup" => {
                                let images = i.texts("radioList").to_vec();
                                let size = pair(i, "size");
                                let n = images.len().max(1) as f32;
                                items.push(Item::Radio(Radio {
                                    callback: i.text("callback").to_owned(),
                                    at: pair(i, "position"),
                                    item: Vec2::new(size.x, size.y / n),
                                    images,
                                    picked: i.int("initial") as usize,
                                    on_tint: tint(i, "onColor"),
                                    off_tint: tint(i, "offColor"),
                                }));
                            }
                            other => return Err(format!("menu item {other}").into()),
                        }
                    }
                    m.drops.push(DropDown {
                        rect: Rect {
                            at: pair(item, "openPosition"),
                            size: pair(item, "openSize"),
                        },
                        image: item.text("buttonImage").to_owned(),
                        open: item.bool("initiallyOpen", false),
                        items,
                    });
                }
                "Icon" => m.icons.push((
                    Rect {
                        at: pair(item, "position"),
                        size: pair(item, "size"),
                    },
                    item.text("texture").to_owned(),
                )),
                "StaticMenu" => {
                    for s in item.nodes("menuItems") {
                        if s.kind == "TexSlider" {
                            m.sliders.push(Slider {
                                rect: Rect {
                                    at: pair(s, "position"),
                                    size: pair(s, "size"),
                                },
                                track: s.text("sliderTex").to_owned(),
                                knob: s.text("knobTex").to_owned(),
                                value: s.float("initial"),
                            });
                        }
                    }
                }
                other => return Err(format!("menu {other}").into()),
            }
        }
        Ok(m)
    }

    fn buttons(&mut self) -> impl Iterator<Item = &mut Button> {
        self.drops
            .iter_mut()
            .flat_map(|d| d.items.iter_mut())
            .filter_map(|i| match i {
                Item::Button(b) => Some(b),
                _ => None,
            })
    }

    pub fn music(&self) -> bool {
        self.drops
            .iter()
            .flat_map(|d| &d.items)
            .any(|i| matches!(i, Item::Button(b) if b.name == "music" && b.on))
    }

    pub fn set_button(&mut self, name: &str, on: bool) {
        for b in self.buttons() {
            if b.name == name {
                b.on = on;
            }
        }
    }

    pub fn set_radio(&mut self, callback: &str, picked: usize) {
        for d in &mut self.drops {
            for i in &mut d.items {
                if let Item::Radio(r) = i
                    && r.callback == callback
                {
                    r.picked = picked.min(r.images.len().saturating_sub(1));
                }
            }
        }
    }

    pub fn sliders(&self) -> usize {
        self.sliders.len()
    }

    pub fn set_slider(&mut self, index: usize, value: f32) {
        if let Some(s) = self.sliders.get_mut(index) {
            s.value = value;
        }
    }

    pub fn sliders_shown(&self) -> bool {
        self.sliders_shown
    }

    pub fn show_sliders(&mut self, on: bool) {
        self.sliders_shown = on;
        if !on {
            self.dragging = None;
        }
    }

    /// A left press at a point from the window's top left.
    pub fn press(&mut self, top_left: Vec2) -> Option<Hit> {
        let p = Vec2::new(top_left.x, 1.0 - top_left.y);
        if self.sliders_shown {
            for (i, s) in self.sliders.iter().enumerate() {
                if s.rect.holds(p) {
                    self.dragging = Some(i);
                    return self.drag(top_left);
                }
            }
        }
        for d in &mut self.drops {
            if d.rect.holds(p) {
                d.open = !d.open;
                return Some(Hit::None);
            }
            if !d.open {
                continue;
            }
            for item in &mut d.items {
                match item {
                    Item::Button(b) if b.rect.holds(p) => {
                        b.on = !b.on;
                        return Some(Hit::Action(b.name.clone(), b.on));
                    }
                    Item::Radio(r) => {
                        for k in 0..r.images.len() {
                            let at = r.at - Vec2::new(0.0, r.item.y * (k + 1) as f32);
                            if (Rect { at, size: r.item }).holds(p) {
                                r.picked = k;
                                let action = RADIOS
                                    .iter()
                                    .find(|(c, _)| *c == r.callback)
                                    .and_then(|(_, names)| names.get(k))
                                    .copied()
                                    .unwrap_or("");
                                return Some(Hit::Action(action.to_owned(), true));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        None
    }

    pub fn drag(&mut self, top_left: Vec2) -> Option<Hit> {
        let i = self.dragging?;
        let s = &mut self.sliders[i];
        let v = ((top_left.x - s.rect.at.x) / s.rect.size.x.max(1e-6)).clamp(0.0, 1.0);
        s.value = v;
        Some(Hit::Slider(i, v))
    }

    pub fn release(&mut self) {
        self.dragging = None;
    }

    /// Every picture the menu can show.
    pub fn textures(&self) -> Vec<String> {
        let mut out: Vec<String> = self.icons.iter().map(|i| i.1.clone()).collect();
        for d in &self.drops {
            out.push(d.image.clone());
            for i in &d.items {
                match i {
                    Item::Button(b) => out.push(b.image.clone()),
                    Item::Radio(r) => out.extend(r.images.iter().cloned()),
                }
            }
        }
        for s in &self.sliders {
            out.extend([s.track.clone(), s.knob.clone()]);
        }
        out
    }

    /// Everything to draw, back to front.
    pub fn quads(&self) -> Vec<Quad> {
        let mut out = Vec::new();
        let mut quad = |at: Vec2, size: Vec2, texture: &str, tint: [f32; 3]| {
            out.push(Quad {
                low: at,
                high: at + size,
                texture: texture.to_owned(),
                tint,
            })
        };
        for (r, t) in &self.icons {
            quad(r.at, r.size, t, [1.0; 3]);
        }
        for d in &self.drops {
            quad(d.rect.at, d.rect.size, &d.image, [1.0; 3]);
            if !d.open {
                continue;
            }
            for item in &d.items {
                match item {
                    Item::Button(b) => {
                        let t = if b.on { b.on_tint } else { b.off_tint };
                        quad(b.rect.at, b.rect.size, &b.image, t);
                    }
                    Item::Radio(r) => {
                        for (k, image) in r.images.iter().enumerate() {
                            let at = r.at - Vec2::new(0.0, r.item.y * (k + 1) as f32);
                            let t = if k == r.picked { r.on_tint } else { r.off_tint };
                            quad(at, r.item, image, t);
                        }
                    }
                }
            }
        }
        if self.sliders_shown {
            for s in &self.sliders {
                quad(s.rect.at, s.rect.size, &s.track, [1.0; 3]);
                // The knob: a slider's height tall, a quarter of that wide [I].
                let size = Vec2::new(s.rect.size.y * 0.75, s.rect.size.y);
                let x = s.rect.at.x + s.value * s.rect.size.x - size.x * 0.5;
                quad(Vec2::new(x, s.rect.at.y), size, &s.knob, [1.0; 3]);
            }
        }
        out
    }
}
