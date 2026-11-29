//! `pack DATA OUT [verify]`: load the demo once to learn which files it reads and pack
//! them; with `verify`, load the demo from OUT (possibly xz-compressed) instead.
use supersonic_sled::app::Demo;
use supersonic_sled::scene::{DirFs, Fs, RecordFs};

fn device() -> (wgpu::Device, wgpu::Queue) {
    let inst = wgpu::Instance::default();
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).unwrap();
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: supersonic_sled::native::features(&adapter),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .unwrap()
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (dir, out) = (&a[0], &a[1]);
    let (d, q) = device();
    let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
    if a.get(2).map(String::as_str) == Some("verify") {
        let fs = supersonic_sled::pack::unpack(&std::fs::read(out).unwrap()).unwrap();
        let demo = Demo::new(&fs, d, q, fmt, (640, 360));
        eprintln!(
            "{out}: {} files, {} warnings",
            fs.files.len(),
            demo.r.warnings.len()
        );
        return;
    }
    let dfs = DirFs::new(std::path::Path::new(dir));
    let fs = RecordFs {
        inner: &dfs,
        seen: Default::default(),
    };
    let _demo = Demo::new(&fs, d, q, fmt, (640, 360));
    let mut names: Vec<String> = fs.seen.lock().unwrap().iter().cloned().collect();
    for extra in supersonic_sled::app::EXTRA_FILES
        .iter()
        .copied()
        .chain(supersonic_sled::app::sound_files())
    {
        if dfs.read(extra).is_some() && !names.iter().any(|n| n == extra) {
            names.push(extra.to_string());
        }
    }
    let pack = supersonic_sled::pack::pack(&dfs, &names).unwrap();
    std::fs::write(out, &pack).unwrap();
    eprintln!("{out}: {} files, {} bytes", names.len(), pack.len());
}
