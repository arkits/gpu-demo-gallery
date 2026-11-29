use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{IVec2, Mat4, Quat, Vec3, Vec4};
use wgpu::util::DeviceExt;

use crate::{
    Error,
    assets::{Assets, Image},
    city::{BLOCK_SIZE, City, District},
    geometry::{Mesh, Vertex},
    simulation::Simulation,
};

const LODS: [u32; 3] = [1, 3, 6];
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SHADOW_SIZE: u32 = 2048;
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
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    model: [f32; 16],
    color: [f32; 4],
    flags: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Light {
    position: [f32; 4],
    color: [f32; 4],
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
    parts: Vec<Vec<GpuMesh>>,
    instances: wgpu::Buffer,
    lights: wgpu::Buffer,
    frame: wgpu::Buffer,
    atmosphere: [[f32; 4]; 5],
    shadow_proj: wgpu::Buffer,
    resources: wgpu::BindGroup,
    shadow_resources: wgpu::BindGroup,
    sky: wgpu::RenderPipeline,
    city_pipeline: wgpu::RenderPipeline,
    smoke_pipeline: wgpu::RenderPipeline,
    lights_pipeline: wgpu::RenderPipeline,
    lights_layout: wgpu::BindGroupLayout,
    lights_resources: wgpu::BindGroup,
    light_styles: LightStyles,
    shadow_pipeline: wgpu::RenderPipeline,
    shadow: wgpu::TextureView,
    post: Post,
    size: (u32, u32),
    audio_levels: [f32; 5],
    srgb: bool,
}

struct LightStyles {
    day: [[f32; 4]; 4],
    night: [[f32; 4]; 4],
    flicker: [[f32; 4]; 4],
}

fn light_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    frame: &wgpu::Buffer,
    depth: &wgpu::TextureView,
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
                resource: wgpu::BindingResource::TextureView(depth),
            },
        ],
    })
}

struct Post {
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    resources: wgpu::BindGroup,
    scene: wgpu::TextureView,
    depth: wgpu::TextureView,
    format: wgpu::TextureFormat,
}

impl Post {
    fn new(
        device: &wgpu::Device,
        frame: &wgpu::Buffer,
        format: wgpu::TextureFormat,
        size: (u32, u32),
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
            Self::targets(device, frame, &layout, &sampler, format, size);
        Self {
            layout,
            pipeline,
            sampler,
            resources,
            scene,
            depth,
            format,
        }
    }

    fn targets(
        device: &wgpu::Device,
        frame: &wgpu::Buffer,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        format: wgpu::TextureFormat,
        size: (u32, u32),
    ) -> (wgpu::TextureView, wgpu::TextureView, wgpu::BindGroup) {
        let scene = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("Scene color"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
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
            ],
        });
        (scene, depth, group)
    }
}

pub async fn device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), Error> {
    Ok(adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("Endless City"),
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
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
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
    for (layer, image) in images.into_iter().enumerate() {
        if image.width != size.width || image.height != size.height {
            return Err(format!("Inconsistent image sizes: {label}").into());
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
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
                depth_or_array_layers: 1,
                ..size
            },
        );
    }
    Ok(texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(dimension),
        ..Default::default()
    }))
}

fn geometry(device: &wgpu::Device, mesh: &Mesh, subdivisions: u32) -> GpuMesh {
    let vertices = mesh.triangles(subdivisions);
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
    diffuse: [[f32; 4]; 4],
    diffuse_night: [[f32; 4]; 4],
    specular: [[f32; 4]; 4],
    specular_night: [[f32; 4]; 4],
    under_day: [f32; 4],
    under_night: [f32; 4],
    vignette: [f32; 4],
}

