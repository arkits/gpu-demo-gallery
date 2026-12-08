//! The on-screen interface (NVGUI): the menus the application loads at start
//! (`0x465940`), laid out and scaled as the original does, drawn as textured quads.
//!
//! - Each menu file's first control is the menu root. Every position and size is scaled by
//!   `min(1, max(0.25, width / 2558))` (`0x4b5b70`, `NVGUIControl::setScale` `0x5f67d0`,
//!   labels also scale their text). A root named `clipRect` is then resized to the screen.
//! - The root goes in one of four screen corners (`0x4b6540`, y down): 0 upper left,
//!   1 lower left, 2 upper right, 3 lower right; its own position is the offset.
//! - Children are placed by their parent's layout manager: dumb (own position from the
//!   parent's top left), corner (`0x5f1fc0`) or a horizontal stack (`0x5ef7d0`) in an
//!   auto-sized panel.
//! - Buttons use `button_tex.psh`: a three-state strip (normal, highlighted, disabled,
//!   from the image's bottom); the speedometer needle turns in `speedo_needle.vsh`; labels
//!   use the NVText font (`_NVText.tga`, `0x57e7c0`, `_NVText.psh`).
//! - The HUD values (`SSSGUI*PanelEventSink` update methods): needle = sled speed
//!   (`0x4b6cb0`), thrust pointer x + thrust · 376 / 31896 (`0x4bba60`), brakes pointer
//!   y + 268 · (1 + brake / 1000) (`0x4bbc30`), time label "%.2f" of the run time
//!   (`0x4b6a10`, hidden once disqualified), the selected camera's button highlighted
//!   (`0x4b6020`).
use crate::nma::{self, Node};
use crate::scene::Fs;
use glam::Vec2;
use std::collections::HashMap;

/// Menu files in load order with their corner (`0x465940`). The debris and tessellation
/// sliders, the replay sliders and the hotkeys/about screens start hidden.
const MENUS: &[(&str, u32)] = &[
    ("ui/nvidia_logo.nma", 3),
    ("ui/thrust.nma", 2),
    ("ui/brakes.nma", 2),
    ("ui/speedometer.nma", 2),
    ("ui/time.nma", 2),
    ("ui/replay.nma", 1),
    ("ui/boosters.nma", 1),
    ("ui/controls.nma", 1),
    ("ui/cameraButtons.nma", 1),
];

#[derive(Clone, Copy, Debug)]
enum Layout {
    Dumb,
    Corner(u32),
    Stack { pad: [f32; 4] },
}

#[derive(Clone, Debug, Default)]
pub struct Ctl {
    pub kind: String,
    pub name: String,
    pub id: String,
    image: String,
    layout: String,
    pos: Vec2,
    size: Vec2,
    text_size: f32,
    color: [f32; 4],
    center: bool,
    /// Texture of a button or the needle (`overrideFShaderParams inputTex`).
    input_tex: String,
    needle: bool,
    button: bool,
    children: Vec<Ctl>,
    /// Absolute rectangle after layout (top left, y down).
    pub abs: Vec2,
}

fn parse_ctl(n: &Node) -> Ctl {
    let v2 = |k: &str, d: Vec2| {
        let v = n.nums(k);
        if v.len() >= 2 {
            Vec2::new(v[0] as f32, v[1] as f32)
        } else {
            d
        }
    };
    let mut input_tex = String::new();
    let mut needle = false;
    for p in n.nodes("overrideFShaderParams") {
        if p.kind == "TextureParam" && p.str("paramName") == Some("inputTex") {
            input_tex = p.str("texture").unwrap_or("").to_string();
        }
    }
    if n.str("overrideRenderSettings") == Some("speedo_needle_RS") {
        needle = true;
    }
    let c = n.nums("color");
    Ctl {
        kind: n.kind.clone(),
        name: n.name.clone(),
        id: n.str("controlID").unwrap_or("").to_string(),
        image: n.str("image").unwrap_or("").to_string(),
        layout: n.str("layoutManager").unwrap_or("").to_string(),
        pos: v2("position", Vec2::ZERO),
        size: v2("size", Vec2::ZERO),
        text_size: n.num("textSize").unwrap_or(16.0) as f32,
        color: if c.len() >= 4 {
            [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32]
        } else {
            [1.0; 4]
        },
        center: n.num("centerText").unwrap_or(0.0) != 0.0,
        input_tex,
        needle,
        button: n.kind == "GUIButton",
        children: n.nodes("children").into_iter().map(parse_ctl).collect(),
        abs: Vec2::ZERO,
    }
}

