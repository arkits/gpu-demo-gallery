#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), design_garage::Error> {
    design_garage::native::run()
}

#[cfg(target_arch = "wasm32")]
fn main() {}
