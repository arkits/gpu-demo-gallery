fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let data = std::env::args()
            .skip_while(|a| a != "--data")
            .nth(1)
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/data"))
            });
        supersonic_sled::native::run(data);
    }
}
