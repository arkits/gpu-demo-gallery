//! Headless run: `run OUT.png SECONDS [PRESET] [THRUST_FROM]`.
use supersonic_sled::app::{Demo, Key};
use supersonic_sled::scene::DirFs;

pub fn device() -> (wgpu::Device, wgpu::Queue) {
    let inst = wgpu::Instance::default();
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).unwrap();
    let want = wgpu::Features::TEXTURE_COMPRESSION_BC
        | wgpu::Features::FLOAT32_FILTERABLE
        | wgpu::Features::DEPTH_CLIP_CONTROL
        | wgpu::Features::DUAL_SOURCE_BLENDING
        | wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER
        | wgpu::Features::POLYGON_MODE_LINE;
    let (d, q) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: adapter.features() & want,
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .unwrap();
    d.on_uncaptured_error(std::sync::Arc::new(|e| eprintln!("wgpu: {e}")));
    (d, q)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let out = a.get(1).cloned().unwrap_or("target/run.png".into());
    let secs: f64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(5.0);
    let preset: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    let (w, h): (u32, u32) = std::env::var("SIZE")
        .ok()
        .and_then(|s| {
            let v: Vec<u32> = s.split("x").filter_map(|x| x.parse().ok()).collect();
            (v.len() == 2).then(|| (v[0], v[1]))
        })
        .unwrap_or((1280, 720));
    let dfs = DirFs::new(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/data"
    )));
    let fs = supersonic_sled::scene::RecordFs {
        inner: &dfs,
        seen: Default::default(),
    };
    let (d, q) = device();
    let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut demo = Demo::new(&fs, d, q, fmt, (w, h));
    if preset >= 100 {
        demo.cams.auto();
    } else {
        demo.cams.select_preset(preset);
    }
    if std::env::var("WARN").is_ok() {
        for w in &demo.r.warnings {
            eprintln!("warn: {w}");
        }
        for n in demo
            .r
            .shape_names()
            .iter()
            .filter(|n| n.starts_with("pilot:"))
        {
            eprintln!("draw {n}");
        }
    }
    if let Ok(hide) = std::env::var("HIDE") {
        let names: Vec<String> = demo.r.shape_names();
        for n in names {
            if hide.split(',').any(|p| n.starts_with(p)) {
                demo.hidden.insert(n);
            }
        }
    }
    if std::env::var("SUMMARY").is_ok() {
        eprintln!("{}", demo.r.summary());
    }
    let target = demo.r.device.create_texture(&wgpu::TextureDescriptor {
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
    let view = target.create_view(&Default::default());
    let dt = 1.0 / 60.0;
    let frames = (secs / dt) as usize;
    let thrust_from: f64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    for i in 0..frames {
        let t = i as f64 * dt;
        let brake_at: f64 = std::env::var("BRAKE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(f64::MAX);
        if t >= brake_at {
            if demo.held.contains(&Key::Up) {
                demo.key(Key::Up, false);
            }
            if !demo.held.contains(&Key::Down) {
                demo.key(Key::Down, true);
            }
        } else if t >= thrust_from && !demo.held.contains(&Key::Up) {
            demo.key(Key::Up, true);
        }
        if let Some(r) = std::env::var("RESET")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
        {
            if (t - r).abs() < dt / 2.0 {
                demo.key(Key::Up, false);
                demo.key(Key::Enter, true);
                demo.key(Key::Enter, false);
            }
        }
        // ARCH=t: start the arch event at t (it needs > 750 m/s otherwise).
        if let Some(a) = std::env::var("ARCH")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
        {
            if (t - a).abs() < dt / 2.0 {
                let d = &mut demo.sim.destruct;
                d.arch_started = true;
                d.arch_start = d.time;
                if let Some(s) = demo.debris.get(supersonic_sled::debris::Which::Arch) {
                    s.start(demo.time);
                }
            }
        }
        // BLAST=t: press B (the bridge demolition) at t.
        if let Some(a) = std::env::var("BLAST")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
        {
            if (t - a).abs() < dt / 2.0 {
                demo.key(Key::Char('b'), true);
                demo.key(Key::Char('b'), false);
            }
        }
        // BOOM=t: press the "!" button at t.
        if let Some(a) = std::env::var("BOOM")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
        {
            if (t - a).abs() < dt / 2.0 {
                demo.press("!");
            }
        }
        if let Ok(c) = std::env::var("CAM") {
            let v: Vec<f32> = c.split(',').filter_map(|x| x.parse().ok()).collect();
            let follow = demo.h.world("s_p:sled:Chasis").w_axis.truncate();
            let look = if v.len() >= 6 {
                glam::Vec3::new(v[3], v[4], v[5])
            } else {
                follow
            };
            demo.cams.target = supersonic_sled::camera::Shot {
                pitch: v[0],
                yaw: v[1],
                distance: v[2],
                look_at: look,
                speed: 1e6,
                shadow_rig: "Dude".into(),
                ..Default::default()
            };
        }
        if let Ok(c) = std::env::var("CLICK") {
            let v: Vec<f32> = c.split(',').filter_map(|x| x.parse().ok()).collect();
            if v.len() == 3 && (t - v[2] as f64).abs() < dt / 2.0 {
                demo.click(glam::Vec3::new(v[0], v[1], 0.0), true, (w, h));
                demo.click(glam::Vec3::new(v[0], v[1], 0.0), false, (w, h));
            }
        }
        demo.frame(dt, &view, (w, h));
        if i % 60 == 0 {
            let p = demo.h.world("s_p:sled:Chasis").w_axis;
            eprintln!(
                "t={t:5.2} pos=({:7.2},{:7.2},{:8.2}) speed={:6.1} thrust={:7.0}",
                p.x, p.y, p.z, demo.sim.sled.speed, demo.sim.sled.thrust
            );
            let w = &demo.sim;
            let on: Vec<String> = ["Bridge", "Rubble", "Track", "Shack", "Slot", "Arch"]
                .iter()
                .map(|k| {
                    let (n, e) = (0..w.actors.len())
                        .filter(|&i| format!("{:?}", w.actors[i].piece) == format!("Some({k})"))
                        .fold((0, 0), |(n, e), i| (n + 1, e + w.enabled(i) as usize));
                    format!("{k} {e}/{n}")
                })
                .collect();
            let sk: String = (0..w.skids.len())
                .map(|k| if w.skids[k].broken { 'x' } else { '-' })
                .collect();
            eprintln!(
                "      pieces: {} | joints {} | skids {sk} expl {} | emitters {} particles {}",
                on.join(", "),
                w.breakable.iter().filter(|b| b.joint.is_some()).count(),
                w.destruct.explode,
                demo.particles.emitters.len(),
                demo.particles.count()
            );
        }
    }
    if std::env::var("PDUMP").is_ok() {
        let p = &demo.particles;
        for i in 0..p.pos.len() {
            if p.var[i][0] as usize == 9 || p.var[i][0] as usize == 8 {
                eprintln!("p {:?} v {:?} var {:?}", p.pos[i], p.vel[i], p.var[i]);
            }
        }
    }
    if let Ok(name) = std::env::var("FDUMP") {
        let t = &demo.r.textures[&name];
        eprintln!("{name} {:?} {:?}", t.format, t.size);
        let (w, h) = t.size;
        let bpp = t.format.block_copy_size(None).unwrap_or(4);
        let row = (w * bpp).div_ceil(256) * 256;
        let d = &demo.r.device;
        let buf = d.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = d.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            t.tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        demo.r.queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        d.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buf.slice(..).get_mapped_range().unwrap();
        for fy in [0.1f32, 0.3, 0.5, 0.7, 0.9] {
            let mut line = String::new();
            for fx in [0.1f32, 0.3, 0.5, 0.7, 0.9] {
                let (x, y) = ((fx * w as f32) as u32, (fy * h as f32) as u32);
                let o = (y * row + x * bpp) as usize;
                let v = if bpp == 2 {
                    let b = u16::from_le_bytes([data[o], data[o + 1]]) as u32;
                    let (sg, e, m) = ((b >> 15) & 1, (b >> 10) & 31, b & 1023);
                    let x = if e == 0 {
                        (m as f32) * 2f32.powi(-24)
                    } else if e == 31 {
                        f32::INFINITY
                    } else {
                        f32::from_bits(((e + 112) << 23) | (m << 13))
                    };
                    if sg == 1 { -x } else { x }
                } else {
                    f32::from_le_bytes(data[o..o + 4].try_into().unwrap())
                };
                line += &format!("{v:10.2}");
            }
            eprintln!("{line}");
        }
    }
    supersonic_sled::shot::save(&demo.r.device, &demo.r.queue, &target, &out);
    eprintln!("wrote {out}");
    if let Ok(p) = std::env::var("RECORD") {
        let list: Vec<String> = fs.seen.lock().unwrap().iter().cloned().collect();
        std::fs::write(p, list.join("\n")).unwrap();
    }
}
