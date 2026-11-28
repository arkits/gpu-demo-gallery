//! Port of the Matrox G400 Tech Demo (Matrox.exe, 1999). See `docs/ENGINE.md`.
pub mod d3d;
pub mod data;
pub mod demo;
#[macro_use]
pub mod dk;
pub mod dsc;
pub mod particles;
pub mod render;
pub mod scene;
pub mod tex;
pub mod image;
mod player;
#[cfg(target_arch = "wasm32")]
mod web;

pub use player::Player;

pub type Error = Box<dyn std::error::Error>;
