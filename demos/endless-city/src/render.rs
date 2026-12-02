use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Mat4, Quat, Vec3, Vec4};
use wgpu::util::DeviceExt;

use crate::{
    Error,
    assets::{Assets, Image},
    city::{BLOCK_SIZE, City, District},
    dds::DetailMaps,
    geometry::{Mesh, Vertex},
    gui::Gui,
    metrics::{Hud, Metrics},
    simulation::{Navigation, Simulation},
    ssao::{AoParameters, Occlusion},
    tessellation::{MAX_JOBS, TessInputs, Tessellation},
    traffic::{Boxes, Traffic},
};

const MATERIAL_BUFFER: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
// startup.txt sets g_overrideShadowmapSize 4096 for sunShadowmap.
const SHADOW_SIZE: u32 = 4096;
// g_shadowCamForwardBias in startup.txt and g_shadowCamGranularity's default.
const SHADOW_FORWARD_BIAS: f32 = 100.0;
const SHADOW_GRANULARITY: f32 = 1.0;
// 0x140387cb0 sizes SunCamShape to 1.5 times the largest LSystem extent
// (minExtents -178 -5 -178, maxExtents 180 180 180), on all six planes.
const SHADOW_HALF_EXTENT: f32 = 1.5 * 358.0;
// lsystem.nma minExtents and maxExtents.
const LSYSTEM_MIN: Vec3 = Vec3::new(-178.0, -5.0, -178.0);
const LSYSTEM_MAX: Vec3 = Vec3::new(180.0, 180.0, 180.0);
// SunCamShape_ShadowCamOrienterParams/direction and g_DirLightShadow0Params/direction.
const SUN_DIRECTION: Vec3 = Vec3::new(1.0, -1.0, 1.0);
const STREAM_RADIUS: i32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Frame {
    view_proj: [f32; 16],
    inverse_view_proj: [f32; 16],
    eye_time: [f32; 4],
    direction_day: [f32; 4],
    settings: [f32; 4],
    fog: [f32; 4],
    night_fog: [f32; 4],
    day_fog: [f32; 4],
    night_tint: [f32; 4],
    day_tint: [f32; 4],
    gamma: [f32; 4],
    vignette: [f32; 4],
    focus: [f32; 4],
    view_proj_prev: [f32; 16],
    motion: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    model: [f32; 16],
    color: [f32; 4],
    flags: [f32; 4],
    block: [f32; 2],
    _padding: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Light {
    position: [f32; 4],
    color: [f32; 4],
    attenuation: [f32; 4],
    sprite: [f32; 4],
    axis: [f32; 4],
    cone: [f32; 4],
    volume: [f32; 4],
    noise_scale: [f32; 4],
    noise_speed: [f32; 4],
}

struct GpuMesh {
    buffer: wgpu::Buffer,
    count: u32,
}

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub sim: Simulation,
    city: City,
    districts: HashMap<IVec2, District>,
    boxes: HashMap<IVec2, Boxes>,
    traffic: Traffic,
    parts: Vec<GpuMesh>,
    tessellation: Tessellation,
    tess_city_pipeline: wgpu::RenderPipeline,
    flat_city_pipeline: wgpu::RenderPipeline,
    flat_shadow_pipeline: wgpu::RenderPipeline,
    tess_wire_pipeline: wgpu::RenderPipeline,
    tess_shadow_pipeline: wgpu::RenderPipeline,
    tess_resources: TessInputs,
    instances: wgpu::Buffer,
    lights: wgpu::Buffer,
    frame: wgpu::Buffer,
    atmosphere: [[f32; 4]; 5],
    vignette: [f32; 4],
    focus: [f32; 4],
    motion: [f32; 4],
    view_proj_prev: Option<Mat4>,
    shadow_proj: wgpu::Buffer,
    resources: wgpu::BindGroup,
    detail_group: Option<wgpu::BindGroup>,
    detail_maps: Option<DetailMaps>,
    shading_base: wgpu::BindGroup,
    shading_pipeline: wgpu::RenderPipeline,
    occlusion: Occlusion,
    shadow_sampler: wgpu::Sampler,
    atmosphere_pipeline: wgpu::RenderPipeline,
    atmosphere_layout: wgpu::BindGroupLayout,
    atmosphere_resources: wgpu::BindGroup,
    city_pipeline: wgpu::RenderPipeline,
    smoke_pipeline: wgpu::RenderPipeline,
    lights_pipeline: wgpu::RenderPipeline,
    sprites_pipeline: wgpu::RenderPipeline,
    lights_layout: wgpu::BindGroupLayout,
    lights_resources: wgpu::BindGroup,
    light_styles: LightStyles,
    fog_noise: wgpu::TextureView,
    repeat: wgpu::Sampler,
    shadow_pipeline: wgpu::RenderPipeline,
    shadow: wgpu::TextureView,
    post: Post,
    hud: Hud,
    gui: Gui,
    /// Window pixels per original GUI pixel (the display scale factor).
    pub ui_scale: f32,
    size: (u32, u32),
    audio_levels: [f32; 5],
    srgb: bool,
}

fn floater_position(world: Vec3, material: i32, time: f32) -> Vec3 {
    let id = material & 255;
    if id < 32 {
        return world;
    }
    let phase = (world.x + world.z) * 0.0025 + std::f32::consts::FRAC_PI_2 * ((id >> 5) - 1) as f32;
    let t = 0.1 * time + phase;
    world
        + Vec3::new(
            2.5 * ((t * 1.25 + 1.0).sin() + (t * 0.55).sin()),
            5.0 * (t * 0.5).sin(),
            2.5 * ((t * 0.35 + 2.0).sin() + (t * 0.95).sin()),
        )
}

struct LightStyles {
    day: [[f32; 4]; 4],
    night: [[f32; 4]; 4],
    flicker: [[f32; 4]; 4],
    atten: [[f32; 4]; 4],
    spheres: [[f32; 4]; 4],
    spheres_night: [[f32; 4]; 4],
    sprites: [[f32; 4]; 4],
    sprites_night: [[f32; 4]; 4],
    sprite_fade: [[f32; 4]; 4],
    sprite_fade_night: [[f32; 4]; 4],
    sprite_depth_soften: f32,
    spots_day: [SpotStyle; 4],
    spots_night: [SpotStyle; 4],
    spot_noise_scale: [[f32; 4]; 4],
    spot_noise_speed: [[f32; 4]; 4],
    spot_noise_taps: [[f32; 4]; 4],
}

struct SpotStyle {
    color: Vec4,
    attenuation: Vec4,
    movement: Vec4,
    cone: Vec4,
    volume: Vec4,
    volume_attenuation: Vec4,
}

fn light_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    frame: &wgpu::Buffer,
    post: &Post,
    fog_noise: &wgpu::TextureView,
    repeat: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Deferred light resources"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&post.depth),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&post.normal),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&post.surface),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(fog_noise),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::Sampler(repeat),
            },
        ],
    })
}

struct Post {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    noise: wgpu::TextureView,
    resources: wgpu::BindGroup,
    scene: wgpu::TextureView,
    depth: wgpu::TextureView,
    normal: wgpu::TextureView,
    surface: wgpu::TextureView,
    overlays: wgpu::TextureView,
    sprites: wgpu::TextureView,
}

fn atmosphere_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    post: &Post,
    ao: &wgpu::TextureView,
    shadow: &wgpu::TextureView,
    shadow_sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let textures = [
        (0, shadow),
        (2, &post.depth),
        (3, &post.overlays),
        (4, &post.normal),
        (5, &post.surface),
        (6, ao),
        (10, &post.sprites),
    ];
    let mut entries: Vec<_> = textures
        .iter()
        .map(|&(binding, view)| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        })
        .collect();
    entries.push(wgpu::BindGroupEntry {
        binding: 1,
        resource: wgpu::BindingResource::Sampler(shadow_sampler),
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Deferred shading and atmosphere inputs"),
        layout,
        entries: &entries,
    })
}

fn half_size(size: (u32, u32)) -> (u32, u32) {
    (size.0.div_ceil(2), size.1.div_ceil(2))
}

