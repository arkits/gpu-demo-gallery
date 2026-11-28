//! Matrox.vd's Direct3D renderer (vtable 0x10048320) as a state machine that
//! records what it would have sent to the card: D3D5 render states and
//! screen-space triangle fans. `gpu.rs` plays the record back.

use crate::scene::{Mtl, SceneP};

/// A pipeline vertex (0x38 bytes): screen x, y in 0..1 after projection,
/// camera z / far, 1 / that, colour, two texture coordinate pairs.
#[derive(Clone, Copy, Debug, Default)]
pub struct PVert {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
    pub rgb: [f32; 3],
    pub uv: [f32; 2],
    pub uv2: [f32; 2],
}

impl PVert {
    pub fn lerp(a: &PVert, b: &PVert, t: f32) -> PVert {
        let l = |x: f32, y: f32| (y - x) * t + x;
        PVert {
            x: l(a.x, b.x),
            y: l(a.y, b.y),
            z: l(a.z, b.z),
            w: l(a.w, b.w),
            rgb: [l(a.rgb[0], b.rgb[0]), l(a.rgb[1], b.rgb[1]), l(a.rgb[2], b.rgb[2])],
            uv: [l(a.uv[0], b.uv[0]), l(a.uv[1], b.uv[1])],
            uv2: [l(a.uv2[0], b.uv2[0]), l(a.uv2[1], b.uv2[1])],
        }
    }
}

/// D3DTLVERTEX as the renderer fills it (FUN_100056f0).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TlVert {
    pub sx: f32,
    pub sy: f32,
    pub sz: f32,
    pub rhw: f32,
    /// ARGB as bytes r, g, b, a.
    pub color: [u8; 4],
    /// Fog factor in alpha (vertex fog), 255 = no fog.
    pub spec: [u8; 4],
    pub uv: [f32; 2],
}

/// D3D5 states that pick a GPU pipeline and bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct State {
    /// D3DBLEND values; blending is off for ONE/ZERO (ALPHABLENDENABLE).
    pub src: u32,
    pub dst: u32,
    pub zwrite: bool,
    /// D3DCULL_NONE (1) or CCW (3).
    pub cull: u32,
    /// D3DSHADE_FLAT (1) or GOURAUD (2).
    pub shade: u32,
    pub tex: Option<usize>,
    /// TEXTUREMAG / TEXTUREMIN (D3DFILTER values).
    pub mag: u32,
    pub min: u32,
    /// 0 off, 1 table (pixel) fog, 2 vertex fog.
    pub fog: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    pub color: [f32; 3],
    /// D3DFOGMODE for table fog.
    pub mode: u32,
    pub start: f32,
    pub end: f32,
    pub density: f32,
}

#[derive(Clone)]
pub enum Cmd {
    /// IDirect3DViewport::Clear over the whole viewport.
    Clear { rgb: [f32; 3], target: bool },
    Tris { state: State, fog: Fog, verts: Vec<TlVert> },
    /// A texture's pixels changed (vtable +0x18 on a loaded texture).
    Upload(usize),
}

#[derive(Clone)]
struct Deferred {
    mtl: Mtl,
    verts: Vec<PVert>,
    alpha: f32,
    flat: [f32; 3],
}

/// Options the original took from its setup screen and device caps.
#[derive(Clone, Copy, Debug)]
pub struct Caps {
    /// Device +0x20c: true selects vertex fog instead of table fog.
    pub vertex_fog: bool,
    /// Filtering mode for vtable +0x18: 2 point, 3 bilinear, 4 trilinear.
    pub filter: u32,
    /// DAT_1004cce4: mipmapping on.
    pub mipmap: bool,
}

impl Default for Caps {
    fn default() -> Self {
        Caps { vertex_fog: false, filter: 3, mipmap: true }
    }
}

pub struct Renderer {
    pub caps: Caps,
    pub cmds: Vec<Cmd>,
    /// Viewport size in pixels (vertices are scaled by it).
    pub width: f32,
    pub height: f32,
    /// +100 bit 0 (state 0: z writes off), bit 1 (state 1: clear z only).
    zwrite_off: bool,
    clear_z_only: bool,
    fog_on: bool,
    fog: Fog,
    fog_vstart: f32,
    fog_vend: f32,
    fog_scale: f32,
    // set_material results
    src: u32,
    dst: u32,
    cull: u32,
    shade: u32,
    constant: bool,
    colour: [f32; 3],
    handle: Option<usize>,
    cache1: Option<usize>,
    cache2: Option<usize>,
    mag: u32,
    min: u32,
    filtered: Option<bool>,
    transparent: bool,
    deferred: Vec<Deferred>,
    /// Texture flags (+0x34) by id: bit 0 filtered, bit 1 mipmapped.
    pub tex_flags: Vec<u32>,
}

