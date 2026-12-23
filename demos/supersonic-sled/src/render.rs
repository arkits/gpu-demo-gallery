//! The NVDemo DX11 renderer on wgpu: render passes, render settings, shader params.
//!
//! Every pipeline pairs the shipped DXBC of a RenderSettings' vertex and pixel shaders
//! (translated by `shader::wgsl`). Vertex inputs bind by the shader source's
//! `a2vConnector` field names (`a2v.<field>` channels), as the viewer's
//! `struct %s` parser does. Constant buffers are packed from RDEF offsets; matrices are
//! uploaded row-major (the DXBC multiplies with `dp4` over cbuffer rows).

use crate::image::{self, Fmt};
use crate::nma::{Item, Node};
use crate::nmb;
use crate::scene::{self, Fs, Scene};
use crate::shader::dxbc::{self, Shader};
use crate::shader::wgsl::{self, ResKind, SampleKind, TexDim};
use crate::xform::{Hierarchy, quat_wxyz};
use glam::{Mat4, Vec3, Vec4};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Matrices of one camera for one frame.
#[derive(Clone, Copy, Debug)]
pub struct CamMats {
    pub view: Mat4,
    pub proj: Mat4,
    pub view_prev: Mat4,
    pub proj_prev: Mat4,
    pub pos: Vec3,
    pub dir: Vec3,
    pub up: Vec3,
    pub right: Vec3,
    pub near: f32,
    pub far: f32,
    pub fov: f32,
    pub aspect: f32,
}

impl Default for CamMats {
    fn default() -> Self {
        CamMats {
            view: Mat4::IDENTITY,
            proj: Mat4::IDENTITY,
            view_prev: Mat4::IDENTITY,
            proj_prev: Mat4::IDENTITY,
            pos: Vec3::ZERO,
            dir: Vec3::NEG_Z,
            up: Vec3::Y,
            right: Vec3::X,
            near: 1.0,
            far: 1000.0,
            fov: 1.0,
            aspect: 1.0,
        }
    }
}

/// Right-handed perspective with Direct3D depth (`0x53e360`).
pub fn perspective(fovy: f32, aspect: f32, n: f32, f: f32) -> Mat4 {
    let c = 1.0 / (fovy * 0.5).tan();
    let q = f / (f - n);
    Mat4::from_cols(
        Vec4::new(c / aspect, 0.0, 0.0, 0.0),
        Vec4::new(0.0, c, 0.0, 0.0),
        Vec4::new(0.0, 0.0, -q, -1.0),
        Vec4::new(0.0, 0.0, -q * n, 0.0),
    )
}

pub fn ortho(l: f32, r: f32, b: f32, t: f32, n: f32, f: f32) -> Mat4 {
    Mat4::from_cols(
        Vec4::new(2.0 / (r - l), 0.0, 0.0, 0.0),
        Vec4::new(0.0, 2.0 / (t - b), 0.0, 0.0),
        Vec4::new(0.0, 0.0, -1.0 / (f - n), 0.0),
        Vec4::new(-(r + l) / (r - l), -(t + b) / (t - b), -n / (f - n), 1.0),
    )
}

/// Camera node + hierarchy → matrices (view = inv(world) · R(q)⁻¹ · T(−position)).
pub fn camera_mats(cam: &Node, h: &Hierarchy, aspect_screen: f32) -> CamMats {
    let world = cam
        .str("transform")
        .and_then(|t| h.get(t))
        .map(|i| h.xf[i].world)
        .unwrap_or(Mat4::IDENTITY);
    let pos = cam
        .vec::<3>("position")
        .map(Vec3::from)
        .unwrap_or(Vec3::ZERO);
    let q = cam
        .vec::<4>("orientation")
        .map(quat_wxyz)
        .unwrap_or_default();
    let view = world.inverse() * Mat4::from_quat(q.conjugate()) * Mat4::from_translation(-pos);
    let near = cam.f32_or("near", 1.0);
    let far = cam.f32_or("far", 1000.0);
    let mut aspect = cam.f32_or("aspectRatio", 1.0);
    if cam.f32_or("useScreenAspectRatio", 1.0) != 0.0 {
        aspect = aspect_screen;
    }
    let (proj, fov) = match cam.kind.as_str() {
        "MayaCamera" => {
            let focal = cam.f32_or("focalLength", 35.0);
            let vap = cam.f32_or("verticalFilmAperture", 0.94488);
            let fov = 2.0 * ((vap * 0.5) / (focal * 0.03937)).atan();
            (perspective(fov, aspect, near, far), fov)
        }
        "FovCamera" => {
            let fov = cam.f32_or("fieldOfView", 0.8);
            (perspective(fov, aspect, near, far), fov)
        }
        "OrthoCamera" => (
            ortho(
                cam.f32_or("left", -1.0),
                cam.f32_or("right", 1.0),
                cam.f32_or("bottom", -1.0),
                cam.f32_or("top", 1.0),
                near,
                far,
            ),
            0.0,
        ),
        _ => (Mat4::IDENTITY, 0.0),
    };
    let inv = view.inverse();
    CamMats {
        view,
        proj,
        view_prev: view,
        proj_prev: proj,
        pos: inv.w_axis.truncate(),
        dir: (inv * Vec4::new(0.0, 0.0, -1.0, 0.0))
            .truncate()
            .normalize_or_zero(),
        up: (inv * Vec4::Y).truncate(),
        right: (inv * Vec4::X).truncate(),
        near,
        far,
        fov,
        aspect,
    }
}

pub struct Tex {
    pub tex: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// View for shader reads (depth aspect only for depth-stencil formats).
    pub sample_view: wgpu::TextureView,
    pub format: wgpu::TextureFormat,
    pub size: (u32, u32),
    pub dim: TexDim,
    pub samples: u32,
    /// Resized with the render resolution.
    pub screen_sized: bool,
}

struct Stream {
    buf: wgpu::Buffer,
    format: wgpu::VertexFormat,
    stride: u64,
}

struct Part {
    index: wgpu::Buffer,
    count: u32,
    topology: wgpu::PrimitiveTopology,
}

struct GpuMesh {
    streams: HashMap<String, Stream>,
    /// Draw parts per index group.
    groups: Vec<Vec<Part>>,
    group_names: Vec<String>,
    num_verts: u32,
}

/// Translated pair with its resource interface.
struct Program {
    vs: wgpu::ShaderModule,
    ps: Option<wgpu::ShaderModule>,
    vs_t: wgsl::Translated,
    ps_t: Option<wgsl::Translated>,
    vs_sh: Arc<Shader>,
    ps_sh: Option<Arc<Shader>>,
    /// Channel per vertex input location.
    channels: Vec<String>,
    layouts: [wgpu::BindGroupLayout; 2],
    pipe_layout: wgpu::PipelineLayout,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PipeKey {
    rs: String,
    colors: Vec<wgpu::TextureFormat>,
    depth: Option<wgpu::TextureFormat>,
    samples: u32,
    topology: u8,
    vfmts: Vec<wgpu::VertexFormat>,
}

/// A constant buffer's contents: RDEF layout plus the param nodes that fill it.
#[derive(Clone)]
struct CbSrc {
    /// The cbuffer's name in the shader (RDEF).
    cb: String,
    size: u32,
    vars: Vec<dxbc::CbVar>,
    defaults: Vec<u8>,
    constants: Vec<Node>,
    /// Transform used by TransformParams without one (the shape's).
    shape_transform: Option<String>,
}

/// Where one constant buffer lives in `Renderer::cb_blocks`.
struct CbInst {
    block: usize,
    offset: usize,
    size: usize,
}

/// Constant buffers share a few large buffers, each written once a frame. The scenes
/// have about 3600 of them, and in Safari every `writeBuffer` is a message to its GPU
/// process: that many a frame fills the queue until the browser refuses a render pass
/// ("InvalidStateError: ... Unable to begin render pass").
struct CbBlock {
    buf: wgpu::Buffer,
    data: Vec<u8>,
    used: usize,
}

const CB_BLOCK: usize = 1 << 18;

struct Draw {
    shape: String,
    transform: Option<usize>,
    pipe: usize,
    groups: [wgpu::BindGroup; 2],
    vbufs: Vec<(usize, String)>,
    mesh: usize,
    group: usize,
    parts: Vec<usize>,
    instances: u32,
    sort_set: i32,
    sort_type: u8,
    center: Vec3,
}

struct PassPlan {
    name: String,
    colors: Vec<String>,
    depth: Option<String>,
    clear_color: Option<wgpu::Color>,
    clear_depth: Option<f32>,
    clear_stencil: Option<u32>,
    camera: String,
    draws: Vec<Draw>,
    present: bool,
    active: bool,
}

pub struct FrameIn<'a> {
    pub h: &'a Hierarchy,
    pub time: f64,
    pub cams: &'a HashMap<String, CamMats>,
    /// Shapes hidden by the application this frame.
    pub hidden: &'a HashSet<String>,
    /// FloatParam overrides by node name (sliders, application values).
    pub floats: &'a HashMap<String, [f32; 4]>,
    /// FloatArrayParam values by node name (animated blend-shape weights).
    pub arrays: &'a HashMap<String, Vec<f32>>,
}

pub struct Renderer {
    /// Instance counts set by the application per shape (particles).
    pub instance_counts: HashMap<String, u32>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface_format: wgpu::TextureFormat,
    pub size: (u32, u32),
    pub textures: HashMap<String, Tex>,
    samplers: HashMap<(String, bool), wgpu::Sampler>,
    meshes: Vec<GpuMesh>,
    mesh_index: HashMap<String, (usize, usize)>,
    shaders: HashMap<String, Arc<Shader>>,
    programs: HashMap<String, Program>,
    pipelines: Vec<wgpu::RenderPipeline>,
    pipe_index: HashMap<PipeKey, usize>,
    cb_srcs: Vec<CbSrc>,
    cb_global: HashMap<String, usize>,
    cb_insts: HashMap<(usize, usize), CbInst>,
    cb_blocks: Vec<CbBlock>,
    passes: Vec<PassPlan>,
    zero_vb: wgpu::Buffer,
    random: u32,
    pub warnings: Vec<String>,
}

fn tex_format(fmt: &str) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat as F;
    Some(match fmt {
        "float4_16" => F::Rgba16Float,
        "float2_16" => F::Rg16Float,
        "float1_16" => F::R16Float,
        "float4_32" => F::Rgba32Float,
        "float2_32" => F::Rg32Float,
        "float1_32" => F::R32Float,
        "rgba" | "rgb" => F::Rgba8Unorm,
        "srgba" | "srgb" => F::Rgba8UnormSrgb,
        "depth32" => F::Depth32Float,
        "depth24" => F::Depth24PlusStencil8,
        "depth16" => F::Depth16Unorm,
        _ => return None,
    })
}

fn is_depth(f: wgpu::TextureFormat) -> bool {
    f.is_depth_stencil_format()
}