pub(crate) fn render_target(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
    size: (u32, u32),
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

impl Post {
    fn new(
        device: &wgpu::Device,
        frame: &wgpu::Buffer,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        noise: wgpu::TextureView,
        repeat: &wgpu::Sampler,
    ) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            ty,
            visibility: wgpu::ShaderStages::FRAGMENT,
            count: None,
        };
        let sample = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Screen-space postprocess"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    sample(wgpu::TextureSampleType::Float { filterable: true }),
                ),
                entry(2, sample(wgpu::TextureSampleType::Depth)),
                entry(
                    3,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    4,
                    sample(wgpu::TextureSampleType::Float { filterable: true }),
                ),
                entry(
                    5,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = pipeline_layout(device, &[&layout]);
        let shader = device.create_shader_module(wgpu::include_wgsl!("../shaders/post.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Ambient occlusion and antialiasing"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("post_vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("post_fs"),
                targets: &[Some(format.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let (scene, depth, resources) =
            Self::targets(device, frame, &layout, &sampler, size, &noise, repeat);
        Self {
            layout,
            pipeline,
            sampler,
            noise,
            resources,
            scene,
            depth,
            normal: render_target(device, "G-buffer normal", MATERIAL_BUFFER, size),
            surface: render_target(device, "G-buffer material", MATERIAL_BUFFER, size),
            overlays: render_target(device, "Spotlight beams", COLOR, size),
            sprites: render_target(
                device,
                "Half-resolution point sprites",
                COLOR,
                half_size(size),
            ),
        }
    }

    fn targets(
        device: &wgpu::Device,
        frame: &wgpu::Buffer,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        size: (u32, u32),
        noise: &wgpu::TextureView,
        repeat: &wgpu::Sampler,
    ) -> (wgpu::TextureView, wgpu::TextureView, wgpu::BindGroup) {
        let scene = render_target(device, "Scene color", COLOR, size);
        let depth = depth_texture(device, "Scene depth", size, true);
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout,
            entries: &[
                entry(0, frame.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&scene)),
                entry(2, wgpu::BindingResource::TextureView(&depth)),
                entry(3, wgpu::BindingResource::Sampler(sampler)),
                entry(4, wgpu::BindingResource::TextureView(noise)),
                entry(5, wgpu::BindingResource::Sampler(repeat)),
            ],
        });
        (scene, depth, group)
    }
}

pub async fn device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), Error> {
    Ok(adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("Endless City"),
            required_features: adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC,
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        })
        .await?)
}

fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn depth_texture(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    sampled: bool,
) -> wgpu::TextureView {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
    if sampled {
        usage |= wgpu::TextureUsages::TEXTURE_BINDING;
    }
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn downsample(image: &Image, rgb_values: &[f32; 256], srgb: bool) -> Image {
    let width = (image.width / 2).max(1);
    let height = (image.height / 2).max(1);
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let x2 = (x * 2 + 1).min(image.width - 1);
            let y2 = (y * 2 + 1).min(image.height - 1);
            let offsets = [(x * 2, y * 2), (x2, y * 2), (x * 2, y2), (x2, y2)]
                .map(|(x, y)| ((y * image.width + x) * 4) as usize);
            for channel in 0..4 {
                let samples = offsets.map(|i| image.data[i + channel] as usize);
                let mut value = samples.iter().map(|&v| v as f32).sum::<f32>() * (0.25 / 255.0);
                if srgb && channel < 3 {
                    let linear = samples.iter().map(|&v| rgb_values[v]).sum::<f32>() * 0.25;
                    value = if linear <= 0.0031308 {
                        12.92 * linear
                    } else {
                        1.055 * linear.powf(1.0 / 2.4) - 0.055
                    };
                }
                data.push((value * 255.0).round() as u8);
            }
        }
    }
    Image {
        width,
        height,
        data,
    }
}

fn texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    images: Vec<Image>,
    dimension: wgpu::TextureViewDimension,
    srgb: bool,
) -> Result<wgpu::TextureView, Error> {
    let first = images.first().ok_or("Empty texture array")?;
    let size = wgpu::Extent3d {
        width: first.width,
        height: first.height,
        depth_or_array_layers: images.len() as u32,
    };
    // Cube lookups in the source shaders always select level zero.
    let mip_count = if dimension == wgpu::TextureViewDimension::Cube {
        1
    } else {
        size.width.max(size.height).ilog2() + 1
    };
    let rgb_values = std::array::from_fn(|value| {
        let srgb = value as f32 / 255.0;
        if srgb <= 0.04045 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    });
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: mip_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        },
        view_formats: &[],
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    });
    for (layer, mut image) in images.into_iter().enumerate() {
        if image.width != size.width || image.height != size.height {
            return Err(format!("Inconsistent image sizes: {label}").into());
        }
        for mip_level in 0..mip_count {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &image.data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(image.width * 4),
                    rows_per_image: Some(image.height),
                },
                wgpu::Extent3d {
                    width: image.width,
                    height: image.height,
                    depth_or_array_layers: 1,
                },
            );
            if mip_level + 1 < mip_count {
                image = downsample(&image, &rgb_values, srgb);
            }
        }
    }
    Ok(texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(dimension),
        ..Default::default()
    }))
}

fn fog_volume(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bytes: &[u8],
) -> Result<wgpu::TextureView, Error> {
    let mut input = crate::assets::Reader::new(bytes);
    let size = wgpu::Extent3d {
        width: input.u32()?,
        height: input.u32()?,
        depth_or_array_layers: input.u32()?,
    };
    input.tag(1)?;
    input.tag(1)?;
    if size
        != (wgpu::Extent3d {
            width: 32,
            height: 8,
            depth_or_array_layers: 32,
        })
        || input.remaining() != 8192
    {
        return Err("Unexpected atmosphere volume layout".into());
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Original fog noise volume"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        input.take(8192)?,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width),
            rows_per_image: Some(size.height),
        },
        size,
    );
    Ok(texture.create_view(&Default::default()))
}