fn scale_ctl(c: &mut Ctl, s: f32) {
    c.pos *= s;
    c.size *= s;
    c.text_size *= s;
    for k in &mut c.children {
        scale_ctl(k, s);
    }
}

/// Lay out `c`'s children (its absolute position is set).
fn layout_children(c: &mut Ctl, layouts: &HashMap<String, Layout>) {
    let lm = layouts.get(&c.layout).copied().unwrap_or(Layout::Dumb);
    let (w, h) = (c.size.x, c.size.y);
    match lm {
        Layout::Dumb => {
            for k in &mut c.children {
                k.abs = c.abs + k.pos;
            }
        }
        Layout::Corner(corner) => {
            for k in &mut c.children {
                let x = if corner >= 2 {
                    w - (k.pos.x + k.size.x)
                } else {
                    k.pos.x
                };
                let y = if corner % 2 == 1 {
                    h - (k.pos.y + k.size.y)
                } else {
                    k.pos.y
                };
                k.abs = c.abs + Vec2::new(x, y);
            }
        }
        Layout::Stack { pad } => {
            // Auto-sized panel: as tall as its tallest child, children bottom-aligned.
            let ph = c.children.iter().map(|k| k.size.y).fold(h, f32::max);
            let mut cur = 0.0;
            for k in &mut c.children {
                let x = pad[3] + cur;
                let y = ph - k.size.y - pad[2];
                k.abs = c.abs + Vec2::new(x, y);
                cur += k.size.x + pad[3] + pad[1];
            }
        }
    }
    for k in &mut c.children {
        layout_children(k, layouts);
    }
}

fn find<'a>(c: &'a mut Ctl, name: &str) -> Option<&'a mut Ctl> {
    if c.name == name {
        return Some(c);
    }
    c.children.iter_mut().find_map(|k| find(k, name))
}

fn hit<'a>(c: &'a Ctl, p: Vec2) -> Option<&'a Ctl> {
    for k in c.children.iter().rev() {
        if let Some(h) = hit(k, p) {
            return Some(h);
        }
    }
    let inside =
        p.x >= c.abs.x && p.y >= c.abs.y && p.x < c.abs.x + c.size.x && p.y < c.abs.y + c.size.y;
    (c.button && inside).then_some(c)
}

/// What the HUD shows this frame.
#[derive(Default)]
pub struct State {
    pub speed: f32,
    pub thrust: f32,
    /// Brake value, 0 to -1000 (`sled + 0x4ac`).
    pub brake: f32,
    pub time: f64,
    pub disqualified: bool,
    /// Highlighted button ids.
    pub hilite: Vec<String>,
}

struct Menu {
    root: Ctl,
    corner: u32,
}

