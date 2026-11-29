//! Packs the pak files the demo reads for the web, split for the 25 MiB
//! Pages limit (before xz): `pack OUTDIR` then `pack OUTDIR verify`.
//! The list is found by running the demo (load, then a frame every two
//! seconds through the camera sequence) on a source that records reads.
use apollo_11::app::Demo;
use apollo_11::gpu::Gpu;
use apollo_11::ue::{Assets, MemSource, PakFile, Source, write_pack};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;

const PART: usize = 22 << 20;
const PAK: &str = "data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak";

struct Rec(PakFile, Rc<RefCell<BTreeSet<String>>>);
impl Source for Rec {
    fn exists(&self, p: &str) -> bool {
        let e = self.0.exists(p);
        if e {
            self.1.borrow_mut().insert(p.to_string());
        }
        e
    }
    fn read(&self, p: &str) -> Option<Vec<u8>> {
        let r = self.0.read(p);
        if r.is_some() {
            self.1.borrow_mut().insert(p.to_string());
        }
        r
    }
}

fn used() -> BTreeSet<String> {
    let seen = Rc::new(RefCell::new(BTreeSet::new()));
    let pak = PakFile::open(Path::new(PAK)).unwrap();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let gpu = pollster::block_on(Gpu::new(&instance, None)).unwrap();
    let mut demo = Demo::new(Assets::new(Box::new(Rec(pak, seen.clone()))), gpu, (320, 180), 1024).unwrap();
    let g = &demo.frame.r.gpu;
    let tex = g.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: 320, height: 180, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let len = demo.matinee.as_ref().map_or(10.0, |m| m.length);
    let mut t = 0.0;
    while t < len {
        demo.time = t;
        demo.render(&view, wgpu::TextureFormat::Rgba8Unorm);
        t += 2.0;
    }
    let _ = demo.frame.r.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let s = seen.borrow().clone();
    s
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = Path::new(args.first().ok_or("usage: pack OUTDIR [verify]")?);
    let part = |n: usize| out.join(format!("apollo-11-{n}.pack"));
    let pak = PakFile::open(Path::new(PAK)).map_err(|e| e.to_string())?;
    match args.get(1).map(String::as_str) {
        None => {
            let files = used();
            std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
            std::fs::write(out.join("files.txt"), files.iter().cloned().collect::<Vec<_>>().join("\n")).map_err(|e| e.to_string())?;
            let data: Vec<(String, Vec<u8>)> = files.into_iter().map(|p| { let d = pak.read(&p).unwrap(); (p, d) }).collect();
            // Pieces of at most PART bytes, largest first, then fill.
            let mut pieces: Vec<(usize, usize, usize)> = Vec::new();
            for (i, f) in data.iter().enumerate() {
                let mut off = 0;
                while off < f.1.len() || off == 0 {
                    let len = (f.1.len() - off).min(PART - 64 - f.0.len());
                    pieces.push((i, off, len));
                    off += len;
                    if len == 0 {
                        break;
                    }
                }
            }
            pieces.sort_by_key(|p| std::cmp::Reverse(p.2));
            let mut groups: Vec<(Vec<(usize, usize, usize)>, usize)> = Vec::new();
            for pc in pieces {
                let len = pc.2 + data[pc.0].0.len() + 16;
                match groups.iter_mut().find(|g| g.1 + len <= PART) {
                    Some(g) => {
                        g.0.push(pc);
                        g.1 += len;
                    }
                    None => groups.push((vec![pc], len + 8)),
                }
            }
            let total: usize = data.iter().map(|f| f.1.len()).sum();
            for (n, (g, _)) in groups.iter().enumerate() {
                let v: Vec<(&str, usize, usize, &[u8])> = g.iter().map(|&(i, off, len)| (data[i].0.as_str(), data[i].1.len(), off, &data[i].1[off..off + len])).collect();
                std::fs::write(part(n), write_pack(&v)).map_err(|e| e.to_string())?;
            }
            println!("{} files, {} MiB, in {} parts", data.len(), total >> 20, groups.len());
            Ok(())
        }
        Some("verify") => {
            let list = std::fs::read_to_string(out.join("files.txt")).map_err(|e| e.to_string())?;
            let mut m = MemSource::default();
            let mut n = 0;
            while part(n).exists() {
                m.add_pack(&std::fs::read(part(n)).map_err(|e| e.to_string())?)?;
                n += 1;
            }
            if !m.incomplete().is_empty() {
                return Err(format!("incomplete: {:?}", m.incomplete()));
            }
            let count = m.len();
            for p in list.lines() {
                if m.read(p) != pak.read(p) {
                    return Err(format!("{p} differs"));
                }
            }
            println!("{n} parts: {count} files match");
            Ok(())
        }
        Some(o) => Err(format!("unknown {o}")),
    }
}