fn geometry(device: &wgpu::Device, mesh: &Mesh) -> GpuMesh {
    let vertices = mesh.triangles();
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("L-system part"),
        contents: bytemuck::cast_slice(&vertices),
        usage: wgpu::BufferUsages::VERTEX,
    });
    GpuMesh {
        buffer,
        count: vertices.len() as u32,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Materials {
    tint: [[f32; 4]; 32],
    color_uv: [[f32; 4]; 32],
    spec_uv: [[f32; 4]; 32],
    spec: [[f32; 4]; 32],
    options: [[f32; 4]; 32],
    detail: [[f32; 4]; 32],
    ambient_inside_day: [[f32; 4]; 4],
    ambient_inside_night: [[f32; 4]; 4],
    ambient_outside_day: [[f32; 4]; 4],
    ambient_outside_night: [[f32; 4]; 4],
    reflect_inside_day: [[f32; 4]; 4],
    reflect_inside_night: [[f32; 4]; 4],
    reflect_outside_day: [[f32; 4]; 4],
    reflect_outside_night: [[f32; 4]; 4],
    contrast: [[f32; 4]; 4],
    fresnel_reflection: [[f32; 4]; 4],
    ambient_mix: [[f32; 4]; 4],
    reflect_speckle: [[f32; 4]; 4],
    reflect_ao_size: [f32; 4],
    sun_diffuse_day: [f32; 4],
    sun_diffuse_night: [f32; 4],
    sun_ambient_day: [f32; 4],
    sun_ambient_night: [f32; 4],
    sun_grade_day: [f32; 4],
    sun_grade_night: [f32; 4],
    sun_spec: [[f32; 4]; 4],
    sun_spec_max: [[f32; 4]; 4],
    sun_controls: [[f32; 4]; 4],
    sun_shadow: [f32; 4],
    fog_variation: [f32; 4],
    fog_features: [f32; 4],
    grunge_height: [f32; 4],
    speckle_scale_bias: [f32; 4],
    under_day: [f32; 4],
    under_night: [f32; 4],
    sun_filter: [f32; 4],
}

fn sliders(
    assets: &Assets,
) -> Result<
    (
        [[f32; 4]; 5],
        Materials,
        LightStyles,
        [f32; 4],
        [f32; 4],
        AoParameters,
        [f32; 2],
        [f32; 4],
    ),
    Error,
> {
    let text = std::str::from_utf8(assets.get("models/basesliders_global_params.txt")?)?;
    let local = std::str::from_utf8(assets.get("models/basesliders_fs_params.txt")?)?;
    let rows: HashMap<_, [f32; 4]> = text
        .lines()
        .chain(local.lines())
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let key = words.next()?;
            Some((
                key,
                [
                    words.next()?.parse().ok()?,
                    words.next()?.parse().ok()?,
                    words.next()?.parse().ok()?,
                    words.next()?.parse().ok()?,
                ],
            ))
        })
        .collect();
    let get = |name: &str| {
        rows.get(name)
            .copied()
            .ok_or_else(|| format!("Missing slider {name}"))
    };
    let fill = |field| {
        std::array::from_fn(|i| {
            rows.get(format!("g_grungeParams/{field}[{i}]").as_str())
                .copied()
                .unwrap_or_default()
        })
    };
    let group = |prefix: &str, field: &str| -> [[f32; 4]; 4] {
        std::array::from_fn(|i| {
            rows.get(format!("{prefix}{}Params/{field}", i + 1).as_str())
                .copied()
                .unwrap_or_default()
        })
    };
    let ambient = |name| group("g_AmbientCubeMaterial", name);
    let sun_mat = |name| group("g_DirLightShadowMaterial", name);
    let ambient_at = |name, i: usize| ambient(name)[i][0];
    let sun_at = |name, i: usize| sun_mat(name)[i][0];
    let sun = |name| get(format!("g_DirLightShadow0Params/{name}").as_str());
    let atmos = |name| get(format!("g_atmosphere/{name}").as_str()).map(|data| data[0]);
    let glow = |suffix: &str| -> Result<[f32; 4], Error> {
        let param = |name| {
            get(format!("g_atmosphere/underGlow{name}{suffix}").as_str()).map(|data| data[0])
        };
        Ok([
            param("Height")?,
            param("Brightness")?,
            param("SurroundAmt")?,
            param("SurroundPow")?,
        ])
    };
    let atmosphere = [
        [
            get("g_atmosphere/fogDist")?[0],
            get("g_atmosphere/fogPow")?[0],
            get("g_atmosphere/groundFogHeight")?[0],
            get("g_atmosphere/groundFogPow")?[0],
        ],
        get("g_atmosphere/fogColorNight")?,
        get("g_atmosphere/fogColor")?,
        get("g_atmosphere/skyColorNight")?,
        get("g_atmosphere/skyColorDay")?,
    ];
    let materials = Materials {
        tint: fill("g_grungeTintColor"),
        color_uv: fill("g_grungeScaleTransColor"),
        spec_uv: fill("g_grungeScaleTransSpec"),
        spec: fill("g_grungeTintSpec"),
        options: fill("g_grungeOptions"),
        detail: fill("g_grungeDetailAmt"),
        ambient_inside_day: ambient("ambientCubeColor_day"),
        ambient_inside_night: ambient("ambientCubeColor_night"),
        ambient_outside_day: ambient("ambientCubeColorOutside_day"),
        ambient_outside_night: ambient("ambientCubeColorOutside_night"),
        reflect_inside_day: ambient("reflectCubeColor_day"),
        reflect_inside_night: ambient("reflectCubeColor_night"),
        reflect_outside_day: ambient("reflectCubeColorOutside_day"),
        reflect_outside_night: ambient("reflectCubeColorOutside_night"),
        contrast: ambient("overallContrast"),
        fresnel_reflection: std::array::from_fn(|i| {
            [
                ambient("fresnelExp")[i][0],
                ambient("fresnelExp")[i][1],
                ambient_at("reflectAmount", i),
                ambient_at("shinyAmount", i),
            ]
        }),
        ambient_mix: std::array::from_fn(|i| {
            [
                ambient_at("ambientDiffTexAmt", i),
                ambient_at("reflectDiffTexAmt", i),
                ambient_at("ambientAO", i),
                ambient_at("reflectAO", i),
            ]
        }),
        reflect_speckle: ambient("speckle"),
        reflect_ao_size: std::array::from_fn(|i| ambient_at("lightSize", i)),
        sun_diffuse_day: sun("lightColor_day")?,
        sun_diffuse_night: sun("lightColor_night")?,
        sun_ambient_day: sun("ambientColor_day")?,
        sun_ambient_night: sun("ambientColor_night")?,
        sun_grade_day: sun("dayColorMult")?,
        sun_grade_night: sun("nightColorMult")?,
        sun_spec: sun_mat("specColor"),
        sun_spec_max: sun_mat("specColorMax"),
        sun_controls: std::array::from_fn(|i| {
            [
                sun_at("lightSize", i),
                sun_mat("speckle")[i][0],
                sun_mat("speckle")[i][1],
                sun_at("surfaceColorSpecAmt", i),
            ]
        }),
        sun_shadow: [
            sun("bias")?[0],
            sun("mipSpecFade")?[0],
            sun("edgeFade")?[0],
            sun("edgeFade")?[1],
        ],
        fog_variation: [
            atmos("fogColorVariationAmt")?,
            atmos("fogColorVariationScale")?,
            atmos("fogColorVariationSpeed")?,
            atmos("sunAmt")?,
        ],
        fog_features: [
            atmos("groundFogFeatureScale")?,
            atmos("groundFogFeatureContrast")?,
            atmos("groundFogRiseSpeed")?,
            atmos("skyFovMult")?,
        ],
        grunge_height: [atmos("grungeHeight")?, atmos("grungeMax")?, 0.0, 0.0],
        speckle_scale_bias: {
            let scale = get("writeGbufferTexNormalTess_f/speckleScale")?;
            [
                scale[0],
                scale[1],
                get("writeGbufferTexNormalTess_f/normalBias")?[0],
                0.0,
            ]
        },
        under_day: glow("")?,
        under_night: glow("Night")?,
        sun_filter: [sun("spread")?[0], 0.0, 0.0, 0.0],
    };
    let vignette = [
        get("g_ppParams/vignetteAmt")?[0],
        get("g_ppParams/vignetteFalloff")?[0],
        get("g_ppParams/vignetteRadius")?[0],
        get("g_ppParams/noiseAmt")?[0],
    ];
    let focus = [
        get("g_ppParams/focalDistance")?[0],
        get("g_ppParams/depthOfField")?[0],
        get("g_ppParams/blurSize")?[0],
        get("g_ppParams/fxaa_edge_sensitivity")?[0],
    ];
    // post_startup.txt runs `slider g_ppParams/velocityScale 0.4` after the
    // saved sliders load; _worldMoveOffset stays zero.
    let motion = [
        0.4,
        get("g_ppParams/maxBlur")?[0],
        get("g_ppParams/numMotionBlurTaps")?[0],
        0.0,
    ];
    let indexed = |field| {
        std::array::from_fn(|i| {
            rows.get(format!("{field}[{i}]").as_str())
                .copied()
                .unwrap_or_default()
        })
    };
    let spotlight = |suffix: &str| {
        std::array::from_fn(|i| {
            let param = |name| {
                Vec4::from(rows[format!("g_SpotLightParams{suffix}/{name}{suffix}[{i}]").as_str()])
            };
            SpotStyle {
                color: param("lightColorsAndSizes"),
                attenuation: param("attenParams"),
                movement: param("movementXYSpeed"),
                cone: param("outerInnerFalloffAndSize"),
                volume: param("volumeScalePow"),
                volume_attenuation: param("volAttenParams"),
            }
        })
    };
    Ok((
        atmosphere,
        materials,
        LightStyles {
            day: indexed("g_PointLightParams/lightColorsAndSizes"),
            night: indexed("g_PointLightParamsNight/lightColorsAndSizesNight"),
            flicker: indexed("g_PointLightParams/flickerFreqDurationYspeed"),
            atten: indexed("g_PointLightParams/attenParams"),
            spheres: indexed("g_PointLightParams/sphereScale"),
            spheres_night: indexed("g_PointLightParamsNight/sphereScaleNight"),
            sprites: indexed("g_PointLightParams/dotAmtSizeOffsetThresh"),
            sprites_night: indexed("g_PointLightParamsNight/dotAmtSizeOffsetThreshNight"),
            sprite_fade: indexed("g_PointLightParams/dotPowerHeightFadeLevelSharpnessMin"),
            sprite_fade_night: indexed(
                "g_PointLightParamsNight/dotPowerHeightFadeLevelSharpnessMinNight",
            ),
            sprite_depth_soften: get("pointLightSprite_f/depthEdgeSoften")?[0],
            spots_day: spotlight(""),
            spots_night: spotlight("Night"),
            spot_noise_scale: indexed("g_SpotLightParamsCommon/noiseScaleAndPow"),
            spot_noise_speed: indexed("g_SpotLightParamsCommon/noiseSpeedAndStepSize"),
            spot_noise_taps: indexed("g_SpotLightParamsCommon/maxNoiseTaps"),
        },
        vignette,
        focus,
        AoParameters {
            rays: [
                get("g_ssaoParams/samples")?[0],
                get("g_ssaoParams/radius")?[0],
                get("g_ssaoParams/normalInfluenceOnRays")?[0],
                get("g_ssaoParams/maxProjSpaceRayLength")?[0],
            ],
            amount: get("g_ssaoParams/amt")?,
            blur: [
                get("g_ssaoBlurParams/blurRadius")?[0],
                get("g_ssaoBlurParams/blurEdgeThreshold")?[0],
                get("g_ssaoBlurParams/blurEdgeThreshold")?[1],
                get("g_ssaoParams/fakeExtraContrast")?[0],
            ],
            samples: AoParameters::samples(assets)?,
        },
        [
            get("g_tessCB/tessEdgeLengthScale")?[0],
            get("g_tessCB/tessMaxFactor")?[0],
        ],
        motion,
    ))
}

fn pipeline_layout(
    device: &wgpu::Device,
    bind_group_layouts: &[&wgpu::BindGroupLayout],
) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Endless City pipeline layout"),
        bind_group_layouts: &bind_group_layouts
            .iter()
            .copied()
            .map(Some)
            .collect::<Vec<_>>(),
        immediate_size: 0,
    })
}