fn vertex_format(a: &nmb::Array) -> wgpu::VertexFormat {
    use wgpu::VertexFormat as V;
    match (&a.data, a.comps) {
        (nmb::ArrayData::F32(_), 1) => V::Float32,
        (nmb::ArrayData::F32(_), 2) => V::Float32x2,
        (nmb::ArrayData::F32(_), 3) => V::Float32x3,
        (nmb::ArrayData::F32(_), _) => V::Float32x4,
        (nmb::ArrayData::I32(_), _) => V::Sint32,
        (nmb::ArrayData::U32(_), 1) => V::Uint32,
        (nmb::ArrayData::U32(_), 2) => V::Uint32x2,
        (nmb::ArrayData::U32(_), 3) => V::Uint32x3,
        (nmb::ArrayData::U32(_), _) => V::Uint32x4,
        (nmb::ArrayData::U8(_), _) => V::Unorm8x4,
    }
}

/// `a2vConnector` field names by semantic, from the HLSL cached in the `.bin`.
pub fn a2v_fields(src: &str) -> HashMap<(String, u32), String> {
    let mut out = HashMap::new();
    let Some(start) = src.find("struct a2vConnector") else {
        return out;
    };
    let body = &src[start..];
    let Some(open) = body.find('{') else {
        return out;
    };
    let Some(close) = body[open..].find('}') else {
        return out;
    };
    for decl in body[open + 1..open + close].split(';') {
        let decl = decl.split("//").last().unwrap_or("");
        let Some((lhs, sem)) = decl.split_once(':') else {
            continue;
        };
        let name = lhs
            .split_whitespace()
            .last()
            .unwrap_or("")
            .trim_end_matches(|c: char| c == ']' || c.is_ascii_digit() || c == '[');
        let sem = sem.trim();
        let digits = sem.len() - sem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (base, idx) = sem.split_at(sem.len() - digits);
        let idx = idx.parse().unwrap_or(0);
        out.insert((base.to_ascii_uppercase(), idx), name.to_string());
    }
    out
}

fn compare(s: &str) -> wgpu::CompareFunction {
    use wgpu::CompareFunction as C;
    match s {
        "never" => C::Never,
        "less" => C::Less,
        "lequal" | "less_equal" => C::LessEqual,
        "greater" => C::Greater,
        "gequal" | "greater_equal" => C::GreaterEqual,
        "equal" => C::Equal,
        "notequal" | "not_equal" => C::NotEqual,
        _ => C::Always,
    }
}

fn blend_factor(s: &str) -> wgpu::BlendFactor {
    use wgpu::BlendFactor as B;
    match s {
        "zero" => B::Zero,
        "one" => B::One,
        "src_color" => B::Src,
        "inv_src_color" => B::OneMinusSrc,
        "src_alpha" => B::SrcAlpha,
        "inv_src_alpha" => B::OneMinusSrcAlpha,
        "dest_color" => B::Dst,
        "inv_dest_color" => B::OneMinusDst,
        "dest_alpha" => B::DstAlpha,
        "inv_dest_alpha" => B::OneMinusDstAlpha,
        "src_alpha_sat" => B::SrcAlphaSaturated,
        "const_color" | "const_alpha" => B::Constant,
        "inv_const_color" | "inv_const_alpha" => B::OneMinusConstant,
        "src1_alpha" => B::Src1Alpha,
        "inv_src1_alpha" => B::OneMinusSrc1Alpha,
        "src1_color" => B::Src1,
        "inv_src1_color" => B::OneMinusSrc1,
        _ => B::One,
    }
}

fn blend_op(s: &str) -> Option<wgpu::BlendOperation> {
    use wgpu::BlendOperation as O;
    Some(match s {
        "add" => O::Add,
        "src_minus_dst" | "subtract" => O::Subtract,
        "dst_minus_src" | "rev_subtract" => O::ReverseSubtract,
        "min" => O::Min,
        "max" => O::Max,
        _ => return None,
    })
}

fn stencil_op(s: &str) -> wgpu::StencilOperation {
    use wgpu::StencilOperation as S;
    match s {
        "zero" => S::Zero,
        "replace" => S::Replace,
        "incr" | "incr_sat" => S::IncrementClamp,
        "decr" | "decr_sat" => S::DecrementClamp,
        "invert" => S::Invert,
        "incr_wrap" => S::IncrementWrap,
        "decr_wrap" => S::DecrementWrap,
        _ => S::Keep,
    }
}

/// Built-in render state nodes (`0x5db200`); defaults are the constructors'
/// (`0x641520` cull back, `0x641fb0` no blending, `0x643220` depth less + write,
/// `0x6462e0` linear/linear/linear clamp, anisotropy 1).
fn builtin(name: &str) -> Option<Node> {
    let n = |kind: &str, fields: &[(&str, &str)]| Node {
        kind: kind.into(),
        name: name.into(),
        fields: fields
            .iter()
            .map(|(k, v)| (k.to_string(), vec![parse_item(v)]))
            .collect(),
    };
    Some(match name {
        "_CullDefault" => n("CullParams", &[]),
        "_CullNoCull" => n("CullParams", &[("cullFace", "none")]),
        "_CullFront" => n("CullParams", &[("cullFace", "front")]),
        "_BlendDefault" => n("BlendParams", &[]),
        "_BlendAlpha" => n(
            "BlendParams",
            &[
                ("colorSrcBlend", "src_alpha"),
                ("colorDestBlend", "inv_src_alpha"),
                ("colorBlendOp", "add"),
                ("alphaSrcBlend", "src_alpha"),
                ("alphaDestBlend", "inv_src_alpha"),
                ("alphaBlendOp", "add"),
            ],
        ),
        "_BlendAdd" => n(
            "BlendParams",
            &[
                ("colorSrcBlend", "one"),
                ("colorDestBlend", "one"),
                ("colorBlendOp", "add"),
                ("alphaSrcBlend", "one"),
                ("alphaDestBlend", "one"),
                ("alphaBlendOp", "add"),
            ],
        ),
        "_BlendNoColor" => n(
            "BlendParams",
            &[
                ("redMask", "0"),
                ("greenMask", "0"),
                ("blueMask", "0"),
                ("alphaMask", "0"),
            ],
        ),
        "_DepthDefault" => n("DepthParams", &[]),
        "_DepthEqual" => n(
            "DepthParams",
            &[("depthTestFunc", "equal"), ("depthMask", "0")],
        ),
        "_DepthNoWrite" => n("DepthParams", &[("depthMask", "0")]),
        "_DepthNoTest" => n(
            "DepthParams",
            &[("depthTestEnabled", "0"), ("depthMask", "0")],
        ),
        "_StencilDefault" => n("StencilParams", &[]),
        "_RasterDefault" => n("RasterParams", &[]),
        "_RasterLine" => n("RasterParams", &[("drawStyle", "line")]),
        "_RasterPoint" => n("RasterParams", &[("drawStyle", "point")]),
        "_TextureDefault" => n("SamplerState", &[]),
        "_TextureNoMips" => n("SamplerState", &[("mipFilter", "none")]),
        "_TextureShadow" => n("SamplerState", &[("enableShadowCompare", "1")]),
        _ => {
            for (pre, wrap) in [("_TextureRepeat", "repeat"), ("_TextureClamp", "clamp")] {
                if let Some(a) = name.strip_prefix(pre) {
                    let an = if a.is_empty() { "1" } else { a };
                    return Some(n(
                        "SamplerState",
                        &[
                            ("wrapU", wrap),
                            ("wrapV", wrap),
                            ("wrapW", wrap),
                            ("anisotropy", an),
                        ],
                    ));
                }
            }
            return None;
        }
    })
}

fn parse_item(v: &str) -> Item {
    v.parse::<f64>()
        .map(Item::Num)
        .unwrap_or_else(|_| Item::Ident(v.into()))
}

fn flag(n: &Node, f: &str, d: bool) -> bool {
    n.num(f).map(|v| v != 0.0).unwrap_or(d)
}

fn mat_rows(m: &Mat4) -> [f32; 16] {
    m.transpose().to_cols_array()
}