impl Renderer {
    pub fn new(caps: Caps) -> Self {
        let mut r = Renderer {
            caps,
            cmds: vec![],
            width: 640.0,
            height: 480.0,
            zwrite_off: false,
            clear_z_only: false,
            fog_on: false,
            fog: Fog { color: [0.0; 3], mode: 0, start: 0.0, end: 1.0, density: 0.5 },
            fog_vstart: 0.0,
            fog_vend: 1.0,
            fog_scale: 1.0,
            src: 2,
            dst: 1,
            cull: 3,
            shade: 2,
            constant: false,
            colour: [1.0; 3],
            handle: None,
            cache1: None,
            cache2: None,
            mag: 2,
            min: 2,
            filtered: None,
            transparent: false,
            deferred: vec![],
            tex_flags: vec![],
        };
        r.filter_mode(caps.filter);
        r
    }

    /// Device vtable +0x18 (FUN_10005a00) with 0: BeginScene.
    pub fn begin(&mut self) {
        self.state(0, false);
        self.state(1, false);
        self.deferred.clear();
        // TEXTUREMAG follows the current filtering.
        self.mag = if self.filtered == Some(true) { 2 } else { 1 };
    }

    /// Device vtable +0x18 with 1: draws the deferred transparent polygons
    /// with z writes off, then EndScene.
    pub fn end(&mut self) {
        let d = std::mem::take(&mut self.deferred);
        self.state(0, true);
        for p in d {
            self.set_material(&p.mtl);
            self.emit(&p.verts, p.alpha, p.flat);
        }
    }

    /// Renderer +0x10 (FUN_10004530).
    pub fn state(&mut self, which: u32, on: bool) {
        match which {
            0 => self.zwrite_off = on,
            1 => self.clear_z_only = on,
            _ => {}
        }
    }
    pub fn zwrite_off(&self) -> bool {
        self.zwrite_off
    }

    /// Renderer +0x2c: clears colour (unless state 1) and depth.
    pub fn clear(&mut self, rgb: [f32; 3]) {
        self.cmds.push(Cmd::Clear { rgb, target: !self.clear_z_only });
    }

    /// Renderer +0x18 on a texture: new pixels.
    pub fn upload(&mut self, tex: usize) {
        self.cmds.push(Cmd::Upload(tex));
    }

    /// vtable +0x18 (FUN_10005eb0): filtering modes.
    pub fn filter_mode(&mut self, mode: u32) {
        let mip = self.caps.mipmap;
        match mode {
            2 => {
                self.mag = 1;
                self.min = if mip { 3 } else { 1 };
            }
            3 => {
                self.mag = 2;
                self.min = if mip { 4 } else { 2 };
            }
            4 => {
                self.mag = 2;
                self.min = 6;
            }
            _ => {}
        }
        self.caps.filter = mode;
    }

    /// vtable +4 (FUN_10004c20): the scene's fog.
    pub fn fog(&mut self, s: &SceneP) {
        self.fog_on = s.fog_mode != 0;
        self.fog.color = s.fog;
        if self.caps.vertex_fog {
            self.fog.mode = 0;
        } else {
            // FOGTABLEMODE is set to LINEAR and then straight to EXP.
            self.fog.mode = 1;
        }
        self.fog.start = s.fog_start;
        self.fog.end = s.fog_end;
        self.fog.density = 0.5;
        self.fog_vstart = s.fog_start;
        self.fog_vend = s.fog_end;
        self.fog_scale = if s.fog_end != s.fog_start { 1.0 / (s.fog_end - s.fog_start) } else { 1.0 };
    }