impl Renderer {
    pub fn new(
        device: wgpu::Device,
        queue: wgpu::Queue,
        assets: Assets,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> Result<Self, Error> {
        let city = City::read(&assets)?;
        let cube = |prefix: &str| {
            let faces = (0..6)
                .map(|i| assets.image(&format!("{prefix}/{i}.png")))
                .collect::<Result<_, _>>()?;
            texture(
                &device,
                &queue,
                prefix,
                faces,
                wgpu::TextureViewDimension::Cube,
                true,
            )
        };
        let night_sky = cube("city_skymap_dusk01_render")?;
        let day_sky = cube("city_skymap_day01_render")?;
        let night_diffuse = cube("city_skymap_dusk01_diffuse")?;
        let day_diffuse = cube("city_skymap_day01_diffuse")?;
        let night_specular = cube("city_skymap_dusk01_spec40")?;
        let day_specular = cube("city_skymap_day01_spec40")?;
        let map_array = |suffix| {
            let maps = city
                .map_names
                .iter()
                .map(|name| assets.image(&format!("{name}_{suffix}")))
                .collect::<Result<_, _>>()?;
            texture(
                &device,
                &queue,
                suffix,
                maps,
                wgpu::TextureViewDimension::D2Array,
                false,
            )
        };
        let detail_maps = if device
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        {
            Some(DetailMaps::new(&device, &queue, &assets, &city.map_names)?)
        } else {
            None
        };
        let [normal_maps, displacement] = if let Some(detail) = &detail_maps {
            detail.views(false)
        } else {
            [map_array("norm")?, map_array("disp")?]
        };
        let tiles = (0..3)
            .map(|i| assets.image(&format!("citytexture_0{i}.png")))
            .collect::<Result<_, _>>()?;
        let tiles = texture(
            &device,
            &queue,
            "City materials",
            tiles,
            wgpu::TextureViewDimension::D2Array,
            true,
        )?;
        let car_map = texture(
            &device,
            &queue,
            "Traffic",
            vec![assets.image("car_color.png")?],
            wgpu::TextureViewDimension::D2,
            true,
        )?;
        let cloud = texture(
            &device,
            &queue,
            "Smoke",
            vec![assets.image("cloud.png")?],
            wgpu::TextureViewDimension::D2,
            false,
        )?;
        let noise_image = assets.image("noise.png")?;
        let speckle = texture(
            &device,
            &queue,
            "Material speckle",
            vec![noise_image.clone()],
            wgpu::TextureViewDimension::D2,
            true,
        )?;
        let noise = texture(
            &device,
            &queue,
            "City noise",
            vec![noise_image],
            wgpu::TextureViewDimension::D2,
            false,
        )?;
        let fog_noise = fog_volume(&device, &queue, assets.get("noisevolume1.vol")?)?;
        let (atmosphere, materials, light_styles, vignette, focus, ao, tess, motion) =
            sliders(&assets)?;
        let tessellation = Tessellation::new(&device, &city.parts, tess[0], tess[1].min(18.0))?;
        let materials = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Original material settings"),
            contents: bytemuck::bytes_of(&materials),
            usage: wgpu::BufferUsages::UNIFORM,
        });

        let mut parts: Vec<_> = city
            .parts
            .iter()
            .map(|part| geometry(&device, &part.mesh))
            .collect();
        let ground = Mesh {
            vertices: [[-1., 0., -1.], [1., 0., -1.], [-1., 0., 1.], [1., 0., 1.]]
                .map(|position| Vertex {
                    position,
                    normal: [0.0, 1.0, 0.0],
                    ..Vertex::default()
                })
                .to_vec(),
            indices: vec![0, 2, 1, 1, 2, 3],
        };
        parts.push(geometry(&device, &ground));

