//! Port of NVIDIA's Cascades demo (GeForce 8, Direct3D 10). See `docs/ENGINE.md`.
pub mod data;
pub mod field;
pub mod files;
pub mod image;
pub mod nma;
pub mod preset;
pub mod rng;

pub type Error = Box<dyn std::error::Error>;
pub mod gpu;
pub mod slices;
pub mod render;
pub mod rock;
pub mod args;
pub mod camera;
pub mod demo;
pub mod scene;
pub mod random;
pub mod state;
pub mod water;
mod player;
#[cfg(target_arch = "wasm32")]
mod web;

pub use player::Player;