    /// vtable +8 (FUN_10005340).
    pub fn set_material(&mut self, m: &Mtl) {
        let tex1 = m.tex1;
        let tex2 = m.tex2;
        self.colour = if tex1.is_none() && tex2.is_none() { m.diffuse } else { [1.0; 3] };
        let flag = |t: Option<usize>| t.map(|t| self.tex_flags.get(t).copied().unwrap_or(0) & 1 != 0).unwrap_or(false);
        let mut filtered = flag(tex1) || flag(tex2);
        if self.caps.filter == 2 {
            filtered = false;
        }
        if self.filtered != Some(filtered) {
            if filtered {
                self.filter_mode(self.caps.filter);
            } else {
                self.min = if self.caps.mipmap { 3 } else { 1 };
                self.mag = 1;
            }
            self.filtered = Some(filtered);
        }
        if tex1 != self.cache1 {
            self.handle = tex1;
            self.cache1 = tex1;
        }
        if tex2 != self.cache2 {
            self.handle = tex2;
            self.cache2 = tex2;
        }
        self.src = blend(m.src);
        self.dst = blend(m.dst);
        self.constant = m.shading == 0;
        if m.shading == 1 || m.shading == 2 {
            self.shade = m.shading as u32;
        }
        self.cull = if m.flags & 2 != 0 { 1 } else { 3 };
        self.transparent = m.flags & 1 != 0;
    }

    /// vtable +0x4c (FUN_100056f0). `flat` stands in for the colour a flat
    /// face would have left in its vertices.
    pub fn draw(&mut self, poly: &[crate::render::PVert], alpha: f32, flat: [f32; 3], m: &Mtl) {
        if !self.zwrite_off && self.transparent {
            self.deferred.push(Deferred { mtl: m.clone(), verts: poly.to_vec(), alpha, flat });
            return;
        }
        self.emit(poly, alpha, flat);
    }

    fn emit(&mut self, poly: &[PVert], alpha: f32, flat: [f32; 3]) {
        if poly.len() < 3 {
            return;
        }
        let a = (alpha as f64 * 255.0) as i64 as u8;
        let tv: Vec<TlVert> = poly
            .iter()
            .map(|p| {
                let rgb = if self.constant {
                    self.colour
                } else if self.shade == 1 {
                    [flat[0] * self.colour[0], flat[1] * self.colour[1], flat[2] * self.colour[2]]
                } else {
                    [p.rgb[0] * self.colour[0], p.rgb[1] * self.colour[1], p.rgb[2] * self.colour[2]]
                };
                let b = |v: f32| ((v * 255.0).round_ties_even() as i32 & 0xff) as u8;
                let mut spec = [0, 0, 0, 0];
                if self.fog_on && self.caps.vertex_fog {
                    if p.z < self.fog_vstart {
                        spec[3] = 255;
                    } else if p.z < self.fog_vend {
                        spec[3] = (((self.fog_vend - p.z) * self.fog_scale) as f64 * 255.0) as i64 as u8;
                    }
                }
                TlVert {
                    sx: p.x * self.width,
                    sy: p.y * self.height,
                    sz: p.z,
                    rhw: p.w * 0.003_921_569,
                    color: [b(rgb[0]), b(rgb[1]), b(rgb[2]), a],
                    spec,
                    uv: p.uv,
                }
            })
            .collect();
        let mut verts = Vec::with_capacity((tv.len() - 2) * 3);
        for i in 1..tv.len() - 1 {
            verts.extend_from_slice(&[tv[0], tv[i], tv[i + 1]]);
        }
        let state = State {
            src: self.src,
            dst: self.dst,
            zwrite: !self.zwrite_off,
            cull: self.cull,
            shade: self.shade,
            tex: self.handle,
            mag: self.mag,
            min: self.min,
            fog: if !self.fog_on {
                0
            } else if self.caps.vertex_fog {
                2
            } else {
                1
            },
        };
        if let Some(Cmd::Tris { state: s, fog, verts: v }) = self.cmds.last_mut()
            && *s == state
            && *fog == self.fog
        {
            v.extend_from_slice(&verts);
            return;
        }
        self.cmds.push(Cmd::Tris { state, fog: self.fog, verts });
    }

    /// Screen-space quad or fan the demo draws directly (sprites, flares),
    /// in the current material state.
    pub fn draw_screen(&mut self, poly: &[PVert], alpha: f32, m: &Mtl) {
        self.draw(poly, alpha, [1.0; 3], m);
    }
}

/// FUN_10005280: ALIBI blend codes to D3DBLEND.
pub fn blend(code: u32) -> u32 {
    match code {
        0 => 1,
        1 => 2,
        2 => 3,
        3 => 4,
        4 => 5,
        5 => 6,
        6 => 9,
        7 => 10,
        8 => 7,
        9 => 8,
        _ => 0,
    }
}
