mod assets;
mod render;
mod sim;

#[cfg(not(target_arch = "wasm32"))]
pub mod native;
#[cfg(target_arch = "wasm32")]
mod web;

type Error = Box<dyn std::error::Error>;
