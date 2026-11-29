//! Renders one frame headless and writes the chosen buffer to a PNG.
//!   cargo run --release --example shot -- CAMERA OUT.png [buffer]
use apollo_11::gpu::Gpu;
use apollo_11::render::view::{self, Camera, ViewParams};
use apollo_11::render::{Renderer, Targets};
use apollo_11::scene::World;
use apollo_11::ue::{Assets, PakFile};
use std::path::Path;

fn main() {
    env_logger_init();
    let args: Vec<String> = std::env::args().collect();
    let cam_name = args.get(1).cloned().unwrap_or("HighlightCamPhoto".into());
    let out = args.get(2).cloned().unwrap_or("target/shot.png".into());
    let which = args.get(3).cloned().unwrap_or("C".into());
    let pak = PakFile::open(Path::new(
        "data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak",
    ))
    .unwrap();
    let a = Assets::new(Box::new(pak));
    let world = World::load(&a).unwrap();
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let gpu = pollster::block_on(Gpu::new(&instance, None)).unwrap();
    let mut r = Renderer::new(gpu);
    r.build_scene(&a, &world);
    for m in r.missing.iter().take(30) {
        eprintln!("missing: {m}");
    }
    eprintln!("{} draws, {} missing", r.draws.len(), r.missing.len());
    let none = |_: usize, _: &str| None;
    let ci = world
        .find(&format!("{cam_name}.CameraComponent"))
        .expect("camera");
    let t = world.component_world(ci, &none);
    let fov = world.objects[ci].f32("FieldOfView").unwrap_or(90.0);
    eprintln!("camera at {:?} fov {fov}", t.translation);
    let (w, h) = (1280u32, 720u32);
    let cam = Camera {
        location: t.translation,
        rotation: t.rotation,
        fov,
        aspect: w as f32 / h as f32,
        near: 1.0,
    };
    let p = ViewParams {
        width: w,
        height: h,
        buffer_width: w,
        buffer_height: h,
        exposure_scale: 1.0,
        game_time: 0.0,
        real_time: 0.0,
        frame: 0,
        sun_direction: glam::Vec3::Z,
        sun_color: glam::Vec4::ONE,
        temporal_jitter: [0.0, 0.0],
    };
    let (vub, _) = view::view_uniforms(&cam, &p, None);
    let view_buf = r.gpu.uniform("view", &vub);
    let targets = Targets::new(&r.gpu, w, h);
    let mut enc = r.gpu.device.create_command_encoder(&Default::default());
    r.base_pass(&mut enc, &targets, &view_buf);
    let g = apollo_11::ue::global::GlobalShaders::parse(
        &a.source
            .read("Engine/GlobalShaderCache-PCD3D_SM5.bin")
            .unwrap(),
    )
    .unwrap();
    let dummies = apollo_11::render::global::Dummies::new(&r.gpu);
    let rect = apollo_11::render::global::rect_buffer(&r.gpu);
    let lt = apollo_11::render::lighting::LightTargets::new(&r.gpu, w, h);
    apollo_11::render::lighting::DepthCopy::new(&r.gpu).run(
        &r.gpu,
        &mut enc,
        &targets.depth,
        &lt.scene_depth,
    );
    let lp = apollo_11::render::global::GlobalProgram::new(
        &r.gpu,
        &g,
        "TDeferredLightVS<false>",
        Some("TDeferredLightPSfalsefalsefalsefalse"),
    )
    .unwrap();
    let sun = world
        .objects
        .iter()
        .position(|o| o.class == "DirectionalLightComponent")
        .unwrap();
    let st = world.component_world(sun, &none);
    let fwd = st.rotation * glam::Vec3::X;
    let intensity = world.objects[sun].f32("Intensity").unwrap_or(10.0);
    eprintln!("sun dir {fwd:?} intensity {intensity}");
    let light = apollo_11::render::lighting::LightParams {
        position: glam::Vec3::ZERO,
        inv_radius: 0.0,
        color: glam::Vec3::splat(intensity),
        falloff_exponent: 0.0,
        direction: -fwd,
        spot_angles: [0.0, 0.0],
        source_radius: 0.0,
        source_length: 0.0,
        min_roughness: world.objects[sun].f32("MinRoughness").unwrap_or(0.08),
        distance_fade_mad: [0.0, 0.0],
        shadow_map_channel_mask: glam::Vec4::ZERO,
    };
    let point = r
        .gpu
        .device
        .create_sampler(&wgpu::SamplerDescriptor::default());
    let mut missing = Vec::new();
    let white = r.gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let wv = white.create_view(&Default::default());
    apollo_11::render::lighting::clear_attenuation(&mut enc, &lt);
    {
        use apollo_11::render::shadows::*;
        let sunobj = &world.objects[sun];
        let settings = CsmSettings {
            radius: sunobj
                .f32("DynamicShadowDistanceMovableLight")
                .unwrap_or(20000.0),
            cascades: sunobj
                .get("DynamicShadowCascades")
                .and_then(|v| {
                    if let apollo_11::ue::Value::Int(i) = v {
                        Some(*i as u32)
                    } else {
                        None
                    }
                })
                .unwrap_or(3),
            distribution_exponent: sunobj.f32("CascadeDistributionExponent").unwrap_or(3.0),
            transition_fraction: sunobj.f32("CascadeTransitionFraction").unwrap_or(0.1),
            shadow_bias: sunobj.f32("ShadowBias").unwrap_or(0.5),
            csm_depth_bias: 20.0,
            transition_scale: 1.0,
        };
        let (_, vm) = view::view_uniforms(&cam, &p, None);
        let rot = cam.view_rotation().inverse();
        let vf = ViewFrustum {
            origin: cam.location,
            right: rot.x_axis.truncate(),
            up: rot.y_axis.truncate(),
            forward: rot.z_axis.truncate(),
            m00: vm.proj.x_axis.x,
            m11: vm.proj.y_axis.y,
            near: cam.near,
        };
        let size: u32 = std::env::var("SHADOW_RES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(4096);
        let cs = cascades(&settings, &vf, fwd, size);
        eprintln!(
            "cascades: {:?}",
            cs.iter()
                .map(|c| (c.split_near, c.split_far, c.radius, c.depth_bias))
                .collect::<Vec<_>>()
        );
        let st = ShadowTargets::new(&r.gpu, size);
        let dc = apollo_11::render::lighting::DepthCopy::new(&r.gpu);
        let mark = apollo_11::render::global::GlobalProgram::new(
            &r.gpu,
            &g,
            "FShadowProjectionNoTransformVS",
            None,
        )
        .unwrap();
        let sp = apollo_11::render::global::GlobalProgram::new(
            &r.gpu,
            &g,
            "FShadowProjectionNoTransformVS",
            Some("FShadowProjectionPS5false"),
        )
        .unwrap();
        let inv = vm.translated_world_to_clip.inverse();
        for c in &cs {
            r.shadow_depth(&mut enc, &st, c, &view_buf, vm.pre_view_translation);
            copy_depth(&r.gpu, &mut enc, &dc, &st);
            project(
                &r.gpu,
                &mut enc,
                &mark,
                &sp,
                &dummies,
                &targets,
                &lt,
                &st,
                c,
                &view_buf,
                vm.proj,
                inv,
                vm.pre_view_translation,
                sunobj.f32("ShadowSharpen").unwrap_or(0.0),
                &point,
                &mut missing,
            );
            r.gpu.queue.submit([std::mem::replace(
                &mut enc,
                r.gpu.device.create_command_encoder(&Default::default()),
            )
            .finish()]);
        }
    }
    apollo_11::render::lighting::directional_light(
        &r.gpu,
        &mut enc,
        &lp,
        &dummies,
        &rect,
        &targets,
        &lt,
        &view_buf,
        &light,
        &point,
        &wv,
        &mut missing,
    );
    eprintln!("light pass missing: {missing:?}");
    // --- post: LUT, exposure, tonemapper into an 8-bit target
    let post_settings = apollo_11::render::post::PostSettings::from_world(&world, &|_| None);
    eprintln!(
        "luts {:?} exposure bias {} min {} max {}",
        post_settings.luts,
        post_settings.f("AutoExposureBias"),
        post_settings.f("AutoExposureMinBrightness"),
        post_settings.f("AutoExposureMaxBrightness")
    );
    let post = apollo_11::render::post::Post::new(&r.gpu, &g).unwrap();
    let lut_tex = post_settings.luts.last().cloned();
    let lut_view = lut_tex.as_ref().map(|(p, _)| {
        let (pk, i) = a.object(p).unwrap();
        let t = apollo_11::ue::tex::load(&pk, i).unwrap();
        eprintln!(
            "LUT {} {}x{} {:?} srgb {}",
            p,
            t.width,
            t.height,
            t.format,
            t.srgb()
        );
        apollo_11::gpu::upload(&r.gpu, &t, 0).create_view(&Default::default())
    });
    post.combine_luts(
        &r.gpu,
        &mut enc,
        &dummies,
        lut_view.as_ref(),
        lut_tex.map_or(0.0, |l| l.1),
        glam::Vec4::ONE,
        glam::Vec4::ZERO,
        &mut missing,
    );
    r.gpu.queue.submit([std::mem::replace(
        &mut enc,
        r.gpu.device.create_command_encoder(&Default::default()),
    )
    .finish()]);
    let exposure = exposure_of(&r.gpu, &targets.scene_color, w, h, &post_settings);
    eprintln!("exposure {exposure}");
    post.set_exposure(&r.gpu, exposure);
    let ldr = r.gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ldr"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let scv = targets.scene_color.create_view(&Default::default());
    post.tonemap(
        &r.gpu,
        &mut enc,
        &dummies,
        &post_settings,
        &scv,
        None,
        (w, h),
        &ldr.create_view(&Default::default()),
        wgpu::TextureFormat::Rgba8Unorm,
        0,
        &mut missing,
    );
    eprintln!("post missing: {missing:?}");
    let tex = match which.as_str() {
        "LDR" => &ldr,
        "SC" => &targets.scene_color,
        "A" => &targets.gbuffer[0],
        "B" => &targets.gbuffer[1],
        "D" => &targets.gbuffer[3],
        "E" => &targets.gbuffer[4],
        _ => &targets.gbuffer[2],
    };
    let bpp = if tex.format() == wgpu::TextureFormat::Rgba16Float {
        8
    } else {
        4
    };
    let row = (w * bpp).div_ceil(256) * 256;
    let buf = r.gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (row * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    r.gpu.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    r.gpu
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let data = buf.slice(..).get_mapped_range().unwrap();
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let o = (y * row + x * bpp) as usize;
            if bpp == 8 {
                for c in 0..4 {
                    let v =
                        half::f16::from_le_bytes([data[o + 2 * c], data[o + 2 * c + 1]]).to_f32();
                    let v = if c == 3 {
                        1.0
                    } else {
                        (v.max(0.0) / (1.0 + v.max(0.0))).powf(1.0 / 2.2)
                    };
                    px.push((v * 255.0) as u8);
                }
            } else if tex.format() == wgpu::TextureFormat::Rgb10a2Unorm {
                let v = u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
                px.extend([
                    ((v & 1023) >> 2) as u8,
                    (((v >> 10) & 1023) >> 2) as u8,
                    (((v >> 20) & 1023) >> 2) as u8,
                    255,
                ]);
            } else {
                px.extend([data[o], data[o + 1], data[o + 2], 255]);
            }
        }
    }
    let f = std::fs::File::create(&out).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&px).unwrap();
    eprintln!("wrote {out}");
}
fn env_logger_init() {}

