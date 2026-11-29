use glam::{Mat4, Vec3};
use std::collections::{HashMap, HashSet};
use supersonic_sled::render::{FrameIn, Renderer, camera_mats};
use supersonic_sled::scene::{DirFs, Scene};
use supersonic_sled::xform::Hierarchy;

fn main() {
    env_logger_lite();
    let a: Vec<String> = std::env::args().collect();
    let out = a.get(1).cloned().unwrap_or("target/shot.png".into());
    let (w, h) = (1280u32, 720u32);
    let fs = DirFs::new(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data"
    )));
    let mut scene = Scene::load(&fs).unwrap();
    let sliders = supersonic_sled::sliders::Sliders::load(&fs);
    eprintln!("sliders applied: {}", sliders.apply(&mut scene));
    let mut hier = Hierarchy::default();
    for t in scene.list("transforms") {
        hier.add_tree(t, None);
    }
    hier.set_bind_pose();
    let inst = wgpu::Instance::default();
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).unwrap();
    let want = wgpu::Features::TEXTURE_COMPRESSION_BC
        | wgpu::Features::FLOAT32_FILTERABLE
        | wgpu::Features::DEPTH_CLIP_CONTROL
        | wgpu::Features::DUAL_SOURCE_BLENDING
        | wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER
        | wgpu::Features::POLYGON_MODE_LINE;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features() & want,
        required_limits: wgpu::Limits {
            max_bind_groups: 4,
            ..adapter.limits()
        },
        ..Default::default()
    }))
    .unwrap();
    device.on_uncaptured_error(std::sync::Arc::new(|e| eprintln!("wgpu: {e}")));
    let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut r = Renderer::new(device, queue, fmt, (w, h));
    let t0 = std::time::Instant::now();
    r.build(&fs, &scene, &hier, false);
    eprintln!("built in {:?}", t0.elapsed());
    eprint!("{}", r.summary());
    for wn in &r.warnings {
        eprintln!("warn: {wn}");
    }
    // Camera preset 0 (cameraPresets.txt): orbit about lookAt.
    let nums: Vec<f32> = a.iter().skip(2).filter_map(|s| s.parse().ok()).collect();
    let (pitch, yaw, dist) = (
        nums.first().copied().unwrap_or(-0.317966),
        nums.get(1).copied().unwrap_or(-0.769527),
        nums.get(2).copied().unwrap_or(114.765),
    );
    let look = Vec3::new(
        nums.get(3).copied().unwrap_or(-5.10171),
        nums.get(4).copied().unwrap_or(10.4645),
        nums.get(5).copied().unwrap_or(-5.80433),
    );
    let rot = Mat4::from_rotation_y(yaw) * Mat4::from_rotation_x(pitch);
    let pos = look + rot.transform_vector3(Vec3::new(0.0, 0.0, dist));
    let cam_world = Mat4::from_translation(pos) * rot;
    if let Some(i) = hier.get("MainCamShape") {
        hier.xf[i].override_world = Some(cam_world);
    }
    hier.update();
    hier.store_prev();
    let mut cams = HashMap::new();
    for c in scene.list("cameras") {
        cams.insert(c.name.clone(), camera_mats(c, &hier, w as f32 / h as f32));
    }
    let target = r.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: fmt,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let depth = r.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth24PlusStencil8,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let hidden = HashSet::new();
    let floats = sliders.color_correct();
    let fr = FrameIn {
        h: &hier,
        time: 0.0,
        cams: &cams,
        hidden: &hidden,
        floats: &floats,
    };
    r.render(
        &fr,
        &target.create_view(&Default::default()),
        &depth.create_view(&Default::default()),
    );
    let which = std::env::var("SHOT_TEX").ok();
    let (tex, tw, th, bpp) = match &which {
        Some(n) => {
            let t = &r.textures[n];
            (
                &t.tex,
                t.size.0,
                t.size.1,
                t.format.block_copy_size(None).unwrap_or(4),
            )
        }
        None => (&target, w, h, 4),
    };
    let row = (tw * bpp).div_ceil(256) * 256;
    let buf = r.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (row * th) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = r.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: tw,
            height: th,
            depth_or_array_layers: 1,
        },
    );
    r.queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    r.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buf.slice(..).get_mapped_range().unwrap();
    let mut px = Vec::new();
    for y in 0..th {
        let rowd = &data[(y * row) as usize..(y * row + tw * bpp) as usize];
        if bpp == 8 {
            for c in rowd.chunks(8) {
                for k in 0..4 {
                    let v = half::f16::from_le_bytes([c[2 * k], c[2 * k + 1]]).to_f32();
                    let v = if k == 3 {
                        1.0
                    } else {
                        v.clamp(0.0, 1.0).powf(1.0 / 2.2)
                    };
                    px.push((v * 255.0) as u8);
                }
            }
        } else {
            px.extend_from_slice(rowd);
        }
    }
    let f = std::fs::File::create(&out).unwrap();
    let mut e = png::Encoder::new(f, tw, th);
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data(&px).unwrap();
    eprintln!("wrote {out}");
}

fn env_logger_lite() {}
