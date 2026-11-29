//! Packs what the demo reads: `cargo run --example pack -- DEMO_FOLDER OUT [verify]`.
//! The demo is loaded once (offscreen) to learn which files it reads; with `verify`, OUT
//! (a pack, possibly xz-compressed) is opened and loaded instead.
use human_head::{App, Files};

fn device() -> (wgpu::Device, wgpu::Queue) {
    let instance = wgpu::Instance::default();
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .expect("adapter");
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .expect("device")
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (dir, out) = (&a[0], &a[1]);
    let (d, q) = device();
    if a.get(2).map(String::as_str) == Some("verify") {
        let files = Files::open(&std::fs::read(out).expect("pack")).expect("pack");
        App::new(&files, d, q, (640, 400), &mut |_| {}).expect("demo loads from the pack");
        eprintln!("{out}: {} files, loads", files.names().count());
        return;
    }
    let files = Files::from_dir(std::path::Path::new(dir)).expect("demo folder");
    App::new(&files, d, q, (640, 400), &mut |_| {}).expect("demo loads");
    let names = files.reads();
    let pack = files.pack(&names).expect("pack");
    std::fs::write(out, &pack).expect("write");
    eprintln!("{out}: {} files, {} bytes", names.len(), pack.len());
}
