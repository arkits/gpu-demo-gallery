//! Port of NVIDIA's Cascades demo (GeForce 8, Direct3D 10). See `docs/ENGINE.md`.
// Constants are the executable's own bits; loops follow its code.
#![allow(
    clippy::excessive_precision,
    clippy::needless_range_loop,
    clippy::should_implement_trait
)]
pub mod data;
pub mod field;
pub mod files;
pub mod image;
pub mod nma;
pub mod preset;
pub mod rng;

pub type Error = Box<dyn std::error::Error>;
pub mod args;
pub mod bugs;
pub mod camera;
pub mod demo;
pub mod fly;
pub mod gpu;
pub mod listen;
pub mod panel;
mod player;
pub mod random;
pub mod render;
pub mod rock;
pub mod scene;
pub mod slices;
pub mod state;
pub mod water;
#[cfg(target_arch = "wasm32")]
mod web;

pub use player::Player;