impl Renderer {
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        surface_format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> Self {
        let zero_vb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("zero vertex"),
            size: 64,
            usage: wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        });
        Renderer {
            instance_counts: HashMap::new(),
            device,
            queue,
            surface_format,
            size,
            textures: HashMap::new(),
            samplers: HashMap::new(),
            meshes: Vec::new(),
            mesh_index: HashMap::new(),
            shaders: HashMap::new(),
            programs: HashMap::new(),
            pipelines: Vec::new(),
            pipe_index: HashMap::new(),
            cb_srcs: Vec::new(),
            cb_global: HashMap::new(),
            cb_insts: HashMap::new(),
            cb_blocks: Vec::new(),
            passes: Vec::new(),
            zero_vb,
            random: 1,
            warnings: Vec::new(),
        }
    }

    fn warn(&mut self, s: String) {
        if self.warnings.len() < 400 && !self.warnings.contains(&s) {
            log::warn!("{s}");
            self.warnings.push(s);
        }
    }

    // ---------------------------------------------------------------- resources

    fn upload_image(&self, img: &image::Image, srgb: bool, label: &str) -> Tex {
        let bc = self
            .device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let mut img = img.clone();
        if img.fmt.compressed() && !bc {
            img = crate::bc::decompress(&img);
        }
        let format = match img.fmt {
            Fmt::Rgba8 => {
                if srgb {
                    wgpu::TextureFormat::Rgba8UnormSrgb
                } else {
                    wgpu::TextureFormat::Rgba8Unorm
                }
            }
            Fmt::R8 => wgpu::TextureFormat::R8Unorm,
            Fmt::Bc1 => {
                if srgb {
                    wgpu::TextureFormat::Bc1RgbaUnormSrgb
                } else {
                    wgpu::TextureFormat::Bc1RgbaUnorm
                }
            }
            Fmt::Bc2 => {
                if srgb {
                    wgpu::TextureFormat::Bc2RgbaUnormSrgb
                } else {
                    wgpu::TextureFormat::Bc2RgbaUnorm
                }
            }
            Fmt::Bc3 => {
                if srgb {
                    wgpu::TextureFormat::Bc3RgbaUnormSrgb
                } else {
                    wgpu::TextureFormat::Bc3RgbaUnorm
                }
            }
            Fmt::Rgba16f => wgpu::TextureFormat::Rgba16Float,
            Fmt::R32f => wgpu::TextureFormat::R32Float,
        };
        // Block-compressed levels must be multiples of the block size.
        let mut mips = img.mips;
        if img.fmt.compressed() {
            while mips > 1 && ((img.width >> (mips - 1)) < 4 || (img.height >> (mips - 1)) < 4) {
                mips -= 1;
            }
            if img.width % 4 != 0 || img.height % 4 != 0 {
                mips = 1;
            }
        }
        let dim3 = img.depth > 1;
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: img.width,
                height: img.height,
                depth_or_array_layers: if dim3 { img.depth } else { img.layers },
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: if dim3 {
                wgpu::TextureDimension::D3
            } else {
                wgpu::TextureDimension::D2
            },
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let (bw, bb) = img.fmt.block();
        for layer in 0..img.layers {
            for m in 0..mips {
                let (w, h, _) = img.level_size(m);
                let data = &img.data[(layer * img.mips + m) as usize];
                let row = w.div_ceil(bw) * bb;
                let rows = h.div_ceil(bw);
                let d = if dim3 { (img.depth >> m).max(1) } else { 1 };
                self.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &tex,
                        mip_level: m,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: if dim3 { 0 } else { layer },
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    data,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(rows),
                    },
                    wgpu::Extent3d {
                        width: w.div_ceil(bw) * bw,
                        height: h.div_ceil(bw) * bw,
                        depth_or_array_layers: d,
                    },
                );
            }
        }
        let dim = if dim3 {
            TexDim::D3
        } else if img.layers == 6 {
            TexDim::Cube
        } else {
            TexDim::D2
        };
        let view = tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(match dim {
                TexDim::D3 => wgpu::TextureViewDimension::D3,
                TexDim::Cube => wgpu::TextureViewDimension::Cube,
                _ => wgpu::TextureViewDimension::D2,
            }),
            ..Default::default()
        });
        let sample_view = view.clone();
        Tex {
            tex,
            view,
            sample_view,
            format,
            size: (img.width, img.height),
            dim,
            samples: 1,
            screen_sized: false,
        }
    }

    fn create_target(
        &self,
        name: &str,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        samples: u32,
    ) -> Tex {
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(name),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let sample_view = if format.has_stencil_aspect() {
            tex.create_view(&wgpu::TextureViewDescriptor {
                aspect: wgpu::TextureAspect::DepthOnly,
                ..Default::default()
            })
        } else {
            view.clone()
        };
        Tex {
            tex,
            view,
            sample_view,
            format,
            size,
            dim: if samples > 1 {
                TexDim::D2Ms
            } else {
                TexDim::D2
            },
            samples,
            screen_sized: false,
        }
    }

    /// The texture a TextureParam names, loaded on first use.
    fn texture(&mut self, fs: &dyn Fs, scene: &Scene, name: &str) -> bool {
        if self.textures.contains_key(name) {
            return true;
        }
        let Some(node) = scene.find("textures", name).cloned() else {
            self.warn(format!("texture {name} not defined"));
            return false;
        };
        let fmt = node.str("format").unwrap_or("default").to_string();
        match node.kind.as_str() {
            "Proc2DTexture" => {
                let d = node.nums("dimensions");
                let (mut w, mut h) = (
                    d.first().copied().unwrap_or(0.0) as u32,
                    d.get(1).copied().unwrap_or(0.0) as u32,
                );
                let screen = (w == 2048 && h == 2048 && name != "ShadowDepthTarget") || w == 0;
                if screen {
                    (w, h) = self.size;
                }
                let samples = 1;
                let Some(f) = tex_format(&fmt) else {
                    self.warn(format!("target format {fmt}"));
                    return false;
                };
                let mut t = self.create_target(name, f, (w, h), samples);
                t.screen_sized = screen;
                self.textures.insert(name.into(), t);
                true
            }
            "3DTexture" => {
                let files: Vec<String> = node
                    .strs("filenames")
                    .iter()
                    .map(|s| scene::norm(s))
                    .collect();
                let mut slices = Vec::new();
                let (mut w, mut h) = (0, 0);
                for f in &files {
                    let Some(bytes) = fs.read(f) else {
                        self.warn(format!("missing volume slice {f}"));
                        return false;
                    };
                    let bytes = nmb::ungzip(&bytes).unwrap_or(bytes);
                    if f.contains(".vol") {
                        // u32 width, height, depth, channels, ?; then texels.
                        let rd = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
                        let (vw, vh, vd, ch) = (rd(0), rd(4), rd(8), rd(12));
                        let data = &bytes[20..];
                        let n = (vw * vh * vd) as usize;
                        let mut out = Vec::with_capacity(n * 4);
                        for i in 0..n {
                            let p = &data[i * ch as usize..(i + 1) * ch as usize];
                            out.extend_from_slice(&[
                                p[0],
                                *p.get(1).unwrap_or(&0),
                                *p.get(2).unwrap_or(&0),
                                *p.get(3).unwrap_or(&255),
                            ]);
                        }
                        (w, h) = (vw, vh);
                        for z in 0..vd as usize {
                            slices.push(
                                out[z * (vw * vh * 4) as usize..(z + 1) * (vw * vh * 4) as usize]
                                    .to_vec(),
                            );
                        }
                        continue;
                    }
                    match image::tga(&bytes) {
                        Ok(i)
                            if i.fmt == Fmt::Rgba8
                                && (slices.is_empty() || (i.width, i.height) == (w, h)) =>
                        {
                            (w, h) = (i.width, i.height);
                            slices.push(i.data[0].clone());
                        }
                        Ok(_) => {
                            self.warn(format!("{f}: slice format"));
                            return false;
                        }
                        Err(e) => {
                            self.warn(format!("{f}: {e}"));
                            return false;
                        }
                    }
                }
                let depth = slices.len() as u32;
                let img = image::Image {
                    fmt: Fmt::Rgba8,
                    width: w,
                    height: h,
                    depth,
                    layers: 1,
                    mips: 1,
                    data: vec![slices.concat()],
                };
                let srgb = fmt == "default";
                let t = self.upload_image(&img, srgb, name);
                self.textures.insert(name.into(), t);
                true
            }
            "2DTexture" | "CubicCrossTexture" => {
                let file = if node.kind == "3DTexture" {
                    node.strs("filenames")
                        .first()
                        .map(|s| s.to_string())
                        .unwrap_or_default()
                } else {
                    node.str("filename").unwrap_or("").to_string()
                };
                let path = scene::norm(&file);
                let Some(bytes) = fs.read(&path) else {
                    self.warn(format!("missing texture file {path} for {name}"));
                    return false;
                };
                let bytes = nmb::ungzip(&bytes).unwrap_or(bytes);
                let img = if path.ends_with(".dds") || path.ends_with(".dds.gz") {
                    image::dds(&bytes)
                } else {
                    image::tga(&bytes)
                };
                let mut img = match img {
                    Ok(i) => i,
                    Err(e) => {
                        self.warn(format!("{path}: {e}"));
                        return false;
                    }
                };
                // `default` reads colour images as sRGB; luminance stays linear (0x5a39d0, 0x542b80).
                let srgb = match fmt.as_str() {
                    "default" => img.fmt.gamma_correctable(),
                    "srgb" | "srgba" | "sdxt1" | "sdxt3" | "sdxt5" => true,
                    _ => false,
                };
                if node.kind == "CubicCrossTexture" {
                    img = image::cross_to_cube(&img);
                }
                if node.num("numMipmaps").unwrap_or(0.0) == 0.0 {
                    image::build_mips(&mut img, srgb);
                }
                let t = self.upload_image(&img, srgb, name);
                self.textures.insert(name.into(), t);
                true
            }
            k => {
                self.warn(format!("texture kind {k} ({name})"));
                false
            }
        }
    }

    fn sampler(&mut self, scene: &Scene, state: &str, compare: bool) -> wgpu::Sampler {
        if let Some(s) = self.samplers.get(&(state.to_string(), compare)) {
            return s.clone();
        }
        let node = scene
            .find("renderParams", state)
            .cloned()
            .or_else(|| builtin(state))
            .unwrap_or_else(|| {
                self.warn(format!("sampler state {state} not defined"));
                builtin("_TextureDefault").unwrap()
            });
        let filt = |f: &str, d| match node.str(f) {
            Some("nearest") | Some("point") => wgpu::FilterMode::Nearest,
            Some("linear") => wgpu::FilterMode::Linear,
            _ => d,
        };
        let mip = match node.str("mipFilter") {
            Some("none") | Some("nearest") => wgpu::MipmapFilterMode::Nearest,
            _ => wgpu::MipmapFilterMode::Linear,
        };
        let no_mips = node.str("mipFilter") == Some("none");
        let wrap = |f: &str| match node.str(f) {
            Some("repeat") => wgpu::AddressMode::Repeat,
            Some("mirror") => wgpu::AddressMode::MirrorRepeat,
            Some("border") => wgpu::AddressMode::ClampToBorder,
            _ => wgpu::AddressMode::ClampToEdge,
        };
        let mut aniso = node.f32_or("anisotropy", 1.0).max(1.0) as u16;
        let (minf, magf) = (
            filt("minFilter", wgpu::FilterMode::Linear),
            filt("magFilter", wgpu::FilterMode::Linear),
        );
        if minf == wgpu::FilterMode::Nearest || magf == wgpu::FilterMode::Nearest || no_mips {
            aniso = 1;
        }
        let border = if self
            .device
            .features()
            .contains(wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER)
        {
            Some(wgpu::SamplerBorderColor::TransparentBlack)
        } else {
            None
        };
        let fix = |m: wgpu::AddressMode| {
            if m == wgpu::AddressMode::ClampToBorder && border.is_none() {
                wgpu::AddressMode::ClampToEdge
            } else {
                m
            }
        };
        let s = self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some(state),
            address_mode_u: fix(wrap("wrapU")),
            address_mode_v: fix(wrap("wrapV")),
            address_mode_w: fix(wrap("wrapW")),
            mag_filter: magf,
            min_filter: minf,
            mipmap_filter: mip,
            lod_min_clamp: 0.0,
            lod_max_clamp: if no_mips { 0.0 } else { 32.0 },
            compare: if compare {
                Some(wgpu::CompareFunction::LessEqual)
            } else {
                None
            },
            anisotropy_clamp: if aniso > 1 && mip == wgpu::MipmapFilterMode::Linear {
                aniso.min(16)
            } else {
                1
            },
            border_color: border,
        });
        self.samplers
            .insert((state.to_string(), compare), s.clone());
        s
    }

    fn mesh(&mut self, scene: &Scene, geometry: &str) -> Option<(usize, usize)> {
        if let Some(&m) = self.mesh_index.get(geometry) {
            return Some(m);
        }
        // Find the mesh holding an index group of this name.
        let mut found: Option<nmb::Mesh> = None;
        for m in scene.meshes.values() {
            if m.name == geometry || m.groups.iter().any(|g| g.name == geometry) {
                found = Some(m.clone());
                break;
            }
        }
        if found.is_none() {
            for g in scene.list("geometries") {
                let m = scene::text_mesh(g);
                if m.name == geometry || m.groups.iter().any(|gr| gr.name == geometry) {
                    found = Some(m);
                    break;
                }
            }
        }
        if found.is_none() && geometry == "_meshQuad" {
            found = Some(mesh_quad());
        }
        let m = found?;
        let mi = self.meshes.len();
        let mut streams = HashMap::new();
        let mut num_verts = 0;
        for a in &m.arrays {
            let bytes: Vec<u8> = match &a.data {
                nmb::ArrayData::F32(v) => bytemuck::cast_slice(v).to_vec(),
                nmb::ArrayData::U32(v) => bytemuck::cast_slice(v).to_vec(),
                nmb::ArrayData::I32(v) => bytemuck::cast_slice(v).to_vec(),
                nmb::ArrayData::U8(v) => v.clone(),
            };
            if a.channel == "a2v.objCoord" {
                num_verts = a.count() as u32;
            }
            if bytes.is_empty() {
                continue;
            }
            let format = vertex_format(a);
            let buf = wgpu::util::DeviceExt::create_buffer_init(
                &self.device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some(&a.channel),
                    contents: &bytes,
                    usage: wgpu::BufferUsages::VERTEX
                        | wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::COPY_DST,
                },
            );
            streams.insert(
                a.channel.clone(),
                Stream {
                    buf,
                    format,
                    stride: format.size(),
                },
            );
        }
        let mut groups = Vec::new();
        let mut names = Vec::new();
        for (gi, g) in m.groups.iter().enumerate() {
            let mut parts = Vec::new();
            for n in &g.nodes {
                let topology = match n.prim {
                    0 => wgpu::PrimitiveTopology::PointList,
                    1 => wgpu::PrimitiveTopology::LineList,
                    2 => wgpu::PrimitiveTopology::LineStrip,
                    5 => wgpu::PrimitiveTopology::TriangleStrip,
                    3 => wgpu::PrimitiveTopology::TriangleList,
                    _ => continue, // patch lists: tessellated separately
                };
                let indices: Vec<u32> = if let Some(c) = n.count {
                    (0..c).collect()
                } else {
                    n.indices.clone()
                };
                if indices.is_empty() {
                    continue;
                }
                let index = wgpu::util::DeviceExt::create_buffer_init(
                    &self.device,
                    &wgpu::util::BufferInitDescriptor {
                        label: Some(&g.name),
                        contents: bytemuck::cast_slice(&indices),
                        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::STORAGE,
                    },
                );
                parts.push(Part {
                    index,
                    count: indices.len() as u32,
                    topology,
                });
            }
            groups.push(parts);
            names.push(g.name.clone());
            self.mesh_index.insert(g.name.clone(), (mi, gi));
        }
        self.mesh_index.entry(m.name.clone()).or_insert((mi, 0));
        self.meshes.push(GpuMesh {
            streams,
            groups,
            group_names: names,
            num_verts,
        });
        self.mesh_index.get(geometry).copied()
    }

    fn shader(&mut self, fs: &dyn Fs, scene: &Scene, name: &str) -> Option<Arc<Shader>> {
        if let Some(s) = self.shaders.get(name) {
            return Some(s.clone());
        }
        let node = scene.find("shaders", name)?;
        let path = format!("{}.bin", scene::norm(node.str("filename")?));
        let Some(bin) = fs.read(&path) else {
            self.warn(format!("missing shader {path}"));
            return None;
        };
        match wgsl::load(&bin) {
            Ok(sh) => {
                let sh = Arc::new(sh);
                self.shaders.insert(name.into(), sh.clone());
                Some(sh)
            }
            Err(e) => {
                self.warn(format!("{path}: {e}"));
                None
            }
        }
    }

    fn shader_src(&self, fs: &dyn Fs, scene: &Scene, name: &str) -> String {
        scene
            .find("shaders", name)
            .and_then(|n| n.str("filename"))
            .and_then(|f| fs.read(&format!("{}.bin", scene::norm(f))))
            .and_then(|b| dxbc::source_from_bin(&b).map(str::to_string))
            .unwrap_or_default()
    }

    fn render_state(&self, scene: &Scene, name: &str) -> Node {
        scene
            .find("renderParams", name)
            .cloned()
            .or_else(|| builtin(name))
            .unwrap_or_default()
    }

    /// Translate and create the shader pair of a RenderSettings node.
    fn program(
        &mut self,
        fs: &dyn Fs,
        scene: &Scene,
        rs: &Node,
        depth_slots: &HashSet<String>,
    ) -> Option<()> {
        if self.programs.contains_key(&rs.name) {
            return Some(());
        }
        let vs_name = rs.str("vertexShader")?.to_string();
        let ps_name = rs.str("fragmentShader").map(str::to_string);
        let vs = self.shader(fs, scene, &vs_name)?;
        let ps = match &ps_name {
            Some(p) => Some(self.shader(fs, scene, p)?),
            None => None,
        };
        let link = wgsl::link(&vs, ps.as_deref());
        let opts = |sh: &Shader| -> HashSet<u32> {
            sh.binds
                .iter()
                .filter(|b| b.ty == 2 && depth_slots.contains(&b.name))
                .map(|b| b.bind)
                .collect()
        };
        let vs_t = match wgsl::translate_full(&vs, &link, 0, &opts(&vs), true) {
            Ok(t) => t,
            Err(e) => {
                self.warn(format!("{vs_name}: {e}"));
                return None;
            }
        };
        let ps_t = match &ps {
            Some(p) => match wgsl::translate_full(p, &link, 1, &opts(p), true) {
                Ok(t) => Some(t),
                Err(e) => {
                    self.warn(format!("{}: {e}", ps_name.clone().unwrap_or_default()));
                    return None;
                }
            },
            None => None,
        };
        let src = self.shader_src(fs, scene, &vs_name);
        let fields = a2v_fields(&src);
        let channels: Vec<String> = vs_t
            .vertex_inputs
            .iter()
            .map(|vi| {
                fields
                    .get(&(vi.name.to_ascii_uppercase(), vi.index))
                    .map(|f| format!("a2v.{f}"))
                    .unwrap_or_else(|| format!("?{}{}", vi.name, vi.index))
            })
            .collect();
        let mk = |t: &wgsl::Translated, label: &str| {
            self.device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(t.wgsl.clone().into()),
                })
        };
        let vsm = mk(&vs_t, &vs_name);
        let psm = ps_t
            .as_ref()
            .map(|t| mk(t, ps_name.as_deref().unwrap_or("")));
        let layout_for = |t: Option<&wgsl::Translated>, vis: wgpu::ShaderStages| {
            let mut entries = Vec::new();
            if let Some(t) = t {
                for r in &t.resources {
                    let ty = match &r.kind {
                        ResKind::Cbuffer { size } => wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(*size as u64),
                        },
                        ResKind::Buffer { .. } => wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        ResKind::Texture { dim, depth, kind } => wgpu::BindingType::Texture {
                            sample_type: if *depth {
                                wgpu::TextureSampleType::Depth
                            } else {
                                match kind {
                                    SampleKind::Float => {
                                        wgpu::TextureSampleType::Float { filterable: true }
                                    }
                                    SampleKind::Sint => wgpu::TextureSampleType::Sint,
                                    SampleKind::Uint => wgpu::TextureSampleType::Uint,
                                }
                            },
                            view_dimension: match dim {
                                TexDim::Cube => wgpu::TextureViewDimension::Cube,
                                TexDim::D3 => wgpu::TextureViewDimension::D3,
                                TexDim::D2Array => wgpu::TextureViewDimension::D2Array,
                                TexDim::CubeArray => wgpu::TextureViewDimension::CubeArray,
                                TexDim::D1 => wgpu::TextureViewDimension::D1,
                                _ => wgpu::TextureViewDimension::D2,
                            },
                            multisampled: *dim == TexDim::D2Ms,
                        },
                        ResKind::Sampler { compare } => wgpu::BindingType::Sampler(if *compare {
                            wgpu::SamplerBindingType::Comparison
                        } else {
                            wgpu::SamplerBindingType::Filtering
                        }),
                    };
                    entries.push(wgpu::BindGroupLayoutEntry {
                        binding: r.binding,
                        visibility: vis,
                        ty,
                        count: None,
                    });
                }
            }
            self.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &entries,
                })
        };
        let l0 = layout_for(Some(&vs_t), wgpu::ShaderStages::VERTEX);
        let l1 = layout_for(ps_t.as_ref(), wgpu::ShaderStages::FRAGMENT);
        let pipe_layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(&rs.name),
                bind_group_layouts: &[Some(&l0), Some(&l1)],
                immediate_size: 0,
            });
        self.programs.insert(
            rs.name.clone(),
            Program {
                vs: vsm,
                ps: psm,
                vs_t,
                ps_t,
                vs_sh: vs,
                ps_sh: ps,
                channels,
                layouts: [l0, l1],
                pipe_layout,
            },
        );
        Some(())
    }

    fn pipeline(&mut self, scene: &Scene, rs: &Node, key: PipeKey) -> usize {
        if let Some(&i) = self.pipe_index.get(&key) {
            return i;
        }
        let cull = self.render_state(scene, rs.str("cullParams").unwrap_or("_CullDefault"));
        let blend = self.render_state(scene, rs.str("blendParams").unwrap_or("_BlendDefault"));
        let depth = self.render_state(scene, rs.str("depthParams").unwrap_or("_DepthDefault"));
        let stencil =
            self.render_state(scene, rs.str("stencilParams").unwrap_or("_StencilDefault"));
        let raster = self.render_state(scene, rs.str("rasterParams").unwrap_or("_RasterDefault"));
        let prog = &self.programs[&key.rs];
        let attrs: Vec<[wgpu::VertexAttribute; 1]> = key
            .vfmts
            .iter()
            .enumerate()
            .map(|(i, f)| {
                [wgpu::VertexAttribute {
                    format: *f,
                    offset: 0,
                    shader_location: i as u32,
                }]
            })
            .collect();
        let vbl: Vec<wgpu::VertexBufferLayout> = attrs
            .iter()
            .map(|a| wgpu::VertexBufferLayout {
                array_stride: a[0].format.size(),
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: a,
            })
            .collect();
        let ccw_front = flag(&cull, "ccwIsFront", true);
        let cull_mode = match cull.str("cullFace").unwrap_or("back") {
            "front" => Some(wgpu::Face::Front),
            "back" => Some(wgpu::Face::Back),
            _ => None,
        };
        let op = |s: Option<&str>| s.and_then(blend_op);
        let comp = |pre: &str| -> Option<wgpu::BlendComponent> {
            let o = op(blend.str(&format!("{pre}BlendOp")))?;
            Some(wgpu::BlendComponent {
                src_factor: blend_factor(blend.str(&format!("{pre}SrcBlend")).unwrap_or("one")),
                dst_factor: blend_factor(blend.str(&format!("{pre}DestBlend")).unwrap_or("zero")),
                operation: o,
            })
        };
        let blend_state = match (comp("color"), comp("alpha")) {
            (None, None) => None,
            (c, a) => {
                // D3D ignores the factors of min/max ops; WebGPU requires them to be One.
                let fix = |mut b: wgpu::BlendComponent| {
                    if matches!(
                        b.operation,
                        wgpu::BlendOperation::Min | wgpu::BlendOperation::Max
                    ) {
                        b.src_factor = wgpu::BlendFactor::One;
                        b.dst_factor = wgpu::BlendFactor::One;
                    }
                    b
                };
                Some(wgpu::BlendState {
                    color: fix(c.unwrap_or(wgpu::BlendComponent::REPLACE)),
                    alpha: fix(a.unwrap_or(wgpu::BlendComponent::REPLACE)),
                })
            }
        };
        // Dual-source blending (only the low-res particle path, inactive here) needs a
        // second blend source the translated shaders don't emit.
        let blend_state = blend_state.filter(|b| {
            ![b.color.src_factor, b.color.dst_factor].iter().any(|f| {
                matches!(
                    f,
                    wgpu::BlendFactor::Src1Alpha | wgpu::BlendFactor::OneMinusSrc1Alpha
                )
            })
        });
        let mut mask = wgpu::ColorWrites::empty();
        for (f, m) in [
            ("redMask", wgpu::ColorWrites::RED),
            ("greenMask", wgpu::ColorWrites::GREEN),
            ("blueMask", wgpu::ColorWrites::BLUE),
            ("alphaMask", wgpu::ColorWrites::ALPHA),
        ] {
            if flag(&blend, f, true) {
                mask |= m;
            }
        }
        let targets: Vec<Option<wgpu::ColorTargetState>> = key
            .colors
            .iter()
            .map(|f| {
                let filterable_blend = !matches!(
                    f,
                    wgpu::TextureFormat::Rg32Float | wgpu::TextureFormat::R32Float
                );
                Some(wgpu::ColorTargetState {
                    format: *f,
                    blend: if filterable_blend { blend_state } else { None },
                    write_mask: mask,
                })
            })
            .collect();
        let depth_stencil = key.depth.map(|f| {
            let test = flag(&depth, "depthTestEnabled", true);
            let st_on = flag(&stencil, "stencilEnabled", false) && f.has_stencil_aspect();
            let face = |pre: &str| wgpu::StencilFaceState {
                compare: compare(stencil.str(&format!("{pre}Func")).unwrap_or("always")),
                fail_op: stencil_op(stencil.str(&format!("{pre}Op")).unwrap_or("keep")),
                depth_fail_op: stencil_op(stencil.str(&format!("{pre}ZFailOp")).unwrap_or("keep")),
                pass_op: stencil_op(stencil.str(&format!("{pre}ZPassOp")).unwrap_or("keep")),
            };
            wgpu::DepthStencilState {
                format: f,
                depth_write_enabled: Some(test && flag(&depth, "depthMask", true)),
                depth_compare: Some(if test {
                    compare(depth.str("depthTestFunc").unwrap_or("less"))
                } else {
                    wgpu::CompareFunction::Always
                }),
                stencil: if st_on {
                    wgpu::StencilState {
                        front: face("stencil"),
                        back: face("stencilBackFace"),
                        read_mask: stencil.f32_or("stencilFuncMask", 255.0) as u32,
                        write_mask: stencil.f32_or("stencilWriteMask", 255.0) as u32,
                    }
                } else {
                    Default::default()
                },
                bias: wgpu::DepthBiasState {
                    constant: depth.f32_or("polygonOffsetBias", 0.0) as i32,
                    slope_scale: depth.f32_or("polygonOffsetScale", 0.0),
                    clamp: 0.0,
                },
            }
        });
        let unclipped = !flag(&depth, "depthClipEnabled", true)
            && self
                .device
                .features()
                .contains(wgpu::Features::DEPTH_CLIP_CONTROL);
        let polygon_mode = match raster.str("drawStyle") {
            Some("line")
                if self
                    .device
                    .features()
                    .contains(wgpu::Features::POLYGON_MODE_LINE) =>
            {
                wgpu::PolygonMode::Line
            }
            _ => wgpu::PolygonMode::Fill,
        };
        let topology = match key.topology {
            0 => wgpu::PrimitiveTopology::PointList,
            1 => wgpu::PrimitiveTopology::LineList,
            2 => wgpu::PrimitiveTopology::LineStrip,
            4 => wgpu::PrimitiveTopology::TriangleStrip,
            _ => wgpu::PrimitiveTopology::TriangleList,
        };
        let strip = matches!(
            topology,
            wgpu::PrimitiveTopology::TriangleStrip | wgpu::PrimitiveTopology::LineStrip
        );
        let p = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(&key.rs),
                layout: Some(&prog.pipe_layout),
                vertex: wgpu::VertexState {
                    module: &prog.vs,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    buffers: &vbl.iter().cloned().map(Some).collect::<Vec<_>>(),
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    strip_index_format: if strip {
                        Some(wgpu::IndexFormat::Uint32)
                    } else {
                        None
                    },
                    front_face: if ccw_front {
                        wgpu::FrontFace::Ccw
                    } else {
                        wgpu::FrontFace::Cw
                    },
                    cull_mode,
                    unclipped_depth: unclipped,
                    polygon_mode,
                    conservative: false,
                },
                depth_stencil,
                multisample: wgpu::MultisampleState {
                    count: key.samples,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                fragment: prog.ps.as_ref().map(|m| wgpu::FragmentState {
                    module: m,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                multiview_mask: None,
                cache: None,
            });
        let i = self.pipelines.len();
        self.pipelines.push(p);
        self.pipe_index.insert(key, i);
        i
    }

    // ---------------------------------------------------------------- params

    fn params<'a>(shape: Option<&'a Node>, shader: Option<&'a Node>, stage: &str) -> Vec<&'a Node> {
        let mut v = Vec::new();
        if let Some(s) = shape {
            v.extend(s.nodes(stage));
        }
        if let Some(s) = shader {
            v.extend(s.nodes("params"));
        }
        v
    }

    fn cb_source(
        &mut self,
        scene: &Scene,
        params: &[&Node],
        sh: &Shader,
        name: &str,
        owner: &str,
        shape_transform: Option<&str>,
        file: &str,
    ) -> usize {
        let desc = sh.cbs.iter().find(|c| c.name == name);
        let (size, vars) = desc
            .map(|d| (d.size, d.vars.clone()))
            .unwrap_or((16, Vec::new()));
        let mut defaults = vec![0u8; size as usize];
        for v in &vars {
            if let Some(d) = &v.default {
                let o = v.offset as usize;
                let n = d.len().min(defaults.len().saturating_sub(o));
                defaults[o..o + n].copy_from_slice(&d[..n]);
            }
        }
        // ConstantBufferRef → shared global buffer.
        for p in params {
            if p.str("paramName") != Some(name) {
                continue;
            }
            if p.kind == "ConstantBufferRef" {
                let target = p.str("referencedNode").unwrap_or(name).to_string();
                let node = scene.find_in("constantBuffers", &target, file).cloned();
                let key = format!(
                    "{}|{target}",
                    node.as_ref().map(Scene::file_of).unwrap_or("")
                );
                if let Some(&i) = self.cb_global.get(&key) {
                    return i;
                }
                let constants = node
                    .map(|n| n.nodes("constants").into_iter().cloned().collect())
                    .unwrap_or_default();
                let i = self.cb_srcs.len();
                self.cb_srcs.push(CbSrc {
                    cb: name.to_string(),
                    size,
                    vars,
                    defaults,
                    constants,
                    shape_transform: None,
                });
                self.cb_global.insert(key, i);
                return i;
            }
            if p.kind == "ConstantBuffer" {
                let constants = p.nodes("constants").into_iter().cloned().collect();
                let i = self.cb_srcs.len();
                self.cb_srcs.push(CbSrc {
                    cb: name.to_string(),
                    size,
                    vars,
                    defaults,
                    constants,
                    shape_transform: shape_transform.map(str::to_string),
                });
                return i;
            }
        }
        // A global buffer of that name, else defaults only.
        if let Some(&i) = self.cb_global.get(name) {
            return i;
        }
        let constants = scene
            .list("constantBuffers")
            .iter()
            .find(|c| c.str("paramName") == Some(name) || c.name == name)
            .map(|n| n.nodes("constants").into_iter().cloned().collect())
            .unwrap_or_default();
        let i = self.cb_srcs.len();
        self.cb_srcs.push(CbSrc {
            cb: name.to_string(),
            size,
            vars,
            defaults,
            constants,
            shape_transform: None,
        });
        self.cb_global.insert(name.into(), i);
        i
    }

    fn pack(&self, src: &CbSrc, fr: &FrameIn, cam: &CamMats, rs_size: (u32, u32)) -> Vec<u8> {
        let mut b = src.defaults.clone();
        let find = |pn: &str| -> Option<(u32, u32, &dxbc::CbVar)> {
            let (base, idx) = match pn.split_once('[') {
                Some((b, rest)) => (b, rest.trim_end_matches(']').parse::<u32>().unwrap_or(0)),
                None => (pn, 0),
            };
            let v = src.vars.iter().find(|v| v.name == base)?;
            let elem = if v.class == 2 || v.class == 3 {
                v.rows as u32 * 16
            } else {
                16
            };
            Some((
                v.offset + idx * elem,
                if v.elems > 0 { elem } else { v.size },
                v,
            ))
        };
        let put = |b: &mut Vec<u8>, off: u32, data: &[f32], max: u32| {
            let n = (data.len() * 4)
                .min(max as usize)
                .min(b.len().saturating_sub(off as usize));
            let bytes: &[u8] = bytemuck::cast_slice(data);
            b[off as usize..off as usize + n].copy_from_slice(&bytes[..n]);
        };
        let vp = cam.proj * cam.view;
        let vp_prev = cam.proj_prev * cam.view_prev;
        for c in &src.constants {
            let Some(pn) = c.str("paramName") else {
                continue;
            };
            let Some((off, size, var)) = find(pn) else {
                continue;
            };
            match c.kind.as_str() {
                "FloatParam" | "IntParam" | "UintParam" => {
                    let mut v = c.nums("value");
                    v.resize(4, 0.0);
                    let mut f = [v[0] as f32, v[1] as f32, v[2] as f32, v[3] as f32];
                    if let Some(o) = fr.floats.get(&format!("{}/{pn}", src.cb)) {
                        f = *o;
                    }
                    if c.kind == "FloatParam" && var.vtype != 2 && var.vtype != 19 {
                        put(&mut b, off, &f, size);
                    } else {
                        let ints: Vec<i32> = f.iter().map(|x| *x as i32).collect();
                        let n = (size as usize)
                            .min(16)
                            .min(b.len().saturating_sub(off as usize));
                        b[off as usize..off as usize + n]
                            .copy_from_slice(&bytemuck::cast_slice(&ints)[..n]);
                    }
                }
                "FloatArrayParam" | "IntArrayParam"
                    if fr.arrays.contains_key(&c.name)
                        || (c.name.is_empty() && fr.arrays.contains_key(pn)) =>
                {
                    let v = fr.arrays.get(&c.name).unwrap_or_else(|| &fr.arrays[pn]);
                    // RDEF sizes arrays as one element here: write the whole array.
                    let room = (b.len() as u32).saturating_sub(off);
                    let n = (v.len() as u32 * 4).min(room.max(size));
                    put(&mut b, off, v, n);
                }
                "FloatArrayParam" => {
                    for (i, t) in c.tuples("value").iter().enumerate() {
                        let f: Vec<f32> = t.iter().map(|x| *x as f32).collect();
                        put(&mut b, off + i as u32 * 16, &f, 16);
                    }
                }
                "TransformParam" => {
                    let tname = c
                        .str("transform")
                        .map(str::to_string)
                        .or(src.shape_transform.clone());
                    let xf = tname
                        .as_deref()
                        .and_then(|t| fr.h.get(t))
                        .map(|i| &fr.h.xf[i]);
                    let world = xf.map(|x| x.world).unwrap_or(Mat4::IDENTITY);
                    let prev = xf.map(|x| x.world_prev).unwrap_or(Mat4::IDENTITY);
                    let bind = xf.map(|x| x.bind_inv).unwrap_or(Mat4::IDENTITY);
                    let win = Mat4::from_cols(
                        Vec4::new(0.5, 0.0, 0.0, 0.0),
                        Vec4::new(0.0, -0.5, 0.0, 0.0),
                        Vec4::new(0.0, 0.0, 1.0, 0.0),
                        Vec4::new(0.5, 0.5, 0.0, 1.0),
                    );
                    let m = match c.str("map").unwrap_or("xform") {
                        "xform" => world,
                        "xform_prev" => prev,
                        "xform_bind" => bind.inverse(),
                        "xform_skin" => world * bind,
                        "xform_skin_prev" => prev * bind,
                        "view" => cam.view,
                        "proj" => cam.proj,
                        "view_prev" => cam.view_prev,
                        "proj_prev" => cam.proj_prev,
                        "view_proj" => vp,
                        "view_proj_prev" => vp_prev,
                        "view_proj_win" => win * vp,
                        "proj_inv" => cam.proj.inverse(),
                        "view_inv" => cam.view.inverse(),
                        "view_proj_inv" => vp.inverse(),
                        "xform_view" => cam.view * world,
                        "xform_view_proj" => vp * world,
                        "xform_inv" => world.inverse(),
                        m => {
                            log::debug!("transform map {m}");
                            Mat4::IDENTITY
                        }
                    };
                    put(&mut b, off, &mat_rows(&m), size.max(64));
                }
                "MiscParam" => {
                    let v: [f32; 4] = match c.str("param").unwrap_or("") {
                        "time" => [fr.time as f32, 0.0, 0.0, 0.0],
                        "camWorldPos" => [cam.pos.x, cam.pos.y, cam.pos.z, 1.0],
                        "camWorldDir" | "camWorldVec" => [cam.dir.x, cam.dir.y, cam.dir.z, 1.0],
                        "camWorldRightVec" => [cam.right.x, cam.right.y, cam.right.z, 0.0],
                        "camWorldUpVec" => [cam.up.x, cam.up.y, cam.up.z, 0.0],
                        "camNearFar" => [
                            cam.near,
                            cam.far,
                            cam.far - cam.near,
                            1.0 / (cam.far - cam.near),
                        ],
                        "camFov" => {
                            let f2 = cam.fov / cam.aspect;
                            [cam.fov, f2, (cam.fov * 0.5).tan(), (f2 * 0.5).tan()]
                        }
                        "random" => {
                            let mut r = self.random;
                            let mut next = || {
                                r = r.wrapping_mul(214013).wrapping_add(2531011);
                                ((r >> 16) & 0x7fff) as f32 / 32767.0
                            };
                            [next(), next(), next(), next()]
                        }
                        "viewportDim" => {
                            let (w, h) = (rs_size.0 as f32, rs_size.1 as f32);
                            [w, h, 1.0 / w, 1.0 / h]
                        }
                        "textureDim" => {
                            let t = c.str("referencedObject").and_then(|n| self.textures.get(n));
                            let (w, h) = t
                                .map(|t| (t.size.0 as f32, t.size.1 as f32))
                                .unwrap_or((1.0, 1.0));
                            [w, h, 1.0 / w, 1.0 / h]
                        }
                        // `0x5cf0c0` case 0xc: n, 2n, 3n, 4n of the referenced mesh.
                        "meshNumVerts" => {
                            let n = c
                                .str("referencedObject")
                                .and_then(|g| self.mesh_index.get(g))
                                .map(|&(mi, _)| self.meshes[mi].num_verts as f32)
                                .unwrap_or(0.0);
                            [n, 2.0 * n, 3.0 * n, 4.0 * n]
                        }
                        _ => [0.0; 4],
                    };
                    put(&mut b, off, &v, size);
                }
                _ => {}
            }
        }
        // Values the application sets (sled state, colour correction), by "cbuffer/variable".
        for v in &src.vars {
            if let Some(val) = fr.floats.get(&format!("{}/{}", src.cb, v.name)) {
                let n = (v.size as usize)
                    .min(16)
                    .min(b.len().saturating_sub(v.offset as usize));
                b[v.offset as usize..v.offset as usize + n]
                    .copy_from_slice(&bytemuck::cast_slice(val)[..n]);
            }
        }
        b
    }

    // ---------------------------------------------------------------- setup

    /// Build every pass's draw list (textures, programs, pipelines, bind groups).
    pub fn build(&mut self, fs: &dyn Fs, scene: &Scene, h: &Hierarchy, tess: bool) {
        let passes = scene.list("renderPasses").to_vec();
        // Index shapes and groups by name.
        let mut shapes: HashMap<String, Vec<Node>> = HashMap::new();
        fn stamp(n: &Node, file: &str) -> Node {
            let mut c = n.clone();
            if c.str("__file").is_none() {
                c.fields
                    .push(("__file".into(), vec![Item::Str(file.to_string())]));
            }
            // Nested shapes carry their file too.
            for (_, items) in &mut c.fields {
                for it in items.iter_mut() {
                    if let Item::List(l) = it {
                        for t in l.iter_mut() {
                            for x in t.iter_mut() {
                                if let Item::Node(b) = x {
                                    **b = stamp(b, file);
                                }
                            }
                        }
                    }
                }
            }
            c
        }
        fn collect(n: &Node, out: &mut HashMap<String, Vec<Node>>) {
            out.entry(n.name.clone()).or_default().push(n.clone());
            if n.kind == "ShapeGroup" || n.kind == "ShapeLOD" {
                for c in n.nodes("children") {
                    collect(c, out);
                }
            }
        }
        for s in scene.list("shapes") {
            let s = stamp(s, Scene::file_of(s));
            collect(&s, &mut shapes);
        }
        for (pi, p) in passes.iter().enumerate() {
            let colors: Vec<String> = p
                .strs("colorTargets")
                .iter()
                .map(|s| s.to_string())
                .collect();
            let depth = p.strs("depthTarget").first().map(|s| s.to_string());
            for t in colors.iter().chain(depth.iter()) {
                self.texture(fs, scene, t);
            }
            let present = flag(p, "present", false) && colors.is_empty();
            let color_fmts: Vec<wgpu::TextureFormat> = if present {
                vec![self.surface_format]
            } else {
                colors
                    .iter()
                    .filter_map(|c| self.textures.get(c).map(|t| t.format))
                    .collect()
            };
            let depth_fmt = match &depth {
                Some(d) => self.textures.get(d).map(|t| t.format),
                None if present => Some(wgpu::TextureFormat::Depth24PlusStencil8),
                None => None,
            };
            let mut plan = PassPlan {
                name: p.name.clone(),
                colors: colors.clone(),
                depth: depth.clone(),
                clear_color: flag(p, "clearsColor", false).then(|| {
                    let c = p.nums("clearColor");
                    let g = |i: usize| c.get(i).copied().unwrap_or(0.0);
                    wgpu::Color {
                        r: g(0),
                        g: g(1),
                        b: g(2),
                        a: g(3),
                    }
                }),
                clear_depth: flag(p, "clearsDepth", false).then(|| p.f32_or("clearDepth", 1.0)),
                clear_stencil: flag(p, "clearsStencil", false)
                    .then(|| p.f32_or("clearStencil", 0.0) as u32),
                camera: p.str("camera").unwrap_or("").to_string(),
                draws: Vec::new(),
                present,
                active: flag(p, "active", true),
            };
            // Resolve shape references (ShapeRefGroup children name shapes or groups).
            let mut list: Vec<Node> = Vec::new();
            let mut seen = HashSet::new();
            fn expand(
                name: &str,
                shapes: &HashMap<String, Vec<Node>>,
                out: &mut Vec<Node>,
                seen: &mut HashSet<String>,
                depth: u32,
            ) {
                let Some(nodes) = shapes.get(name) else {
                    return;
                };
                for n in nodes {
                    match n.kind.as_str() {
                        "Shape" => {
                            if seen.insert(n.name.clone()) {
                                out.push(n.clone());
                            }
                        }
                        "ShapeRefGroup" if depth < 8 => {
                            if flag(n, "visible", true) {
                                for c in n.strs("children") {
                                    expand(c, shapes, out, seen, depth + 1);
                                }
                            }
                        }
                        "ShapeGroup" | "ShapeLOD" => {
                            if flag(n, "visible", true) {
                                for c in n.nodes("children") {
                                    if c.kind == "Shape" {
                                        if seen.insert(c.name.clone()) {
                                            out.push(c.clone());
                                        }
                                    } else {
                                        expand(&c.name, shapes, out, seen, depth + 1);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            for s in p.strs("shapes") {
                expand(s, &shapes, &mut list, &mut seen, 0);
            }
            for shape in &list {
                let topos: Vec<wgpu::PrimitiveTopology> = {
                    let geo = shape.str("geometry").unwrap_or("");
                    match self.mesh(scene, geo) {
                        Some((mi, gi)) => {
                            let g = if self.meshes[mi].groups[gi].is_empty() {
                                0
                            } else {
                                gi
                            };
                            let mut t: Vec<_> = self.meshes[mi].groups[g]
                                .iter()
                                .map(|p| p.topology)
                                .collect();
                            t.dedup();
                            t.sort_by_key(|t| *t as u32);
                            t.dedup();
                            t
                        }
                        None => vec![wgpu::PrimitiveTopology::TriangleList],
                    }
                };
                for topo in topos {
                    if let Some(d) =
                        self.build_draw(fs, scene, h, shape, &color_fmts, depth_fmt, pi, tess, topo)
                    {
                        plan.draws.push(d);
                    }
                }
            }
            self.passes.push(plan);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_draw(
        &mut self,
        fs: &dyn Fs,
        scene: &Scene,
        h: &Hierarchy,
        shape: &Node,
        colors: &[wgpu::TextureFormat],
        depth: Option<wgpu::TextureFormat>,
        pass: usize,
        tess: bool,
        topo: wgpu::PrimitiveTopology,
    ) -> Option<Draw> {
        // Shapes whose transform is created at run time are not drawn by the pass.
        if let Some(t) = shape.str("transform") {
            if h.get(t).is_none() {
                return None;
            }
        }
        if shape.name.contains("DoNotDraw") {
            return None; // 0x4282a0
        }
        let mut rs_name = shape.str("renderSettings")?.to_string();
        let geometry = shape.str("geometry")?.to_string();
        let (mi, mut gi) = match self.mesh(scene, &geometry) {
            Some(m) => m,
            None => {
                self.warn(format!("geometry {geometry} not found ({})", shape.name));
                return None;
            }
        };
        // Tessellated terrain (`0x4251d0`, `0x425890`): draw the mesh's first index group
        // with the untessellated settings until the tessellator runs.
        if self.meshes[mi].groups[gi].is_empty() {
            gi = 0;
            if shape.name.starts_with("tr:terrain") && !tess {
                rs_name = "rs_terrain_1_".into();
            }
        }
        let file = Scene::file_of(shape).to_string();
        let rs = scene.find_in("renderSettings", &rs_name, &file)?.clone();
        // Which texture params are bound to depth textures.
        let mut depth_slots = HashSet::new();
        let vs_node = rs
            .str("vertexShader")
            .and_then(|n| scene.find("shaders", n))
            .cloned();
        let ps_node = rs
            .str("fragmentShader")
            .and_then(|n| scene.find("shaders", n))
            .cloned();
        for p in Self::params(Some(shape), vs_node.as_ref(), "vShaderParams")
            .into_iter()
            .chain(Self::params(Some(shape), ps_node.as_ref(), "fShaderParams"))
        {
            if p.kind == "TextureParam" {
                if let (Some(pn), Some(t)) = (p.str("paramName"), p.str("texture")) {
                    self.texture(fs, scene, t);
                    if self
                        .textures
                        .get(t)
                        .map(|t| is_depth(t.format))
                        .unwrap_or(false)
                    {
                        depth_slots.insert(pn.to_string());
                    }
                }
            }
        }
        let prog_key = format!(
            "{rs_name}|{}",
            depth_slots.iter().cloned().collect::<Vec<_>>().join(",")
        );
        if !self.programs.contains_key(&prog_key) {
            let mut rs2 = rs.clone();
            rs2.name = prog_key.clone();
            self.program(fs, scene, &rs2, &depth_slots)?;
        }
        let parts: Vec<usize> = (0..self.meshes[mi].groups[gi].len())
            .filter(|&k| self.meshes[mi].groups[gi][k].topology == topo)
            .collect();
        if parts.is_empty() {
            return None;
        }
        let topology = match topo {
            wgpu::PrimitiveTopology::PointList => 0,
            wgpu::PrimitiveTopology::LineList => 1,
            wgpu::PrimitiveTopology::LineStrip => 2,
            wgpu::PrimitiveTopology::TriangleStrip => 4,
            _ => 3,
        };
        let channels = self.programs[&prog_key].channels.clone();
        let mut vfmts = Vec::new();
        let mut vbufs = Vec::new();
        for (i, ch) in channels.iter().enumerate() {
            let vi = &self.programs[&prog_key].vs_t.vertex_inputs[i];
            match self.meshes[mi].streams.get(ch) {
                Some(s) => {
                    vfmts.push(s.format);
                    vbufs.push((mi, ch.clone()));
                }
                None => {
                    // Missing channel: zeros of the declared type.
                    use wgpu::VertexFormat as V;
                    vfmts.push(match (vi.ctype, vi.ncomp) {
                        (2, _) => V::Sint32,
                        (1, _) => V::Uint32,
                        (_, 1) => V::Float32,
                        (_, 2) => V::Float32x2,
                        (_, 3) => V::Float32x3,
                        _ => V::Float32x4,
                    });
                    vbufs.push((usize::MAX, ch.clone()));
                }
            }
        }
        let samples = 1;
        let key = PipeKey {
            rs: prog_key.clone(),
            colors: colors.to_vec(),
            depth,
            samples,
            topology,
            vfmts: vfmts.clone(),
        };
        let mut rs_for_pipe = rs.clone();
        rs_for_pipe.name = prog_key.clone();
        let pipe = self.pipeline(scene, &rs_for_pipe, key);
        // Bind groups.
        let mut groups = Vec::new();
        for stage in 0..2 {
            let (t, sh, snode, pname) = {
                let p = &self.programs[&prog_key];
                if stage == 0 {
                    (
                        Some(p.vs_t.clone()),
                        Some(p.vs_sh.clone()),
                        vs_node.clone(),
                        "vShaderParams",
                    )
                } else {
                    (
                        p.ps_t.clone(),
                        p.ps_sh.clone(),
                        ps_node.clone(),
                        "fShaderParams",
                    )
                }
            };
            let params: Vec<Node> = Self::params(Some(shape), snode.as_ref(), pname)
                .into_iter()
                .cloned()
                .collect();
            let pref: Vec<&Node> = params.iter().collect();
            let mut entries_data: Vec<(u32, Res)> = Vec::new();
            if let (Some(t), Some(sh)) = (t, sh) {
                for r in &t.resources {
                    match &r.kind {
                        ResKind::Cbuffer { .. } => {
                            let src = self.cb_source(
                                scene,
                                &pref,
                                &sh,
                                &r.name,
                                &shape.name,
                                shape.str("transform"),
                                &file,
                            );
                            let key = (src, pass);
                            if !self.cb_insts.contains_key(&key) {
                                let size = self.cb_srcs[src].size.max(16) as usize;
                                let inst = self.alloc_cb(size.div_ceil(16) * 16);
                                self.cb_insts.insert(key, inst);
                            }
                            entries_data.push((r.binding, Res::Cb(key)));
                        }
                        ResKind::Texture { .. } | ResKind::Buffer { .. } => {
                            let tex = pref
                                .iter()
                                .find(|p| {
                                    matches!(p.kind.as_str(), "TextureParam" | "BufferParam")
                                        && p.str("paramName") == Some(r.name.as_str())
                                })
                                .and_then(|p| p.str("texture").or(p.str("geometry")))
                                .map(str::to_string);
                            if let ResKind::Buffer { .. } = r.kind {
                                // BufferParam: a geometry channel read by vertex id.
                                let bp = pref
                                    .iter()
                                    .find(|p| {
                                        p.kind == "BufferParam"
                                            && p.str("paramName") == Some(r.name.as_str())
                                    })
                                    .map(|p| {
                                        (
                                            p.str("geometry").unwrap_or("").to_string(),
                                            p.str("channelName").unwrap_or("").to_string(),
                                        )
                                    });
                                let found = bp.and_then(|(g, ch)| {
                                    self.mesh(scene, &g).map(|(mi, _)| (mi, ch))
                                });
                                match found {
                                    Some((mi, ch)) if self.meshes[mi].streams.contains_key(&ch) => {
                                        entries_data.push((r.binding, Res::Stream(mi, ch)))
                                    }
                                    _ => entries_data.push((r.binding, Res::Storage)),
                                }
                                continue;
                            }
                            match tex {
                                Some(t) if self.texture(fs, scene, &t) => {
                                    entries_data.push((r.binding, Res::Tex(t)))
                                }
                                _ => {
                                    self.warn(format!("{}: no texture for {}", shape.name, r.name));
                                    entries_data.push((r.binding, Res::Dummy(r.kind.clone())));
                                }
                            }
                        }
                        ResKind::Sampler { compare } => {
                            let state = pref
                                .iter()
                                .find(|p| {
                                    p.kind == "SamplerParam"
                                        && p.str("paramName") == Some(r.name.as_str())
                                })
                                .and_then(|p| p.str("samplerState"))
                                .unwrap_or(&r.name)
                                .to_string();
                            let s = self.sampler(scene, &state, *compare);
                            entries_data.push((r.binding, Res::Sampler(s)));
                        }
                    }
                }
            }
            let layout = &self.programs[&prog_key].layouts[stage];
            let dummies: Vec<(u32, wgpu::TextureView, Option<wgpu::Buffer>)> = entries_data
                .iter()
                .filter_map(|(b, r)| match r {
                    Res::Dummy(k) => Some((*b, self.dummy_view(k), None)),
                    Res::Storage => Some((
                        *b,
                        self.dummy_view(&ResKind::Texture {
                            dim: TexDim::D2,
                            depth: false,
                            kind: SampleKind::Float,
                        }),
                        Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("dummy storage"),
                            size: 1 << 16,
                            usage: wgpu::BufferUsages::STORAGE,
                            mapped_at_creation: false,
                        })),
                    )),
                    _ => None,
                })
                .collect();
            let mut entries = Vec::new();
            for (b, r) in &entries_data {
                let resource = match r {
                    Res::Cb(k) => {
                        let c = &self.cb_insts[k];
                        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.cb_blocks[c.block].buf,
                            offset: c.offset as u64,
                            size: wgpu::BufferSize::new(c.size as u64),
                        })
                    }
                    Res::Tex(t) => {
                        wgpu::BindingResource::TextureView(&self.textures[t].sample_view)
                    }
                    Res::Sampler(s) => wgpu::BindingResource::Sampler(s),
                    Res::Dummy(_) => wgpu::BindingResource::TextureView(
                        &dummies.iter().find(|d| d.0 == *b).unwrap().1,
                    ),
                    Res::Stream(mi, ch) => self.meshes[*mi].streams[ch].buf.as_entire_binding(),
                    Res::Storage => dummies
                        .iter()
                        .find(|d| d.0 == *b)
                        .unwrap()
                        .2
                        .as_ref()
                        .unwrap()
                        .as_entire_binding(),
                };
                entries.push(wgpu::BindGroupEntry {
                    binding: *b,
                    resource,
                });
            }
            #[cfg(not(target_arch = "wasm32"))]
            let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(&shape.name),
                layout,
                entries: &entries,
            });
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(e) = pollster::block_on(scope.pop()) {
                let msg = format!("{}: {e}", shape.name);
                self.warn(msg);
                return None;
            }
            groups.push(bg);
        }
        let center = shape
            .vec::<3>("sphereCenter")
            .map(Vec3::from)
            .unwrap_or(Vec3::ZERO);
        let transform = shape.str("transform").and_then(|t| h.get(t));
        let groups: [wgpu::BindGroup; 2] = groups.try_into().ok()?;
        Some(Draw {
            shape: shape.name.clone(),
            transform,
            pipe,
            groups,
            vbufs,
            mesh: mi,
            group: gi,
            parts,
            instances: shape.num("numInstances").unwrap_or(1.0).max(1.0) as u32,
            sort_set: shape.num("sortSet").unwrap_or(0.0) as i32,
            sort_type: match shape.str("sortType").unwrap_or("none") {
                "front_to_back" => 1,
                "back_to_front" => 2,
                _ => 0,
            },
            center,
        })
    }

    fn dummy_view(&self, k: &ResKind) -> wgpu::TextureView {
        let (dim, depth, kind) = match k {
            ResKind::Texture { dim, depth, kind } => (*dim, *depth, *kind),
            _ => (TexDim::D2, false, SampleKind::Float),
        };
        let format = if depth {
            wgpu::TextureFormat::Depth32Float
        } else {
            match kind {
                SampleKind::Float => wgpu::TextureFormat::Rgba8Unorm,
                SampleKind::Sint => wgpu::TextureFormat::Rgba32Sint,
                SampleKind::Uint => wgpu::TextureFormat::Rgba32Uint,
            }
        };
        let layers = if dim == TexDim::Cube { 6 } else { 1 };
        let t = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dummy"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: if dim == TexDim::D2Ms { 4 } else { 1 },
            dimension: if dim == TexDim::D3 {
                wgpu::TextureDimension::D3
            } else {
                wgpu::TextureDimension::D2
            },
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | if dim == TexDim::D2Ms {
                    wgpu::TextureUsages::RENDER_ATTACHMENT
                } else {
                    wgpu::TextureUsages::empty()
                },
            view_formats: &[],
        });
        t.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(match dim {
                TexDim::Cube => wgpu::TextureViewDimension::Cube,
                TexDim::D3 => wgpu::TextureViewDimension::D3,
                _ => wgpu::TextureViewDimension::D2,
            }),
            ..Default::default()
        })
    }

    // ---------------------------------------------------------------- frame

    /// Room for a constant buffer of `size` bytes in a shared block.
    fn alloc_cb(&mut self, size: usize) -> CbInst {
        let align = self.device.limits().min_uniform_buffer_offset_alignment as usize;
        let fits = |b: &CbBlock| b.used.next_multiple_of(align) + size <= b.data.len();
        if !self.cb_blocks.last().is_some_and(fits) {
            let len = CB_BLOCK.max(size);
            self.cb_blocks.push(CbBlock {
                buf: self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("constants"),
                    size: len as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                data: vec![0; len],
                used: 0,
            });
        }
        let block = self.cb_blocks.len() - 1;
        let b = &mut self.cb_blocks[block];
        let offset = b.used.next_multiple_of(align);
        b.used = offset + size;
        CbInst {
            block,
            offset,
            size,
        }
    }

    /// Overwrite the start of a mesh stream (run-time data such as particles).
    /// A buffer the application fills, bound wherever a `BufferParam` names this
    /// geometry and channel (the debris systems create theirs in code, `0x4c6270`).
    /// Call before `build`.
    pub fn add_stream(&mut self, geometry: &str, channel: &str, bytes: u64) {
        let mi = match self.mesh_index.get(geometry) {
            Some(&(mi, _)) => mi,
            None => {
                let mi = self.meshes.len();
                self.meshes.push(GpuMesh {
                    streams: HashMap::new(),
                    groups: Vec::new(),
                    group_names: Vec::new(),
                    num_verts: 0,
                });
                self.mesh_index.insert(geometry.to_string(), (mi, 0));
                mi
            }
        };
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(channel),
            size: bytes.max(16),
            usage: wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let format = wgpu::VertexFormat::Float32x4;
        self.meshes[mi].streams.insert(
            channel.to_string(),
            Stream {
                buf,
                format,
                stride: format.size(),
            },
        );
    }

    pub fn write_stream(&self, geometry: &str, channel: &str, data: &[u8]) {
        let Some(&(mi, _)) = self.mesh_index.get(geometry) else {
            return;
        };
        if let Some(st) = self.meshes[mi].streams.get(channel) {
            let n = (data.len() as u64).min(st.buf.size()) as usize & !3;
            if n > 0 {
                self.queue.write_buffer(&st.buf, 0, &data[..n]);
            }
        }
    }

    pub fn shape_names(&self) -> Vec<String> {
        self.passes
            .iter()
            .flat_map(|p| p.draws.iter().map(|d| d.shape.clone()))
            .collect()
    }

    pub fn summary(&self) -> String {
        let mut s = String::new();
        for p in &self.passes {
            s += &format!(
                "{} active={} draws={} colors={:?} depth={:?}\n",
                p.name,
                p.active,
                p.draws.len(),
                p.colors,
                p.depth
            );
        }
        s
    }

    pub fn render(
        &mut self,
        fr: &FrameIn,
        target: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
    ) {
        self.random = self.random.wrapping_mul(1103515245).wrapping_add(12345);
        // Fill constant buffers per pass.
        let mut blocks = std::mem::take(&mut self.cb_blocks);
        for ((src, pass), inst) in &self.cb_insts {
            let p = &self.passes[*pass];
            let cam = fr.cams.get(&p.camera).copied().unwrap_or_default();
            let size = p
                .colors
                .first()
                .or(p.depth.as_ref())
                .and_then(|t| self.textures.get(t))
                .map(|t| t.size)
                .unwrap_or(self.size);
            let data = self.pack(&self.cb_srcs[*src], fr, &cam, size);
            let slot = &mut blocks[inst.block].data[inst.offset..inst.offset + inst.size];
            let n = data.len().min(slot.len());
            slot[..n].copy_from_slice(&data[..n]);
            slot[n..].fill(0);
        }
        for b in &blocks {
            self.queue.write_buffer(&b.buf, 0, &b.data[..b.used]);
        }
        self.cb_blocks = blocks;
        let mut enc = self.device.create_command_encoder(&Default::default());
        for p in &self.passes {
            if !p.active {
                continue;
            }
            let cam = fr.cams.get(&p.camera).copied().unwrap_or_default();
            let color_views: Vec<&wgpu::TextureView> = if p.present {
                vec![target]
            } else {
                p.colors
                    .iter()
                    .filter_map(|c| self.textures.get(c).map(|t| &t.view))
                    .collect()
            };
            let dview = match &p.depth {
                Some(d) => self.textures.get(d).map(|t| (&t.view, t.format)),
                None if p.present => Some((depth_view, wgpu::TextureFormat::Depth24PlusStencil8)),
                None => None,
            };
            let atts: Vec<Option<wgpu::RenderPassColorAttachment>> = color_views
                .iter()
                .map(|v| {
                    Some(wgpu::RenderPassColorAttachment {
                        view: v,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: p
                                .clear_color
                                .map(wgpu::LoadOp::Clear)
                                .unwrap_or(wgpu::LoadOp::Load),
                            store: wgpu::StoreOp::Store,
                        },
                    })
                })
                .collect();
            let ds = dview.map(|(v, f)| wgpu::RenderPassDepthStencilAttachment {
                view: v,
                depth_ops: Some(wgpu::Operations {
                    load: p
                        .clear_depth
                        .map(wgpu::LoadOp::Clear)
                        .unwrap_or(wgpu::LoadOp::Load),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: f.has_stencil_aspect().then(|| wgpu::Operations {
                    load: p
                        .clear_stencil
                        .map(wgpu::LoadOp::Clear)
                        .unwrap_or(wgpu::LoadOp::Load),
                    store: wgpu::StoreOp::Store,
                }),
            });
            let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(&p.name),
                color_attachments: &atts,
                depth_stencil_attachment: ds,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            // Sort: by sortSet, then type (front to back / insertion / back to front).
            let mut order: Vec<usize> = (0..p.draws.len()).collect();
            let dist = |d: &Draw| {
                let w = d
                    .transform
                    .map(|t| fr.h.xf[t].world)
                    .unwrap_or(Mat4::IDENTITY);
                let c = w.transform_point3(d.center);
                (c - cam.pos).dot(cam.dir)
            };
            order.sort_by(|&a, &b| {
                let (da, db) = (&p.draws[a], &p.draws[b]);
                da.sort_set.cmp(&db.sort_set).then_with(|| {
                    let rank = |t: u8| match t {
                        1 => 0,
                        0 => 1,
                        _ => 2,
                    };
                    rank(da.sort_type)
                        .cmp(&rank(db.sort_type))
                        .then_with(|| match da.sort_type {
                            1 => dist(da)
                                .partial_cmp(&dist(db))
                                .unwrap_or(std::cmp::Ordering::Equal),
                            2 => dist(db)
                                .partial_cmp(&dist(da))
                                .unwrap_or(std::cmp::Ordering::Equal),
                            _ => a.cmp(&b),
                        })
                })
            });
            for i in order {
                let d = &p.draws[i];
                if fr.hidden.contains(&d.shape) {
                    continue;
                }
                rp.set_pipeline(&self.pipelines[d.pipe]);
                rp.set_bind_group(0, &d.groups[0], &[]);
                rp.set_bind_group(1, &d.groups[1], &[]);
                for (slot, (mi, ch)) in d.vbufs.iter().enumerate() {
                    if *mi == usize::MAX {
                        rp.set_vertex_buffer(slot as u32, self.zero_vb.slice(..));
                    } else {
                        rp.set_vertex_buffer(
                            slot as u32,
                            self.meshes[*mi].streams[ch].buf.slice(..),
                        );
                    }
                }
                let mesh = &self.meshes[d.mesh];
                let instances = self
                    .instance_counts
                    .get(&d.shape)
                    .copied()
                    .unwrap_or(d.instances);
                if instances == 0 {
                    continue;
                }
                for &k in &d.parts {
                    let part = &mesh.groups[d.group][k];
                    rp.set_index_buffer(part.index.slice(..), wgpu::IndexFormat::Uint32);
                    rp.draw_indexed(0..part.count, 0, 0..instances);
                }
            }
        }
        self.queue.submit([enc.finish()]);
    }
}

enum Res {
    Stream(usize, String),
    Cb((usize, usize)),
    Tex(String),
    Sampler(wgpu::Sampler),
    Dummy(ResKind),
    Storage,
}

/// The built-in `_meshQuad` (`0x5de930`): corners at ±1 in xy, UVs 0..1, a 4-index strip.
fn mesh_quad() -> nmb::Mesh {
    let mut m = nmb::Mesh {
        name: "_meshQuad".into(),
        ..Default::default()
    };
    m.arrays.push(nmb::Array {
        kind: 0,
        channel: "a2v.objCoord".into(),
        comps: 3,
        data: nmb::ArrayData::F32(vec![
            -1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 1.0, 0.0, 1.0, -1.0, 0.0,
        ]),
    });
    m.arrays.push(nmb::Array {
        kind: 0,
        channel: "a2v.tex".into(),
        comps: 2,
        data: nmb::ArrayData::F32(vec![0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0]),
    });
    m.groups.push(nmb::IndexGroup {
        name: "_meshQuad".into(),
        nodes: vec![nmb::IndexNode {
            prim: 5,
            indices: vec![0, 2, 1, 3],
            count: None,
        }],
    });
    m
}