fn sliders(assets: &Assets) -> Result<([[f32; 4]; 5], Materials, LightStyles), Error> {
    let text = std::str::from_utf8(assets.get("models/basesliders_global_params.txt")?)?;
    let rows: HashMap<_, [f32; 4]> = text
        .lines()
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
    let material = |field| {
        std::array::from_fn(|i| {
            rows.get(format!("g_AmbientCubeMaterial{}Params/{field}", i + 1).as_str())
                .copied()
                .unwrap_or_default()
        })
    };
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
        diffuse: material("ambientCubeColor_day"),
        diffuse_night: material("ambientCubeColor_night"),
        specular: material("reflectCubeColorOutside_day"),
        specular_night: material("reflectCubeColorOutside_night"),
        under_day: glow("")?,
        under_night: glow("Night")?,
        vignette: [
            get("g_ppParams/vignetteAmt")?[0],
            get("g_ppParams/vignetteFalloff")?[0],
            get("g_ppParams/vignetteRadius")?[0],
            get("g_ppParams/noiseAmt")?[0],
        ],
    };
    let indexed = |field| {
        std::array::from_fn(|i| {
            rows.get(format!("{field}[{i}]").as_str())
                .copied()
                .unwrap_or_default()
        })
    };
    Ok((
        atmosphere,
        materials,
        LightStyles {
            day: indexed("g_PointLightParams/lightColorsAndSizes"),
            night: indexed("g_PointLightParamsNight/lightColorsAndSizesNight"),
            flicker: indexed("g_PointLightParams/flickerFreqDurationYspeed"),
        },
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
        let normal_maps = map_array("norm")?;
        let displacement = map_array("disp")?;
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
        let (atmosphere, materials, light_styles) = sliders(&assets)?;
        let materials = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Original material settings"),
            contents: bytemuck::bytes_of(&materials),
            usage: wgpu::BufferUsages::UNIFORM,
        });

        let mut parts: Vec<Vec<_>> = city
            .parts
            .iter()
            .map(|part| {
                let levels = if part.map.is_some() {
                    &LODS[..]
                } else {
                    &LODS[..1]
                };
                levels
                    .iter()
                    .map(|&n| geometry(&device, &part.mesh, n))
                    .collect()
            })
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
        parts.push(vec![geometry(&device, &ground, 1)]);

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
        let post = Post::new(&device, &frame, format, size);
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
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("City resources"),
            entries: &[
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
            ],
        });
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Sun shadow resources"),
            entries: &[
                layout_entry(
                    0,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                layout_entry(
                    1,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                ),
            ],
        });
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let resources = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("City resources"),
            layout: &layout,
            entries: &[
                entry(0, frame.as_entire_binding()),
                entry(1, wgpu::BindingResource::Sampler(&repeat)),
                entry(2, wgpu::BindingResource::Sampler(&clamp)),
                entry(3, wgpu::BindingResource::TextureView(&normal_maps)),
                entry(4, wgpu::BindingResource::TextureView(&displacement)),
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
            ],
        });
        let shadow_resources = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Sun shadow resources"),
            layout: &shadow_layout,
            entries: &[
                entry(0, wgpu::BindingResource::TextureView(&shadow)),
                entry(1, wgpu::BindingResource::Sampler(&compare)),
            ],
        });
        let base_pipeline_layout = pipeline_layout(&device, &[&layout]);
        let city_layout = pipeline_layout(&device, &[&layout, &shadow_layout]);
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
                    7 => Float32x4, 8 => Float32x4, 9 => Float32x4],
            },
        ];
        let mesh_layout = mesh_layout.map(Some);
        let light_layout = [wgpu::VertexBufferLayout {
            array_stride: size_of::<Light>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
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
            let targets = [Some(wgpu::ColorTargetState {
                format,
                blend: fragment.and_then(|f| f.1),
                write_mask: wgpu::ColorWrites::ALL,
            })];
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
        let sky = pipeline(
            "Sky",
            &base_pipeline_layout,
            "sky_vs",
            Some(("sky_fs", None)),
            &[],
            false,
            wgpu::CompareFunction::Always,
            Default::default(),
        );
        let city_pipeline = pipeline(
            "City",
            &city_layout,
            "city_vs",
            Some(("city_fs", None)),
            &mesh_layout,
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
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let lights_resources = light_group(&device, &lights_layout, &frame, &post.depth);
        let light_pipeline_layout = pipeline_layout(&device, &[&lights_layout]);
        let light_shader =
            device.create_shader_module(wgpu::include_wgsl!("../shaders/lights.wgsl"));
        let lights_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Local illumination and light sprites"),
            layout: Some(&light_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &light_shader,
                entry_point: Some("light_vs"),
                buffers: &light_layout,
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &light_shader,
                entry_point: Some("light_fs"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: additive,
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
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
        let instances = buffer(&device, "Part placements", 4096, wgpu::BufferUsages::VERTEX);
        let lights = buffer(
            &device,
            "Attachment lights",
            4096,
            wgpu::BufferUsages::VERTEX,
        );
        Ok(Self {
            device,
            queue,
            sim: Simulation::default(),
            city,
            districts: HashMap::new(),
            parts,
            instances,
            lights,
            frame,
            atmosphere,
            shadow_proj,
            resources,
            shadow_resources,
            sky,
            city_pipeline,
            smoke_pipeline,
            lights_pipeline,
            lights_layout,
            lights_resources,
            light_styles,
            shadow_pipeline,
            shadow,
            post,
            size,
            audio_levels: [0.65, 0.0, 0.0, 0.0, 0.0],
            srgb: format.is_srgb(),
        })
    }

    fn stream(&mut self, fill: bool) {
        let center = self.sim.center_block();
        self.districts
            .retain(|key, _| (*key - center).abs().max_element() <= STREAM_RADIUS);
        let mut missing = Vec::new();
        for y in -STREAM_RADIUS..=STREAM_RADIUS {
            for x in -STREAM_RADIUS..=STREAM_RADIUS {
                let key = center + IVec2::new(x, y);
                if !self.districts.contains_key(&key) {
                    missing.push((x * x + y * y, key));
                }
            }
        }
        missing.sort_by_key(|(d, key)| (*d, key.y, key.x));
        let limit = if fill { missing.len() } else { 3 };
        for (_, key) in missing.into_iter().take(limit) {
            self.districts.insert(key, self.city.expand(key));
        }
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        if self.size != size {
            (self.post.scene, self.post.depth, self.post.resources) = Post::targets(
                &self.device,
                &self.frame,
                &self.post.layout,
                &self.post.sampler,
                self.post.format,
                size,
            );
            self.lights_resources = light_group(
                &self.device,
                &self.lights_layout,
                &self.frame,
                &self.post.depth,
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
    ) {
        let bytes = bytemuck::cast_slice(data);
        if bytes.len() as u64 > target.size() {
            *target = buffer(
                device,
                label,
                bytes.len().next_power_of_two() as u64,
                wgpu::BufferUsages::VERTEX,
            );
        }
        if !bytes.is_empty() {
            queue.write_buffer(target, 0, bytes);
        }
    }

    pub fn audio_levels(&self) -> [f32; 5] {
        self.audio_levels
    }

    fn update_audio(&mut self) {
        let mut levels: [f32; 5] = [0.65, 0.0, 0.0, 0.0, 0.0];
        let eye = self.sim.eye;
        for (key, district) in &self.districts {
            let offset = Vec3::new(key.x as f32 * BLOCK_SIZE, 0.0, key.y as f32 * BLOCK_SIZE);
            for &(position, track) in &district.sounds {
                let distance = (position + offset).distance(eye);
                levels[track + 2] = levels[track + 2].max(0.16 / (1.0 + distance / 25.0).powi(2));
            }
            for lane in 0..8 {
                let (car, _) = traffic(self.sim.time, offset, lane);
                let distance = car.distance(eye);
                levels[1] = levels[1].max(0.40 / (1.0 + distance / 9.0).powi(2));
            }
        }
        for (value, goal) in self.audio_levels.iter_mut().zip(levels) {
            *value += (goal - *value) * 0.15;
        }
    }

    fn placements(&self) -> (Vec<Vec<Instance>>, Vec<Light>) {
        let mut instances = vec![Vec::new(); self.parts.len() * LODS.len()];
        let mut lights = Vec::new();
        let eye = self.sim.eye;
        let dir = self.sim.forward();
        let offset = |coord: IVec2| {
            Vec3::new(
                coord.x as f32 * BLOCK_SIZE,
                0.0,
                coord.y as f32 * BLOCK_SIZE,
            )
        };
        let radius = 960.0;
        let visible = |point: Vec3, bound: f32| {
            let relative = point - eye;
            let distance = relative.length();
            distance - bound < radius && dir.dot(relative) + bound * 2.2 > distance * 0.50
        };
        let ground = self.parts.len() - 1;
        instances[ground * LODS.len()].push(Instance {
            model: Mat4::from_scale_rotation_translation(
                Vec3::new(1600.0, 1.0, 1600.0),
                Quat::IDENTITY,
                Vec3::new(eye.x, -4.0, eye.z),
            )
            .to_cols_array(),
            color: [0.09, 0.1, 0.1, 1.0],
            flags: [-1.0, 0.0, 0.0, 1.0],
        });
        let mut keys: Vec<_> = self.districts.keys().copied().collect();
        keys.sort_by_key(|key| (key.y, key.x));
        for key in keys {
            let district = &self.districts[&key];
            let block = offset(key);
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
                let density = bound / (position.distance(eye) + 2.0);
                let lod = if self.sim.tessellate && part.map.is_some() {
                    usize::from(density > 0.032) + usize::from(density > 0.145)
                } else {
                    0
                };
                instances[placement.part * LODS.len() + lod].push(Instance {
                    model: model.to_cols_array(),
                    color: part.color.extend(1.0).to_array(),
                    flags: [
                        part.map.map_or(-1.0, |v| v as f32),
                        placement.material as f32,
                        f32::from(self.sim.tessellate),
                        if part.smoke { 3.0 } else { 0.0 },
                    ],
                });
            }
            for &(local, material) in &district.lights {
                let p = local + block;
                if !visible(p, 2.0) || p.distance_squared(eye) > 570.0 * 570.0 {
                    continue;
                }
                let id = (((material + 1) >> 8) - 1).clamp(0, 3) as usize;
                let [frequency, duration, height_phase, _] = self.light_styles.flicker[id];
                let time = self.sim.time + p.y * height_phase;
                if (time * frequency).rem_euclid(1.0) >= duration {
                    continue;
                }
                let night = Vec4::from(self.light_styles.night[id]);
                let day = Vec4::from(self.light_styles.day[id]);
                let tint = night.lerp(day, self.sim.daylight);
                let color = (tint.truncate() / tint.truncate().max_element().max(0.001)).sqrt();
                let color = color.lerp(
                    Vec3::new(0.37, 0.85, 0.77),
                    1.0 - (p.y / 47.0).clamp(0.0, 1.0),
                );
                lights.push(Light {
                    position: p.extend((tint.w * 1.24).max(1.4)).to_array(),
                    color: color.extend(if id == 0 { 0.58 } else { 0.70 }).to_array(),
                });
            }
            if self.city.car < self.city.parts.len() {
                for lane in 0..8 {
                    let (p, rotation) = traffic(self.sim.time, block, lane);
                    if p.distance_squared(eye) > 300.0 * 300.0 || !visible(p, 2.0) {
                        continue;
                    }
                    instances[self.city.car * 3].push(Instance {
                        model: Mat4::from_rotation_translation(rotation, p).to_cols_array(),
                        color: [0.4, 0.4, 0.4, 1.0],
                        flags: [-1.0, 0.0, 0.0, 2.0],
                    });
                    let light = p + rotation * Vec3::new(0., 0.22, -1.5);
                    lights.push(Light {
                        position: light.extend(1.8).to_array(),
                        color: [1.0, 0.23, 0.06, 0.9],
                    });
                }
            }
        }
        (instances, lights)
    }

    pub fn render(&mut self, view: &wgpu::TextureView, fill: bool) {
        self.stream(fill);
        self.update_audio();
        let (grouped, lights) = self.placements();
        let mut end = 0;
        let ranges: Vec<_> = grouped
            .iter()
            .map(|g| {
                let begin = end;
                end += g.len() as u32;
                begin..end
            })
            .collect();
        let instances: Vec<_> = grouped.into_iter().flatten().collect();
        Self::upload(
            &self.device,
            &self.queue,
            &mut self.instances,
            "Part placements",
            &instances,
        );
        Self::upload(
            &self.device,
            &self.queue,
            &mut self.lights,
            "Attachment lights",
            &lights,
        );
        let vp = self
            .sim
            .view_projection(self.size.0 as f32 / self.size.1 as f32);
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
            gamma: [f32::from(!self.srgb), self.size.1 as f32, 0.0, 0.0],
        };
        self.queue
            .write_buffer(&self.frame, 0, bytemuck::bytes_of(&frame));
        let ahead = self.sim.eye + self.sim.forward() * 100.0;
        let sun = Vec3::new(-1.0, 1.0, -1.0).normalize();
        let shadow_proj = Mat4::from_cols(
            Vec4::X / 240.0,
            Vec4::Y / 240.0,
            -Vec4::Z / 969.0,
            Vec4::new(0.0, 0.0, -1.0 / 969.0, 1.0),
        ) * crate::simulation::view(ahead + sun * 440.0, -sun);
        self.queue.write_buffer(
            &self.shadow_proj,
            0,
            bytemuck::bytes_of(&shadow_proj.to_cols_array()),
        );

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let draw_parts = |pass: &mut wgpu::RenderPass<'_>, smoke: bool| {
            pass.set_vertex_buffer(1, self.instances.slice(..));
            for (id, part) in self.parts.iter().enumerate() {
                if self.city.parts.get(id).is_some_and(|p| p.smoke) != smoke {
                    continue;
                }
                for (lod, mesh) in part.iter().enumerate() {
                    let range = &ranges[id * LODS.len() + lod];
                    if range.is_empty() || mesh.count == 0 {
                        continue;
                    }
                    pass.set_vertex_buffer(0, mesh.buffer.slice(..));
                    pass.draw(0..mesh.count, range.clone());
                }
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
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("City and atmosphere"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.post.scene,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.post.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.sky);
            pass.set_bind_group(0, &self.resources, &[]);
            pass.draw(0..3, 0..1);
            pass.set_pipeline(&self.city_pipeline);
            pass.set_bind_group(1, &self.shadow_resources, &[]);
            draw_parts(&mut pass, false);
            pass.set_pipeline(&self.smoke_pipeline);
            draw_parts(&mut pass, true);
        }
        if !lights.is_empty() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Local illumination"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.post.scene,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.lights_pipeline);
            pass.set_bind_group(0, &self.lights_resources, &[]);
            pass.set_vertex_buffer(0, self.lights.slice(..));
            pass.draw(0..6, 0..lights.len() as u32);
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
        }
        self.queue.submit([encoder.finish()]);
    }
}

fn traffic(time: f32, block: Vec3, lane: u32) -> (Vec3, Quat) {
    let phase = lane as f32 * 47.1 + block.x * 0.10 + block.z * 0.13;
    let angle = (time * 0.10 + phase).rem_euclid(std::f32::consts::TAU);
    let altitude = 38.0 + lane as f32 * 11.0 + (angle * 2.0).sin() * 4.0;
    let pos = block + Vec3::new(109.0 * angle.cos(), altitude, 109.0 * angle.sin());
    (pos, Quat::from_rotation_y(-angle))
}

pub struct Player {
    pub renderer: Renderer,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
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
        self.renderer
            .render(&frame.texture.create_view(&Default::default()), false);
        self.renderer.queue.present(frame);
    }
}