        let frame = buffer(
            &device,
            "Camera",
            size_of::<Frame>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let shadow_proj = buffer(&device, "Sun camera", 64, wgpu::BufferUsages::UNIFORM);
        let sampler = |address| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: address,
                address_mode_v: address,
                address_mode_w: address,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,
                ..Default::default()
            })
        };
        let repeat = sampler(wgpu::AddressMode::Repeat);
        let clamp = sampler(wgpu::AddressMode::ClampToEdge);
        let compare = device.create_sampler(&wgpu::SamplerDescriptor {
            compare: Some(wgpu::CompareFunction::LessEqual),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shadow = depth_texture(&device, "Sun shadow", (SHADOW_SIZE, SHADOW_SIZE), true);
        let hud = Hud::new(&device, format, &tessellation.budget);
        let gui = Gui::new(&device, &queue, format, &assets);
        let post = Post::new(&device, &frame, format, size, noise.clone(), &repeat);
        let occlusion = Occlusion::new(&device, &ao, &frame, &post.depth, &post.normal, size);
        let visible = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let layout_entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: visible,
            ty,
            count: None,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let sampled = |view_dimension| wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension,
            multisampled: false,
        };
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let texture_layout = [
            layout_entry(0, uniform),
            layout_entry(1, filtering),
            layout_entry(2, filtering),
            layout_entry(3, sampled(wgpu::TextureViewDimension::D2Array)),
            layout_entry(4, sampled(wgpu::TextureViewDimension::D2Array)),
            layout_entry(5, sampled(wgpu::TextureViewDimension::D2Array)),
            layout_entry(6, sampled(wgpu::TextureViewDimension::Cube)),
            layout_entry(7, sampled(wgpu::TextureViewDimension::Cube)),
            layout_entry(8, sampled(wgpu::TextureViewDimension::D2)),
            layout_entry(9, sampled(wgpu::TextureViewDimension::D2)),
            layout_entry(10, uniform),
            layout_entry(11, uniform),
            layout_entry(12, sampled(wgpu::TextureViewDimension::Cube)),
            layout_entry(13, sampled(wgpu::TextureViewDimension::Cube)),
            layout_entry(14, sampled(wgpu::TextureViewDimension::Cube)),
            layout_entry(15, sampled(wgpu::TextureViewDimension::Cube)),
            layout_entry(16, sampled(wgpu::TextureViewDimension::D2)),
            layout_entry(17, sampled(wgpu::TextureViewDimension::D3)),
            layout_entry(18, sampled(wgpu::TextureViewDimension::D2)),
        ];
        let shade_binding = |binding| matches!(binding, 0..=2 | 6..=7 | 10..=17);
        let mesh_binding = |binding| matches!(binding, 0..=1 | 3..=5 | 8..=11 | 18);
        let make_layout = |label, include: fn(u32) -> bool| {
            let entries: Vec<_> = texture_layout
                .iter()
                .filter(|binding| include(binding.binding))
                .cloned()
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            })
        };
        let layout = make_layout("City geometry inputs", mesh_binding);
        let shading_layout = make_layout("City shading inputs", shade_binding);
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let bind_resources = |normal_maps: &wgpu::TextureView,
                              displacement: &wgpu::TextureView,
                              layout: &wgpu::BindGroupLayout,
                              include: fn(u32) -> bool| {
            let entries = [
                entry(0, frame.as_entire_binding()),
                entry(1, wgpu::BindingResource::Sampler(&repeat)),
                entry(2, wgpu::BindingResource::Sampler(&clamp)),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(normal_maps),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(displacement),
                },
                entry(5, wgpu::BindingResource::TextureView(&tiles)),
                entry(6, wgpu::BindingResource::TextureView(&night_sky)),
                entry(7, wgpu::BindingResource::TextureView(&day_sky)),
                entry(8, wgpu::BindingResource::TextureView(&car_map)),
                entry(9, wgpu::BindingResource::TextureView(&cloud)),
                entry(10, shadow_proj.as_entire_binding()),
                entry(11, materials.as_entire_binding()),
                entry(12, wgpu::BindingResource::TextureView(&night_diffuse)),
                entry(13, wgpu::BindingResource::TextureView(&day_diffuse)),
                entry(14, wgpu::BindingResource::TextureView(&night_specular)),
                entry(15, wgpu::BindingResource::TextureView(&day_specular)),
                entry(16, wgpu::BindingResource::TextureView(&noise)),
                entry(17, wgpu::BindingResource::TextureView(&fog_noise)),
                entry(18, wgpu::BindingResource::TextureView(&speckle)),
            ];
            let entries: Vec<_> = entries
                .into_iter()
                .filter(|entry| include(entry.binding))
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("City inputs"),
                layout,
                entries: &entries,
            })
        };
        let resources = bind_resources(&normal_maps, &displacement, &layout, mesh_binding);
        let shading_base =
            bind_resources(&normal_maps, &displacement, &shading_layout, shade_binding);
        let detail_group = detail_maps.as_ref().map(|detail| {
            let [normals, displacement] = detail.views(true);
            bind_resources(&normals, &displacement, &layout, mesh_binding)
        });
        let base_pipeline_layout = pipeline_layout(&device, &[&layout]);
        let tess_layout = pipeline_layout(&device, &[&layout, &tessellation.draw_layout]);
        let tess_vertex = [Some(wgpu::VertexBufferLayout {
            array_stride: 8,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Uint32x2],
        })];
        let shader = device.create_shader_module(wgpu::include_wgsl!("../shaders/city.wgsl"));
        let mesh_layout = [
            wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x3],
            },
            wgpu::VertexBufferLayout {
                array_stride: size_of::<Instance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                    7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Float32x2],
            },
        ];
        let mesh_layout = mesh_layout.map(Some);
        let light_layout = [wgpu::VertexBufferLayout {
            array_stride: size_of::<Light>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
                4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 8 => Float32x4],
        }];
        let light_layout = light_layout.map(Some);
        let pipeline = |label,
                        layout,
                        vs,
                        fragment: Option<(&str, Option<wgpu::BlendState>)>,
                        buffers,
                        write: bool,
                        compare,
                        bias| {
            let mut targets = vec![Some(wgpu::ColorTargetState {
                format: COLOR,
                blend: fragment.and_then(|f| f.1),
                write_mask: wgpu::ColorWrites::ALL,
            })];
            if fragment.is_some_and(|(fs, _)| fs == "city_fs") {
                targets = vec![Some(MATERIAL_BUFFER.into()), Some(MATERIAL_BUFFER.into())];
            }
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    buffers,
                    compilation_options: Default::default(),
                },
                fragment: fragment.map(|(fs, _)| wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    targets: &targets,
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias,
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let depth_sample = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let atmosphere_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Atmosphere resources"),
            entries: &[
                layout_entry(0, depth_sample),
                layout_entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                ),
                layout_entry(2, depth_sample),
                layout_entry(3, sampled(wgpu::TextureViewDimension::D2)),
                layout_entry(4, sampled(wgpu::TextureViewDimension::D2)),
                layout_entry(5, sampled(wgpu::TextureViewDimension::D2)),
                layout_entry(6, sampled(wgpu::TextureViewDimension::D2)),
                layout_entry(10, sampled(wgpu::TextureViewDimension::D2)),
            ],
        });
        let atmosphere_resources = atmosphere_group(
            &device,
            &atmosphere_layout,
            &post,
            occlusion.view(),
            &shadow,
            &compare,
        );
        let fullscreen_pipeline = |entry, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout(
                    &device,
                    &[&shading_layout, &atmosphere_layout],
                )),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("sky_vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: blend,
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let shading_pipeline = fullscreen_pipeline("shade_fs", None);
        let atmosphere_pipeline = fullscreen_pipeline(
            "atmosphere_fs",
            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        );
        let city_pipeline = pipeline(
            "City",
            &base_pipeline_layout,
            "city_vs",
            Some(("city_fs", None)),
            &mesh_layout,
            true,
            wgpu::CompareFunction::Less,
            Default::default(),
        );
        let tess_city_pipeline = pipeline(
            "Tessellated city",
            &tess_layout,
            "city_tess_vs",
            Some(("city_fs", None)),
            &tess_vertex,
            true,
            wgpu::CompareFunction::Less,
            Default::default(),
        );
        let flat_city_pipeline = pipeline(
            "City, displaced corners",
            &base_pipeline_layout,
            "city_flat_vs",
            Some(("city_fs", None)),
            &mesh_layout,
            true,
            wgpu::CompareFunction::Less,
            Default::default(),
        );
        let tess_wire_layout = pipeline_layout(&device, &[&layout, &tessellation.wire_layout]);
        let tess_wire_pipeline = pipeline(
            "Tessellated city in wireframe",
            &tess_wire_layout,
            "city_tess_wire_vs",
            Some(("city_fs", None)),
            &[],
            true,
            wgpu::CompareFunction::Less,
            Default::default(),
        );
        let smoke_pipeline = pipeline(
            "Smoke",
            &base_pipeline_layout,
            "city_vs",
            Some(("smoke_fs", Some(wgpu::BlendState::ALPHA_BLENDING))),
            &mesh_layout,
            false,
            wgpu::CompareFunction::LessEqual,
            Default::default(),
        );
        let lights_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Deferred light resources"),
            entries: &[
                layout_entry(0, uniform),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: depth_sample,
                    count: None,
                },
                layout_entry(2, sampled(wgpu::TextureViewDimension::D2)),
                layout_entry(3, sampled(wgpu::TextureViewDimension::D2)),
                layout_entry(4, sampled(wgpu::TextureViewDimension::D3)),
                layout_entry(
                    5,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let lights_resources =
            light_group(&device, &lights_layout, &frame, &post, &fog_noise, &repeat);
        let light_pipeline_layout = pipeline_layout(&device, &[&lights_layout]);
        let light_shader =
            device.create_shader_module(wgpu::include_wgsl!("../shaders/lights.wgsl"));
        let light_target = Some(wgpu::ColorTargetState {
            format: COLOR,
            blend: Some(wgpu::BlendState {
                color: additive,
                alpha: wgpu::BlendComponent::REPLACE,
            }),
            write_mask: wgpu::ColorWrites::COLOR,
        });
        let local_light_pipeline = |fragment, targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&light_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &light_shader,
                    entry_point: Some("light_vs"),
                    buffers: &light_layout,
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &light_shader,
                    entry_point: Some(fragment),
                    targets,
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let lights_pipeline =
            local_light_pipeline("light_fs", &[light_target.clone(), light_target.clone()]);
        let sprites_pipeline = local_light_pipeline("sprite_fs", &[light_target]);
        let shadow_pipeline = pipeline(
            "Shadow",
            &base_pipeline_layout,
            "shadow_vs",
            None,
            &mesh_layout,
            true,
            wgpu::CompareFunction::Less,
            wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 1.5,
                clamp: 0.0,
            },
        );
        let flat_shadow_pipeline = pipeline(
            "Sun shadow, displaced corners",
            &base_pipeline_layout,
            "shadow_flat_vs",
            None,
            &mesh_layout,
            true,
            wgpu::CompareFunction::Less,
            wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 1.5,
                clamp: 0.0,
            },
        );
        let tess_shadow_pipeline = pipeline(
            "Tessellated sun shadow",
            &tess_layout,
            "shadow_tess_vs",
            None,
            &tess_vertex,
            true,
            wgpu::CompareFunction::Less,
            wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 1.5,
                clamp: 0.0,
            },
        );
        let instances = buffer(
            &device,
            "Part placements",
            4096,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
        );
        let tess_resources = tessellation.inputs(&device, &frame, &instances);
        let lights = buffer(
            &device,
            "Attachment lights",
            4096,
            wgpu::BufferUsages::VERTEX,
        );
        #[allow(unused_mut)]
        let mut renderer = Self {
            device,
            queue,
            traffic: {
                let sim = Simulation::default();
                Traffic::new(LSYSTEM_MIN, LSYSTEM_MAX, sim.eye, sim.forward())
            },
            boxes: HashMap::new(),
            sim: Simulation::default(),
            city,
            districts: HashMap::new(),
            parts,
            tessellation,
            tess_city_pipeline,
            flat_city_pipeline,
            flat_shadow_pipeline,
            tess_wire_pipeline,
            tess_shadow_pipeline,
            tess_resources,
            instances,
            lights,
            frame,
            atmosphere,
            vignette,
            focus,
            motion,
            view_proj_prev: None,
            shadow_proj,
            resources,
            detail_group,
            detail_maps,
            shading_base,
            shading_pipeline,
            occlusion,
            shadow_sampler: compare,
            atmosphere_pipeline,
            atmosphere_layout,
            atmosphere_resources,
            city_pipeline,
            smoke_pipeline,
            lights_pipeline,
            sprites_pipeline,
            lights_layout,
            lights_resources,
            light_styles,
            fog_noise,
            repeat,
            shadow_pipeline,
            shadow,
            post,
            hud,
            gui,
            ui_scale: 1.0,
            size,
            audio_levels: [0.65, 0.0, 0.0, 0.0, 0.0],
            srgb: format.is_srgb(),
        };
        #[cfg(not(target_arch = "wasm32"))]
        if renderer.needs_detail_maps() {
            for path in assets.detail_paths {
                let pack = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                renderer.load_detail_maps(&pack)?;
                renderer.queue.submit([]);
            }
            if renderer.needs_detail_maps() {
                return Err("Incomplete authored surface mip chains".into());
            }
        }
        Ok(renderer)
    }

    pub fn needs_detail_maps(&self) -> bool {
        self.detail_maps.is_some()
    }

    pub fn load_detail_maps(&mut self, pack: &[u8]) -> Result<(), Error> {
        if let Some(maps) = &mut self.detail_maps
            && maps.append(&self.queue, &self.city.map_names, pack)?
        {
            self.resources = self
                .detail_group
                .take()
                .ok_or("Missing detail bind group")?;
            self.detail_maps = None;
        }
        Ok(())
    }

    fn stream(&mut self) {
        let center = self.sim.center_block();
        let initial = self.districts.is_empty();
        self.districts
            .retain(|key, _| (*key - center).abs().max_element() <= STREAM_RADIUS);
        self.boxes
            .retain(|key, _| (*key - center).abs().max_element() <= STREAM_RADIUS);
        let mut missing = Vec::new();
        for z in -STREAM_RADIUS..=STREAM_RADIUS {
            for x in -STREAM_RADIUS..=STREAM_RADIUS {
                let key = center + IVec2::new(x, z);
                if !self.districts.contains_key(&key) {
                    missing.push((x * x + z * z, key));
                }
            }
        }
        missing.sort_by_key(|(distance, key)| (*distance, key.y, key.x));
        let limit = if initial { missing.len() } else { 3 };
        for (_, key) in missing.into_iter().take(limit) {
            let district = self.city.expand(key);
            let origin = Mat4::from_translation(Self::block_origin(key));
            let boxes = district
                .parts
                .iter()
                .filter(|placed| placed.part != self.city.car)
                .map(|placed| {
                    // 0x14036cac0 transforms only the two bounding corners
                    // and takes their per-axis minimum and maximum.
                    let (lo, hi) = self.city.parts[placed.part].bounds;
                    let model = origin * placed.transform;
                    let a = model.transform_point3(lo);
                    let b = model.transform_point3(hi);
                    (a.min(b), a.max(b))
                })
                .collect();
            self.boxes.insert(key, Boxes::new(boxes));
            self.districts.insert(key, district);
        }
    }

    fn block_origin(key: IVec2) -> Vec3 {
        Vec3::new(key.x as f32 * BLOCK_SIZE, 0.0, key.y as f32 * BLOCK_SIZE)
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        if self.size != size {
            (self.post.scene, self.post.depth, self.post.resources) = Post::targets(
                &self.device,
                &self.frame,
                &self.post.layout,
                &self.post.sampler,
                size,
                &self.post.noise,
                &self.repeat,
            );
            self.post.normal =
                render_target(&self.device, "G-buffer normal", MATERIAL_BUFFER, size);
            self.post.surface =
                render_target(&self.device, "G-buffer material", MATERIAL_BUFFER, size);
            self.lights_resources = light_group(
                &self.device,
                &self.lights_layout,
                &self.frame,
                &self.post,
                &self.fog_noise,
                &self.repeat,
            );
            self.post.overlays = render_target(&self.device, "Spotlight beams", COLOR, size);
            self.post.sprites = render_target(
                &self.device,
                "Half-resolution point sprites",
                COLOR,
                half_size(size),
            );
            self.occlusion.resize(
                &self.device,
                &self.frame,
                &self.post.depth,
                &self.post.normal,
                size,
            );
            self.atmosphere_resources = atmosphere_group(
                &self.device,
                &self.atmosphere_layout,
                &self.post,
                self.occlusion.view(),
                &self.shadow,
                &self.shadow_sampler,
            );
            self.size = size;
        }
    }

    fn upload<T: Pod>(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &mut wgpu::Buffer,
        label: &str,
        data: &[T],
        usage: wgpu::BufferUsages,
    ) -> bool {
        let bytes = bytemuck::cast_slice(data);
        let grew = bytes.len() as u64 > target.size();
        if grew {
            *target = buffer(device, label, bytes.len().next_power_of_two() as u64, usage);
        }
        if !bytes.is_empty() {
            queue.write_buffer(target, 0, bytes);
        }
        grew
    }

    pub fn audio_levels(&self) -> [f32; 5] {
        self.audio_levels
    }

    fn update_audio(&mut self) {
        let mut levels: [f32; 5] = [0.65, 0.0, 0.0, 0.0, 0.0];
        let eye = self.sim.eye;
        for (&key, district) in &self.districts {
            let offset = Self::block_origin(key);
            for &(position, track) in &district.sounds {
                let distance = (position + offset).distance(eye);
                levels[track + 2] = levels[track + 2].max(0.16 / (1.0 + distance / 25.0).powi(2));
            }
        }
        let riding = self.sim.navigation == Navigation::Autopilot;
        for spline in &self.traffic.splines[usize::from(riding)..] {
            let distance = spline.car.distance(eye);
            levels[1] = levels[1].max(0.40 / (1.0 + distance / 9.0).powi(2));
        }
        for (value, goal) in self.audio_levels.iter_mut().zip(levels) {
            *value += (goal - *value) * 0.15;
        }
    }

    fn point_light(&self, position: Vec3, id: usize, sprite_only: bool, ordinal: usize) -> Light {
        let day = self.sim.daylight;
        let mix = |night, sun| Vec4::from(night).lerp(Vec4::from(sun), day);
        let color = mix(self.light_styles.night[id], self.light_styles.day[id]);
        let sphere = mix(
            self.light_styles.spheres_night[id],
            self.light_styles.spheres[id],
        );
        let mut sprite = mix(
            self.light_styles.sprites_night[id],
            self.light_styles.sprites[id],
        );
        let fade = mix(
            self.light_styles.sprite_fade_night[id],
            self.light_styles.sprite_fade[id],
        );
        let height = ((fade.y - position.y) / fade.y).clamp(0.0, 1.0);
        let ground_fog = (height * height * (3.0 - 2.0 * height))
            .powf(fade.z)
            .max(fade.w);
        let stagger = 0.5 + (ordinal % 10) as f32 * 0.05;
        let sprite_scale = if id == 3 {
            sprite.x *= ground_fog;
            1.0
        } else {
            ground_fog
        };
        Light {
            position: position
                .extend(if sprite_only {
                    0.0
                } else {
                    color.w * sphere.x * stagger
                })
                .to_array(),
            color: color.to_array(),
            attenuation: self.light_styles.atten[id],
            sprite: sprite.to_array(),
            volume: [
                sprite.y * sprite_scale * stagger,
                fade.x,
                self.light_styles.sprite_depth_soften,
                0.0,
            ],
            ..Light::zeroed()
        }
    }

    fn spot_light(&self, transform: Mat4, block: Vec3, material: i32, id: usize) -> Light {
        let night = &self.light_styles.spots_night[id];
        let day = &self.light_styles.spots_day[id];
        let blend = |a: Vec4, b: Vec4| a.lerp(b, self.sim.daylight);
        let seed = transform.w_axis.truncate();
        let movement = |params: Vec4| {
            let t = self.sim.time * params.z;
            Vec3::new(
                1.25 * params.x
                    * ((t * 2.5 + 1.0 + seed.x).sin() + (t * 1.1 + seed.y * seed.z).sin()),
                1.25 * params.y
                    * ((t * 0.7 + 2.0 + seed.y).sin() + (t * 1.9 + seed.z * seed.x).sin()),
                0.0,
            )
        };
        let direction = (movement(night.movement).lerp(movement(day.movement), self.sim.daylight)
            - Vec3::Z)
            .normalize();
        let axis = transform.transform_vector3(direction).normalize_or_zero();
        let color = blend(night.color, day.color);
        let cone = blend(night.cone, day.cone);
        let volume = blend(night.volume, day.volume);
        let attenuation = blend(night.volume_attenuation, day.volume_attenuation);
        Light {
            position: (floater_position(seed, material, self.sim.time) + block)
                .extend(cone.w)
                .to_array(),
            color: color.to_array(),
            attenuation: blend(night.attenuation, day.attenuation).to_array(),
            sprite: attenuation.to_array(),
            axis: axis.extend(cone.w * color.w).to_array(),
            cone: [(cone.x * 0.5).cos(), (cone.y * 0.5).cos(), cone.z, volume.x],
            volume: [
                volume.y,
                self.light_styles.spot_noise_taps[id][0],
                (cone.x * 0.5).tan(),
                0.0,
            ],
            noise_scale: self.light_styles.spot_noise_scale[id],
            noise_speed: self.light_styles.spot_noise_speed[id],
        }
    }

    fn placements(&self) -> (Vec<Vec<Instance>>, Vec<Light>) {
        let mut instances = vec![Vec::new(); self.parts.len()];
        let mut lights = Vec::new();
        let eye = self.sim.eye;
        let dir = self.sim.forward();
        let radius = 960.0;
        let visible = |point: Vec3, bound: f32| {
            let relative = point - eye;
            let distance = relative.length();
            distance - bound < radius && dir.dot(relative) + bound * 2.2 > distance * 0.50
        };
        let ground = self.parts.len() - 1;
        instances[ground].push(Instance {
            model: Mat4::from_scale_rotation_translation(
                Vec3::new(1600.0, 1.0, 1600.0),
                Quat::IDENTITY,
                Vec3::new(eye.x, -4.0, eye.z),
            )
            .to_cols_array(),
            color: [0.09, 0.1, 0.1, 1.0],
            flags: [-1.0, 0.0, 0.0, 1.0],
            block: [0.0; 2],
            _padding: [0.0; 2],
        });
        let mut keys: Vec<_> = self.districts.keys().copied().collect();
        keys.sort_by_key(|key| (key.y, key.x));
        for key in keys {
            let district = &self.districts[&key];
            let block = Self::block_origin(key);
            for placement in &district.parts {
                let part = &self.city.parts[placement.part];
                let model = Mat4::from_translation(block) * placement.transform;
                let position = model.transform_point3(part.center);
                let scale = model
                    .x_axis
                    .length()
                    .max(model.y_axis.length())
                    .max(model.z_axis.length());
                let bound = part.radius * scale;
                if !visible(position, bound) {
                    continue;
                }
                instances[placement.part].push(Instance {
                    model: model.to_cols_array(),
                    color: part.color.extend(1.0).to_array(),
                    flags: [
                        part.map.map_or(-1.0, |v| v as f32),
                        placement.material as f32,
                        0.0,
                        if part.smoke { 3.0 } else { 0.0 },
                    ],
                    block: [block.x, block.z],
                    _padding: [0.0; 2],
                });
            }
            for (ordinal, &(local, material, sprite)) in district.lights.iter().enumerate() {
                let p = floater_position(local, material, self.sim.time) + block;
                if !visible(p, 2.0) || p.distance_squared(eye) > 570.0 * 570.0 {
                    continue;
                }
                let id = (((material + 1) >> 8) - 1).clamp(0, 3) as usize;
                let [frequency, duration, height_phase, _] = self.light_styles.flicker[id];
                let time = self.sim.time + p.y * height_phase;
                if (time * frequency).rem_euclid(1.0) >= duration {
                    continue;
                }
                lights.push(self.point_light(p, id, sprite, ordinal));
            }
            for &(transform, material) in &district.spots {
                let id = (((material + 1) >> 8) - 1).clamp(0, 3) as usize;
                let light = self.spot_light(transform, block, material, id);
                let axis = Vec4::from(light.axis);
                let position =
                    Vec4::from(light.position).truncate() + axis.truncate() * axis.w * 0.5;
                if visible(position, axis.w * 0.6) {
                    lights.push(light);
                }
            }
        }
        if self.city.car < self.city.parts.len() {
            // The autopilot camera sits in the autocam car, so it is hidden then.
            let riding = self.sim.navigation == Navigation::Autopilot;
            for (index, spline) in self.traffic.splines.iter().enumerate() {
                if riding && index == 0 {
                    continue;
                }
                let p = spline.car;
                if p.distance_squared(eye) > 960.0 * 960.0 || !visible(p, 2.0) {
                    continue;
                }
                // The car's -Z axis follows the spline (0x140358d20 look-at).
                let forward = -spline.car_direction;
                let right = Vec3::Y.cross(forward).normalize_or(Vec3::X);
                let up = forward.cross(right);
                let rotation = Quat::from_mat3(&glam::Mat3::from_cols(right, up, forward));
                instances[self.city.car].push(Instance {
                    model: Mat4::from_rotation_translation(rotation, p).to_cols_array(),
                    color: [0.4, 0.4, 0.4, 1.0],
                    flags: [-1.0, 0.0, 0.0, 2.0],
                    block: [0.0; 2],
                    _padding: [0.0; 2],
                });
                let light = p + rotation * Vec3::new(0., 0.22, -1.5);
                lights.push(self.point_light(light, 3, true, index));
            }
        }
        (instances, lights)
    }

    /// Streams districts and moves the traffic for the current simulation step.
    pub fn advance(&mut self) {
        self.stream();
        if let Some((position, heading)) = self.sim.autocam_reset.take() {
            self.traffic.reset_autocam(position, heading);
        }
        let boxes: Vec<&Boxes> = self.boxes.values().collect();
        self.traffic.update(
            self.sim.eye,
            self.sim.forward(),
            self.sim.dt,
            boxes.as_slice(),
        );
        let autocam = self.traffic.autocam();
        self.sim.ride(autocam.car, autocam.car_direction);
    }

    pub fn render(&mut self, view: &wgpu::TextureView, metrics: Option<&Metrics>) {
        self.advance();
        self.update_audio();
        let (mut grouped, mut lights) = self.placements();
        let vp = self
            .sim
            .view_projection(self.size.0 as f32 / self.size.1 as f32);
        // Of each tessellated part: first the placements far enough for every patch
        // to stay one triangle, then the ones to tessellate, then those out of view.
        let mut split = vec![[0u32; 2]; grouped.len()];
        if self.sim.tessellate {
            let limit = 2.0 * self.tessellation.scale * self.size.1 as f32
                / ((0.660595_f32 * 0.5).tan() * self.size.0 as f32);
            for (part, group) in grouped.iter_mut().enumerate() {
                let Some(&[reach, edge]) = self.tessellation.extents.get(part) else {
                    continue;
                };
                if self.tessellation.patches[part][1] == 0 {
                    continue;
                }
                let shape = &self.city.parts[part];
                let class = |instance: &Instance| {
                    view_class(
                        &vp,
                        instance,
                        shape.center,
                        reach,
                        edge * shape.tess_factor * limit,
                    )
                };
                group.sort_by_cached_key(class);
                let flat = group.partition_point(|i| class(i) == 0) as u32;
                let seen = group.partition_point(|i| class(i) < 2) as u32;
                split[part] = [flat, seen - flat];
            }
        }
        let is_sprite = |light: &Light| light.position[3] == 0.0;
        lights.sort_unstable_by_key(is_sprite);
        let sprite_start = lights.partition_point(|light| !is_sprite(light)) as u32;
        let mut end = 0;
        let ranges: Vec<_> = grouped
            .iter()
            .map(|g| {
                let begin = end;
                end += g.len() as u32;
                begin..end
            })
            .collect();
        let hud = metrics.filter(|_| self.sim.show_metrics);
        let instances: Vec<_> = grouped.into_iter().flatten().collect();
        if Self::upload(
            &self.device,
            &self.queue,
            &mut self.instances,
            "Part placements",
            &instances,
            wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
        ) {
            self.tess_resources =
                self.tessellation
                    .inputs(&self.device, &self.frame, &self.instances);
        }
        Self::upload(
            &self.device,
            &self.queue,
            &mut self.lights,
            "Attachment lights",
            &lights,
            wgpu::BufferUsages::VERTEX,
        );
        let [fog, night_fog, day_fog, night_tint, day_tint] = self.atmosphere;
        let frame = Frame {
            view_proj: vp.to_cols_array(),
            inverse_view_proj: vp.inverse().to_cols_array(),
            eye_time: self.sim.eye.extend(self.sim.time).to_array(),
            direction_day: self.sim.forward().extend(self.sim.daylight).to_array(),
            settings: [
                self.size.0 as f32,
                self.sim.mode as f32,
                f32::from(self.sim.wire),
                f32::from(self.sim.headlight),
            ],
            fog,
            night_fog,
            day_fog,
            night_tint,
            day_tint,
            gamma: [
                f32::from(!self.srgb),
                self.size.1 as f32,
                self.sim.fade,
                0.0,
            ],
            vignette: self.vignette,
            focus: self.focus,
            view_proj_prev: self.view_proj_prev.unwrap_or(vp).to_cols_array(),
            motion: [self.motion[0], self.motion[1], self.motion[2], self.sim.dt],
        };
        self.view_proj_prev = Some(vp);
        self.queue
            .write_buffer(&self.frame, 0, bytemuck::bytes_of(&frame));
        self.gui.update(
            &self.queue,
            self.size,
            self.ui_scale,
            self.sim.logo_slide,
            self.sim.message_slide,
        );
        let shadow_proj = sun_view_projection(self.sim.eye, self.sim.forward());
        self.queue.write_buffer(
            &self.shadow_proj,
            0,
            bytemuck::bytes_of(&shadow_proj.to_cols_array()),
        );

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut jobs = Vec::new();
        // The patches in view, flat ones too: what the batches are sized by.
        let mut patches = 0;
        if self.sim.tessellate {
            for (part, (&[first, count], range)) in
                self.tessellation.patches.iter().zip(&ranges).enumerate()
            {
                if count > 0 {
                    let factor = self.city.parts[part].tess_factor.to_bits();
                    let [flat, tessellated] = split[part];
                    patches += (count * (flat + tessellated)) as usize;
                    let begin = range.start + flat;
                    jobs.extend(
                        (begin..begin + tessellated)
                            .map(|instance| [first, count, instance, factor]),
                    );
                }
            }
        }
        let adaptive = self.sim.tessellate && patches > 0 && jobs.len() <= MAX_JOBS;
        let tessellated_part = |id| {
            adaptive
                && self
                    .tessellation
                    .patches
                    .get(id)
                    .is_some_and(|patch: &[u32; 2]| patch[1] > 0)
        };
        if let Some(metrics) = hud {
            let base_triangles = self
                .parts
                .iter()
                .zip(&ranges)
                .enumerate()
                .map(|(id, (mesh, range))| {
                    let placed = if tessellated_part(id) {
                        split[id][0]
                    } else {
                        range.len() as u32
                    };
                    u64::from(mesh.count / 3) * u64::from(placed)
                })
                .sum();
            self.hud.update(
                &self.queue,
                metrics,
                self.size,
                base_triangles,
                adaptive,
                lights.len(),
            );
        }
        let batches = if adaptive {
            self.tessellation
                .begin_frame(&self.queue, &mut encoder, jobs, patches)
        } else {
            Vec::new()
        };
        let draw_parts = |pass: &mut wgpu::RenderPass<'_>, smoke: bool| {
            pass.set_vertex_buffer(1, self.instances.slice(..));
            for (id, (part, range)) in self.parts.iter().zip(&ranges).enumerate() {
                if self.city.parts.get(id).is_some_and(|p| p.smoke) != smoke
                    || tessellated_part(id)
                    || range.is_empty()
                    || part.count == 0
                {
                    continue;
                }
                pass.set_vertex_buffer(0, part.buffer.slice(..));
                pass.draw(0..part.count, range.clone());
            }
        };
        // The far placements of the tessellated parts: their triangles as they are,
        // each corner moved by the displacement map as a patch of factor 1 moves it.
        let draw_flat = |pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline| {
            if !adaptive {
                return;
            }
            pass.set_pipeline(pipeline);
            for (id, (part, range)) in self.parts.iter().zip(&ranges).enumerate() {
                let flat = split[id][0];
                if tessellated_part(id) && flat > 0 && part.count > 0 {
                    pass.set_vertex_buffer(0, part.buffer.slice(..));
                    pass.draw(0..part.count, range.start..range.start + flat);
                }
            }
        };
        let draw_tessellated = |pass: &mut wgpu::RenderPass<'_>,
                                pipeline: &wgpu::RenderPipeline| {
            if adaptive {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &self.resources, &[]);
                pass.set_bind_group(1, &self.tess_resources.draw, &[]);
                pass.set_vertex_buffer(0, self.tessellation.points.slice(..));
                pass.set_index_buffer(
                    self.tessellation.indices.slice(..),
                    wgpu::IndexFormat::Uint32,
                );
                pass.draw_indexed_indirect(&self.tessellation.arguments, 0);
            }
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Sun shadow"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadow,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            if self.sim.daylight > 0.0 {
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_bind_group(0, &self.resources, &[]);
                draw_parts(&mut pass, false);
                draw_flat(&mut pass, &self.flat_shadow_pipeline);
            }
        }
        let target = |view, load| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        let depth = |load| {
            Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.post.depth,
                depth_ops: Some(wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            })
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("City material and normal buffers"),
                color_attachments: &[
                    target(
                        &self.post.normal,
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    ),
                    target(
                        &self.post.surface,
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    ),
                ],
                depth_stencil_attachment: depth(wgpu::LoadOp::Clear(1.0)),
                ..Default::default()
            });
            pass.set_pipeline(&self.city_pipeline);
            pass.set_bind_group(0, &self.resources, &[]);
            draw_parts(&mut pass, false);
            draw_flat(&mut pass, &self.flat_city_pipeline);
        }
        for (batch, count) in batches.into_iter().enumerate() {
            self.tessellation
                .encode(&mut encoder, &self.tess_resources, batch, count);
            if self.sim.daylight > 0.0 {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Tessellated shadow casters"),
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.shadow,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                draw_tessellated(&mut pass, &self.tess_shadow_pipeline);
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Tessellated part materials"),
                color_attachments: &[
                    target(&self.post.normal, wgpu::LoadOp::Load),
                    target(&self.post.surface, wgpu::LoadOp::Load),
                ],
                depth_stencil_attachment: depth(wgpu::LoadOp::Load),
                ..Default::default()
            });
            if self.sim.wire {
                // Every corner its own vertex: the same count, read as a plain draw.
                pass.set_pipeline(&self.tess_wire_pipeline);
                pass.set_bind_group(0, &self.resources, &[]);
                pass.set_bind_group(1, &self.tess_resources.wire, &[]);
                pass.draw_indirect(&self.tessellation.arguments, 0);
            } else {
                draw_tessellated(&mut pass, &self.tess_city_pipeline);
            }
        }
        self.occlusion.encode(&mut encoder);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Ambient and directional lighting"),
                color_attachments: &[target(
                    &self.post.scene,
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                )],
                ..Default::default()
            });
            pass.set_pipeline(&self.shading_pipeline);
            pass.set_bind_group(0, &self.shading_base, &[]);
            pass.set_bind_group(1, &self.atmosphere_resources, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Local illumination"),
                color_attachments: &[
                    target(&self.post.scene, wgpu::LoadOp::Load),
                    target(
                        &self.post.overlays,
                        wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    ),
                ],
                ..Default::default()
            });
            if sprite_start > 0 {
                pass.set_pipeline(&self.lights_pipeline);
                pass.set_bind_group(0, &self.lights_resources, &[]);
                pass.set_vertex_buffer(0, self.lights.slice(..));
                pass.draw(0..6, 0..sprite_start);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Subpixel point sprites"),
                color_attachments: &[target(
                    &self.post.sprites,
                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                )],
                ..Default::default()
            });
            if sprite_start < lights.len() as u32 {
                pass.set_pipeline(&self.sprites_pipeline);
                pass.set_bind_group(0, &self.lights_resources, &[]);
                pass.set_vertex_buffer(0, self.lights.slice(..));
                pass.draw(0..6, sprite_start..lights.len() as u32);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Atmosphere and volumetric lights"),
                color_attachments: &[target(&self.post.scene, wgpu::LoadOp::Load)],
                ..Default::default()
            });
            pass.set_pipeline(&self.atmosphere_pipeline);
            pass.set_bind_group(0, &self.shading_base, &[]);
            pass.set_bind_group(1, &self.atmosphere_resources, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Smoke"),
                color_attachments: &[target(&self.post.scene, wgpu::LoadOp::Load)],
                depth_stencil_attachment: depth(wgpu::LoadOp::Load),
                ..Default::default()
            });
            pass.set_pipeline(&self.smoke_pipeline);
            pass.set_bind_group(0, &self.resources, &[]);
            draw_parts(&mut pass, true);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Postprocess"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.post.pipeline);
            pass.set_bind_group(0, &self.post.resources, &[]);
            pass.draw(0..3, 0..1);
            self.gui
                .draw(&mut pass, self.sim.logo_slide, self.sim.message_slide);
            if hud.is_some() {
                self.hud.draw(&mut pass);
            }
        }
        self.queue.submit([encoder.finish()]);
    }
}

