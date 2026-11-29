#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    gsync_pendulum::native::run()
}

#[cfg(target_arch = "wasm32")]
fn main() {}
