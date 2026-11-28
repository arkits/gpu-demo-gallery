//! Renders a frame to PNG: `cargo run --example shot -- SECONDS OUT.png`.
use std::path::PathBuf;

use nv_engine::gl::Gpu;
use nv_engine::load::Assets;

struct Dir(PathBuf);
impl Assets for Dir {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(path)).ok()
    }
}

fn main() {
    let t: f64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let out = std::env::args().nth(2).unwrap_or_else(|| "target/shot.png".into());
    let assets = Dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data"));
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).unwrap();
    let gpu = pollster::block_on(Gpu::from_adapter(&adapter)).unwrap();
    gpu.device.on_uncaptured_error(std::sync::Arc::new(|e| eprintln!("wgpu: {e}")));
    let mut v = vulcan::load(&assets, gpu, &mut |s| eprintln!("loading {s}")).unwrap();
    if std::env::var("NV_LIST").is_ok() {
        for p in &v.world.passes {
            let t = |i: Option<usize>| i.map(|i| { let t = &v.world.textures[i]; format!("{} {:?} fmt {}", t.name, t.source, t.format) });
            eprintln!("pass {} color {:?} depth {:?} cam {:?} scene_shapes {} shapes {}", p.name, t(p.color), t(p.depth), p.camera, p.use_scene_shapes, p.shapes.len());
        }
        for s in &v.world.shapes {
            let st = &s.settings[0];
            let name = |i: Option<usize>| i.map(|i| v.world.shaders[i].name.clone()).unwrap_or_default();
            eprintln!("{} set {} type {} {} {}", s.name, st.sort_set, st.sort_type, name(st.vertex), name(st.fragment));
        }
        for a in &v.world.animations {
            eprintln!("anim {}", a.name);
        }
        for a in &v.world.animations {
            eprintln!("anim '{}' scale {} start {} channels {}", a.name, a.time_scale, a.start, a.channels.len());
            for c in a.channels.iter().take(3) {
                if let nv_engine::anim::Target::Vec3 { node, field, curves } = c {
                    eprintln!("  {node}.{field} -> {:?} at10 {:?}", v.world.transform(node), curves.iter().map(|c| c.as_ref().map(|c| (c.at(10.0), c.keys.len(), c.start, c.stop))).collect::<Vec<_>>());
                }
            }
        }
        for c in &v.world.cameras {
            eprintln!("camera {}", c.name);
        }
    }
    if let Ok(n) = std::env::var("NV_PARAMS") {
        for s in v.world.shapes.iter().filter(|s| s.name == n) {
            eprintln!("{:#?}", s.settings);
            eprintln!("transform {:?} geoms {:?}", s.transform, s.geometries);
        }
    }
    let mut demo = vulcan::demo::Demo::new(&mut v);
    // The clock steps by a thirtieth of a second, as frames would.
    let mut now = 0.0;
    while now < t {
        demo.frame(&mut v, now);
        now += 1.0 / 30.0;
    }
    demo.frame(&mut v, t);
    v.draw(&mut demo).unwrap();
    if std::env::var("NV_DEBUG").is_ok() {
        eprintln!("movie {} anim {:?}", demo.movie_time, demo.anim);
        for tr in v.world.transforms.iter().filter(|t| t.name.contains("cam") || t.name.contains("camera")) {
            eprintln!("{} {:?} parent {:?}", tr.name, tr.kind, tr.parent.map(|p| v.world.transforms[p].name.clone()));
        }
        for a in &v.world.animations {
            eprintln!("anim '{}' scale {} start {} channels {}", a.name, a.time_scale, a.start, a.channels.len());
            for c in a.channels.iter().take(3) {
                if let nv_engine::anim::Target::Vec3 { node, field, curves } = c {
                    eprintln!("  {node}.{field} -> {:?} at10 {:?}", v.world.transform(node), curves.iter().map(|c| c.as_ref().map(|c| (c.at(10.0), c.keys.len(), c.start, c.stop))).collect::<Vec<_>>());
                }
            }
        }
        eprintln!("movie {} anim {:?}", demo.movie_time, demo.anim);
        for c in &v.world.cameras {
            eprintln!("{} pos {:?} ori {:?} fov {} eye {:?} dir {:?} tr {:?}", c.name, c.position, c.orientation, c.fov, c.eye, c.dir, c.transform);
        }
    }
    // NV_DUMP=texture: write that render target instead of the window.
    let src = std::env::var("NV_DUMP").ok().and_then(|n| v.world.texture(&n)).and_then(|t| v.textures[t]);
    let (w, h) = match src {
        Some(t) => (v.gl.textures[t].as_ref().unwrap().width, v.gl.textures[t].as_ref().unwrap().height),
        None => v.gl.window,
    };
    let buffer = v.gl.gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (w * h * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    v.gl.submit(|enc, gl| {
        enc.copy_texture_to_buffer(
            match src { Some(t) => gl.textures[t].as_ref().unwrap().texture.as_image_copy(), None => gl.window_color.texture.as_image_copy() },
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
    });
    buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    v.gl.gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buffer.slice(..).get_mapped_range().unwrap().to_vec();
    let mut img = vec![0u8; data.len()];
    for y in 0..h as usize {
        img[(h as usize - 1 - y) * w as usize * 4..(h as usize - y) * w as usize * 4].copy_from_slice(&data[y * w as usize * 4..(y + 1) * w as usize * 4]);
    }
    for p in img.chunks_exact_mut(4) {
        p[3] = 255;
    }
    let f = std::fs::File::create(&out).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data(&img).unwrap();
    eprintln!("{} draws, wrote {out}", v.draws);
}