pub struct Player {
    pub renderer: Renderer,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    metrics: Metrics,
}

impl Player {
    pub async fn new(
        instance: &wgpu::Instance,
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        size: (u32, u32),
        assets: Assets,
    ) -> Result<Self, Error> {
        let surface = instance.create_surface(target)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await?;
        let (device, queue) = device(&adapter).await?;
        let mut config = surface
            .get_default_config(&adapter, size.0, size.1)
            .ok_or("Unsupported display surface")?;
        if let Some(format) = surface
            .get_capabilities(&adapter)
            .formats
            .into_iter()
            .find(|f| !f.is_srgb())
        {
            config.format = format;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&device, &config);
        let renderer = Renderer::new(device, queue, assets, config.format, size)?;
        Ok(Self {
            renderer,
            surface,
            config,
            metrics: Metrics::default(),
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let max = self.renderer.device.limits().max_texture_dimension_2d;
        let size = (width.clamp(1, max), height.clamp(1, max));
        if size != (self.config.width, self.config.height) {
            self.config.width = size.0;
            self.config.height = size.1;
            self.surface.configure(&self.renderer.device, &self.config);
            self.renderer.resize(size);
        }
    }

    pub fn frame(&mut self, now: f64) {
        self.renderer.sim.step(now);
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.renderer.device, &self.config);
                return;
            }
            _ => return,
        };
        self.metrics.presented(now);
        self.renderer.render(
            &frame.texture.create_view(&Default::default()),
            Some(&self.metrics),
        );
        self.renderer.queue.present(frame);
    }
}

