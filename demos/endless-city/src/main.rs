#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), endless_city::Error> {
    endless_city::native::run()
}

#[cfg(target_arch = "wasm32")]
fn main() {}
