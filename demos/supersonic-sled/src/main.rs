fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let data = std::env::args()
            .skip_while(|a| a != "--data")
            .nth(1)
            .map(std::path::PathBuf::from)
            .unwrap_or_else(supersonic_sled::scene::installed_data_path);
        supersonic_sled::native::run(data);
    }
}