/// What to do with a placed part that is tessellated: 0 draw its triangles as they
/// are, 1 tessellate it, 2 leave it out.
///
/// The hull shader drops a patch whose corners are all past the same side of the
/// screen by a tenth, or all nearer than 1. A part whose bounding sphere is past such
/// a side or that near has only patches like that or ones that cannot be seen: 2. The
/// sphere is taken half again as large there, for the displacement.
///
/// An edge's factor is the sum of its ends' shape factors (both the part's, when both
/// are on the screen) times its length on the screen times the scale, and a patch
/// whose three are 1 or less is one triangle. `flat_from` is the part's longest edge
/// times all of that but the depth: at a depth beyond it, with the whole sphere on the
/// screen, no edge can reach 1.
fn view_class(
    view_proj: &Mat4,
    instance: &Instance,
    center: Vec3,
    reach: f32,
    flat_from: f32,
) -> u8 {
    let model = Mat4::from_cols_array(&instance.model);
    let (x, y, z) = (
        model.x_axis.truncate(),
        model.y_axis.truncate(),
        model.z_axis.truncate(),
    );
    // The most the placement stretches a length.
    let square = x
        .length_squared()
        .max(y.length_squared())
        .max(z.length_squared());
    let skew = x.dot(y).abs() + y.dot(z).abs() + z.dot(x).abs();
    let scale = if skew <= square * 1e-4 {
        square.sqrt()
    } else {
        (x.length_squared() + y.length_squared() + z.length_squared()).sqrt()
    };
    // A floating part drifts up to 9 from its place, and stretches a little.
    let floats = (instance.flags[1] as i32 & 224) != 0;
    let (drift, stretch) = if floats { (9.0, 1.03) } else { (0.0, 1.0) };
    let rows = view_proj.transpose();
    let point = model.transform_point3(center).extend(1.0);
    // x = ±1.1 w and y = ±1.1 w.
    let sides = [
        rows.w_axis * 1.1 + rows.x_axis,
        rows.w_axis * 1.1 - rows.x_axis,
        rows.w_axis * 1.1 + rows.y_axis,
        rows.w_axis * 1.1 - rows.y_axis,
    ];
    let depth = rows.w_axis.dot(point);
    let depth_length = rows.w_axis.truncate().length();
    let wide = reach * scale * 1.5 + drift;
    if sides
        .iter()
        .any(|side| side.dot(point) < -wide * side.truncate().length())
        || depth - 1.0 < -wide * depth_length
    {
        return 2;
    }
    let near = reach * scale + drift;
    let nearest = depth - near * depth_length;
    let inside = sides
        .iter()
        .all(|side| side.dot(point) > near * side.truncate().length());
    if inside && nearest > 1.0 && flat_from * scale * stretch < nearest * 0.999 {
        0
    } else {
        1
    }
}

