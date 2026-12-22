//! Peak heap during Demo::load: `peakmem <Sushi.ati>`.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
struct Count;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Count {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let c = CUR.fetch_add(l.size(), Relaxed) + l.size();
        PEAK.fetch_max(c, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        CUR.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        if n > l.size() {
            let c = CUR.fetch_add(n - l.size(), Relaxed) + n - l.size();
            PEAK.fetch_max(c, Relaxed);
        } else {
            CUR.fetch_sub(l.size() - n, Relaxed);
        }
        unsafe { System.realloc(p, l, n) }
    }
}
#[global_allocator]
static A: Count = Count;
fn mb(n: usize) -> String {
    format!("{:.0} MB", n as f64 / 1e6)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let gpu = pollster::block_on(sushi_engine::gpu::Gpu::headless())?;
    let base = CUR.load(Relaxed);
    PEAK.store(base, Relaxed);
    let data = std::fs::read(std::env::args().nth(1).unwrap())?;
    let archive = {
        let bytes = data;
        sushi_engine::Archive::open(&bytes)?
    };
    println!(
        "open: peak {} held {}",
        mb(PEAK.load(Relaxed) - base),
        mb(CUR.load(Relaxed) - base)
    );
    let demo = sushi_engine::demo::Demo::from_archive(&gpu, &archive)?;
    drop(archive);
    println!(
        "load: peak {} after {}",
        mb(PEAK.load(Relaxed) - base),
        mb(CUR.load(Relaxed) - base)
    );
    drop(demo);
    Ok(())
}