/// UE 4.2 eye adaptation steady state from a CPU histogram of log2 luminance.
fn exposure_of(
    gpu: &apollo_11::gpu::Gpu,
    tex: &wgpu::Texture,
    w: u32,
    h: u32,
    s: &apollo_11::render::post::PostSettings,
) -> f32 {
    let row = (w * 8).div_ceil(256) * 256;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (row * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let d = buf.slice(..).get_mapped_range().unwrap();
    let (lmin, lmax) = (s.f("HistogramLogMin"), s.f("HistogramLogMax"));
    let mut hist = [0f32; 64];
    for y in 0..h {
        for x in 0..w {
            let o = (y * row + x * 8) as usize;
            let c: Vec<f32> = (0..3)
                .map(|k| half::f16::from_le_bytes([d[o + 2 * k], d[o + 2 * k + 1]]).to_f32())
                .collect();
            let l = c[0].max(c[1]).max(c[2]).max(1e-6);
            let t = ((l.log2() - lmin) / (lmax - lmin)).clamp(0.0, 1.0);
            hist[((t * 63.0) as usize).min(63)] += 1.0;
        }
    }
    let total: f32 = hist.iter().sum();
    let (lo, hi) = (
        s.f("AutoExposureLowPercent") * 0.01 * total,
        s.f("AutoExposureHighPercent") * 0.01 * total,
    );
    let (mut acc, mut sum, mut n) = (0.0f32, 0.0f32, 0.0f32);
    for (i, &c) in hist.iter().enumerate() {
        let take = (acc + c).min(hi) - acc.max(lo);
        if take > 0.0 {
            let ll = lmin + (i as f32 + 0.5) / 64.0 * (lmax - lmin);
            sum += ll * take;
            n += take;
        }
        acc += c;
    }
    let avg = if n > 0.0 { (sum / n).exp2() } else { 1.0 };
    let target = avg.clamp(
        s.f("AutoExposureMinBrightness"),
        s.f("AutoExposureMaxBrightness"),
    );
    eprintln!("avg luminance {avg} target {target}");
    s.f("AutoExposureBias").exp2() / target.max(0.0001)
}