struct GTex {
    view: wgpu::TextureView,
    size: (u32, u32),
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vert {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    /// 0 image, 1 NVText glyph.
    mode: f32,
}

pub struct Gui {
    menus: Vec<Menu>,
    layouts: HashMap<String, Layout>,
    files: HashMap<String, String>,
    textures: HashMap<String, Option<GTex>>,
    base: HashMap<String, Vec2>,
    size: (u32, u32),
    pub scale: f32,
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    font: Option<GTex>,
    /// Bind group per texture name ("" for the font), made once. A new one per batch
    /// per frame piled up on Safari, which frees WebGPU objects only on GC.
    groups: HashMap<String, wgpu::BindGroup>,
    /// Vertex buffer reused every frame, replaced (and destroyed) when too small. On the
    /// web wgpu never frees a dropped buffer, and a new mapped one per frame failed on iOS.
    vb: Option<wgpu::Buffer>,
}

const SHADER: &str = r#"
struct V { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32>, @location(2) mode: f32 };
@vertex fn vs(@location(0) p: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>, @location(3) m: f32) -> V {
  var o: V; o.pos = vec4<f32>(p, 0.5, 1.0); o.uv = uv; o.color = c; o.mode = m; return o;
}
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@fragment fn fs(i: V) -> @location(0) vec4<f32> {
  let x = textureSample(t, s, i.uv);
  if (i.mode > 0.5) {
    // _NVText.psh
    var a = saturate(x.x * 1.5);
    a = 3.0 * a * a - 2.0 * a * a * a;
    return vec4<f32>(i.color.xyz, a * i.color.w);
  }
  return x * i.color;
}
"#;

impl Gui {
    pub fn new(
        fs: &dyn Fs,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Gui {
        let mut layouts = HashMap::new();
        let mut files = HashMap::new();
        let mut menus = Vec::new();
        let read = |p: &str| {
            fs.read(p)
                .and_then(|b| nma::parse(&String::from_utf8_lossy(&b)).ok())
        };
        let mut collect = |root: &Node, layouts: &mut HashMap<String, Layout>| {
            for l in root.nodes("menuLayouts") {
                let lm = match l.kind.as_str() {
                    "CornerLayoutManager" => Layout::Corner(match l.str("corner").unwrap_or("") {
                        "upper_left" => 0,
                        "lower_left" => 1,
                        "upper_right" => 2,
                        _ => 3,
                    }),
                    "StackLayoutManager" => {
                        let p = l.nums("padding");
                        let g = |i: usize| p.get(i).copied().unwrap_or(0.0) as f32;
                        Layout::Stack {
                            pad: [g(0), g(1), g(2), g(3)],
                        }
                    }
                    _ => Layout::Dumb,
                };
                layouts.insert(l.name.clone(), lm);
            }
        };
        if let Some(ui) = read("ui/ui.nma") {
            collect(&ui, &mut layouts);
            for t in ui.nodes("textures") {
                if let Some(f) = t.str("filename") {
                    files.insert(t.name.clone(), f.replace("_LANGUAGEDIR_", "en"));
                }
            }
        }
        for (f, corner) in MENUS {
            let Some(n) = read(f) else { continue };
            collect(&n, &mut layouts);
            if let Some(m) = n.nodes("menus").first() {
                menus.push(Menu {
                    root: parse_ctl(m),
                    corner: *corner,
                });
            }
        }
        fn used(c: &Ctl, out: &mut Vec<String>) {
            for t in [&c.image, &c.input_tex] {
                if !t.is_empty() {
                    out.push(t.clone());
                }
            }
            for k in &c.children {
                used(k, out);
            }
        }
        let mut names = Vec::new();
        for m in &menus {
            used(&m.root, &mut names);
        }
        let mut textures = HashMap::new();
        for (name, file) in files.iter().filter(|(n, _)| names.contains(n)) {
            let path = crate::scene::norm(file);
            let t = fs
                .read(&path)
                .and_then(|b| crate::image::tga(&b).ok())
                .map(|img| upload(device, queue, &img, true));
            textures.insert(name.clone(), t);
        }
        let font = fs
            .read("util/textures/_nvtext.tga")
            .or_else(|| fs.read(&crate::scene::norm("..\\util\\textures\\_NVText.tga")))
            .and_then(|b| crate::image::tga(&b).ok())
            .map(|img| upload(device, queue, &img, false));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gui"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gui"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gui"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("gui"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Vert>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        // `texSampler` in ui.nma: linear, clamped.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Gui {
            menus,
            layouts,
            files,
            textures,
            base: HashMap::new(),
            size: (0, 0),
            scale: 1.0,
            pipeline,
            bgl,
            sampler,
            font,
            groups: HashMap::new(),
            vb: None,
        }
    }

    /// Scale and place every menu for a screen of `size` pixels (done once per size, as
    /// the layout managers overwrite positions).
    fn layout(&mut self, size: (u32, u32)) {
        if self.size == size {
            return;
        }
        self.size = size;
        let (w, h) = (size.0 as f32, size.1 as f32);
        let s = (w / 2558.0).clamp(0.25, 1.0);
        self.scale = s;
        self.base.clear();
        for m in &mut self.menus {
            let mut root = m.root.clone();
            scale_ctl(&mut root, s);
            if root.id == "clipRect" {
                root.size = Vec2::new(w, h);
            }
            let (ox, oy) = (root.pos.x, root.pos.y);
            let (rw, rh) = (root.size.x, root.size.y);
            root.abs = match m.corner {
                0 => Vec2::new(ox, oy),
                1 => Vec2::new(ox, h - oy - rh),
                2 => Vec2::new(w - ox - rw, oy),
                _ => Vec2::new(w - ox - rw, h - oy - rh),
            };
            layout_children(&mut root, &self.layouts);
            m.root = root;
            for p in ["guiThrustPointer", "guiBrakesPointer"] {
                if let Some(c) = find(&mut m.root, p) {
                    self.base.insert(p.into(), c.abs);
                }
            }
        }
    }