/// Sun camera from 0x140388b00. The orienter turns -Z onto the light direction
/// (0x140029610). The camera sits on the ground point g_shadowCamForwardBias ahead
/// of the eye, with its light-space x and y floored to whole shadow-map texels.
fn sun_view_projection(eye: Vec3, forward: Vec3) -> Mat4 {
    let orientation = Quat::from_rotation_arc(Vec3::NEG_Z, SUN_DIRECTION.normalize());
    let center = Vec3::new(
        eye.x + forward.x * SHADOW_FORWARD_BIAS,
        0.0,
        eye.z + forward.z * SHADOW_FORWARD_BIAS,
    );
    let local = orientation.inverse() * center;
    let step = SHADOW_GRANULARITY * 2.0 * SHADOW_HALF_EXTENT / SHADOW_SIZE as f32;
    let snapped = Vec3::new(
        (local.x / step).floor() * step,
        (local.y / step).floor() * step,
        local.z,
    );
    let view = Mat4::from_rotation_translation(orientation, orientation * snapped).inverse();
    // 0x1400f3d60 with near -r and far r maps view z from r to -r onto depth 0 to 1.
    let r = SHADOW_HALF_EXTENT;
    let projection = Mat4::from_cols(
        Vec4::X / r,
        Vec4::Y / r,
        Vec4::new(0.0, 0.0, -0.5 / r, 0.0),
        Vec4::new(0.0, 0.0, 0.5, 1.0),
    );
    projection * view
}