    /// The button id under `p` (pixels, y down), for clicks.
    pub fn button_at(&mut self, p: Vec2, size: (u32, u32)) -> Option<String> {
        self.layout(size);
        self.menus
            .iter()
            .rev()
            .find_map(|m| hit(&m.root, p))
            .map(|c| c.id.clone())
    }

    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        size: (u32, u32),
        st: &State,
    ) {
        self.layout(size);
        let s = self.scale;
        // Pointers move from where the layout put them.
        let thrust_x = st.thrust * (s * 376.0) / 31896.0;
        let brake_y = (s * 268.0) * (st.brake / 1000.0) + s * 268.0;
        for m in &mut self.menus {
            if let (Some(b), Some(c)) = (
                self.base.get("guiThrustPointer"),
                find(&mut m.root, "guiThrustPointer"),
            ) {
                c.abs = *b + Vec2::new(thrust_x, 0.0);
            }
            if let (Some(b), Some(c)) = (
                self.base.get("guiBrakesPointer"),
                find(&mut m.root, "guiBrakesPointer"),
            ) {
                c.abs = *b + Vec2::new(0.0, brake_y);
            }
        }
        let (w, h) = (size.0 as f32, size.1 as f32);
        // Batches of (texture name or "" for the font, vertices).
        let mut batches: Vec<(String, Vec<Vert>)> = Vec::new();
        let ndc = |p: Vec2| [p.x / w * 2.0 - 1.0, 1.0 - p.y / h * 2.0];
        let mut push =
            |tex: &str, corners: [Vec2; 4], uv: [[f32; 2]; 4], color: [f32; 4], mode: f32| {
                let v = |i: usize| Vert {
                    pos: ndc(corners[i]),
                    uv: uv[i],
                    color,
                    mode,
                };
                let quad = [v(0), v(1), v(2), v(0), v(2), v(3)];
                match batches.last_mut() {
                    Some((t, vs)) if t == tex => vs.extend_from_slice(&quad),
                    _ => batches.push((tex.to_string(), quad.to_vec())),
                }
            };
        let time_text = format!("{:.2}", st.time);
        fn walk(
            c: &Ctl,
            st: &State,
            time_text: &str,
            push: &mut dyn FnMut(&str, [Vec2; 4], [[f32; 2]; 4], [f32; 4], f32),
        ) {
            if c.name == "guiTimeLabel" && st.disqualified {
                return;
            }
            let (a, sz) = (c.abs, c.size);
            // Top left, top right, bottom right, bottom left; v = 0 at the image bottom.
            let rect = [
                a,
                a + Vec2::new(sz.x, 0.0),
                a + sz,
                a + Vec2::new(0.0, sz.y),
            ];
            let full = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
            if c.button && !c.input_tex.is_empty() {
                // button_tex.psh: v = (v + state) / 3.
                let state = if st.hilite.iter().any(|x| *x == c.id) {
                    1.0
                } else {
                    0.0
                };
                let uv = full.map(|[u, v]| [u, (v + state) / 3.0]);
                push(&c.input_tex, rect, uv, [1.0; 4], 0.0);
            } else if c.needle && !c.input_tex.is_empty() {
                // speedo_needle.vsh: rotate the unit quad about its centre.
                let angle = st.speed.min(900.0) / 750.0 * (1.57 + 0.86) - 0.86;
                let (sn, cs) = angle.sin_cos();
                let unit = [[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
                let corners = unit.map(|[x, y]| {
                    let (x, y) = (x - 0.5, y - 0.5);
                    let rx = y * sn + x * cs + 0.5;
                    let ry = y * cs - x * sn + 0.5;
                    a + Vec2::new(rx * sz.x, (1.0 - ry) * sz.y)
                });
                push(&c.input_tex, corners, full, [1.0; 4], 0.0);
            } else if !c.image.is_empty() {
                push(&c.image, rect, full, [1.0; 4], 0.0);
            }
            if c.kind == "GUILabel" {
                let text: &str = if c.name == "guiTimeLabel" {
                    time_text
                } else {
                    ""
                };
                // NVText: glyphs size / 2 wide, `size` tall; (c - 1) / 16 picks the cell.
                let gs = c.text_size;
                let tw = gs * 0.5 * text.len() as f32;
                let x0 = if c.center {
                    a.x + (sz.x - tw) * 0.5
                } else {
                    a.x
                };
                let y0 = a.y + (sz.y - gs) * 0.5;
                for (i, ch) in text.bytes().enumerate() {
                    if ch <= 0x20 {
                        continue;
                    }
                    let k = ch as u32 - 1;
                    let (row, col) = ((k / 16) as f32, (k % 16) as f32);
                    let (u0, u1) = (col / 16.0, (col + 1.0) / 16.0);
                    // Rows counted from the image top; the texture is stored bottom up.
                    let (vt, vb) = (1.0 - row / 8.0, 1.0 - (row + 1.0) / 8.0);
                    let p = Vec2::new(x0 + i as f32 * gs * 0.5, y0);
                    let q = [
                        p,
                        p + Vec2::new(gs * 0.5, 0.0),
                        p + Vec2::new(gs * 0.5, gs),
                        p + Vec2::new(0.0, gs),
                    ];
                    push(
                        "",
                        q,
                        [[u0, vt], [u1, vt], [u1, vb], [u0, vb]],
                        c.color,
                        1.0,
                    );
                }
            }
            for k in &c.children {
                walk(k, st, time_text, push);
            }
        }
        for m in &self.menus {
            walk(&m.root, st, &time_text, &mut push);
        }
        let mut enc = device.create_command_encoder(&Default::default());
        let mut groups = Vec::new();
        let mut verts: Vec<Vert> = Vec::new();
        let mut ranges = Vec::new();
        for (tex, vs) in &batches {
            if !self.groups.contains_key(tex) {
                let view = if tex.is_empty() {
                    self.font.as_ref().map(|t| &t.view)
                } else {
                    self.textures
                        .get(tex)
                        .and_then(|t| t.as_ref())
                        .map(|t| &t.view)
                };
                let Some(view) = view else { continue };
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("gui"),
                    layout: &self.bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                self.groups.insert(tex.clone(), group);
            }
            groups.push(tex.as_str());
            let start = verts.len() as u32;
            verts.extend_from_slice(vs);
            ranges.push(start..verts.len() as u32);
        }
        if verts.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(&verts);
        if self
            .vb
            .as_ref()
            .is_none_or(|b| b.size() < bytes.len() as u64)
        {
            if let Some(old) = self.vb.take() {
                old.destroy();
            }
            self.vb = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gui"),
                size: (bytes.len() as u64).next_power_of_two().max(4096),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let vb = self.vb.as_ref().unwrap();
        queue.write_buffer(vb, 0, bytes);
        {
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rp.set_pipeline(&self.pipeline);
            rp.set_vertex_buffer(0, vb.slice(..bytes.len() as u64));
            for (g, r) in groups.iter().zip(ranges) {
                rp.set_bind_group(0, &self.groups[*g], &[]);
                rp.draw(r, 0..1);
            }
        }
        queue.submit([enc.finish()]);
        let _ = &self.files;
    }
}

fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    img: &crate::image::Image,
    srgb: bool,
) -> GTex {
    let grey = matches!(img.fmt, crate::image::Fmt::R8);
    let format = if grey {
        wgpu::TextureFormat::R8Unorm
    } else if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let size = wgpu::Extent3d {
        width: img.width,
        height: img.height,
        depth_or_array_layers: 1,
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("gui"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let bpp = if grey { 1 } else { 4 };
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &img.data[0],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(img.width * bpp),
            rows_per_image: Some(img.height),
        },
        size,
    );
    GTex {
        view: tex.create_view(&Default::default()),
        size: (img.width, img.height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_and_corner_layout() {
        let mut layouts = HashMap::new();
        layouts.insert(
            "s".to_string(),
            Layout::Stack {
                pad: [0.0, 1.0, 0.0, 0.0],
            },
        );
        let b = |id: &str| Ctl {
            id: id.into(),
            size: Vec2::new(108.0, 52.0),
            button: true,
            ..Default::default()
        };
        let mut panel = Ctl {
            layout: "s".into(),
            abs: Vec2::new(10.0, 34.0),
            children: vec![b("a"), b("b")],
            ..Default::default()
        };
        layout_children(&mut panel, &layouts);
        assert_eq!(panel.children[0].abs, Vec2::new(10.0, 34.0));
        assert_eq!(panel.children[1].abs, Vec2::new(119.0, 34.0));
        layouts.insert("c".to_string(), Layout::Corner(2));
        let mut screen = Ctl {
            layout: "c".into(),
            size: Vec2::new(1000.0, 500.0),
            children: vec![Ctl {
                pos: Vec2::new(-26.0, -16.0),
                size: Vec2::new(256.0, 128.0),
                ..Default::default()
            }],
            ..Default::default()
        };
        layout_children(&mut screen, &layouts);
        assert_eq!(screen.children[0].abs, Vec2::new(770.0, -16.0));
    }
}
