//! Port of NVIDIA's "Ogre" demo (2002). See `docs/ENGINE.md`.
pub mod data;
pub mod dds;
pub mod demo;
pub mod geom;
pub mod gpu;
pub mod menu;
pub mod model;
mod player;
pub mod scene;
pub mod show;
pub mod tga;
pub mod tree;
#[cfg(target_arch = "wasm32")]
mod web;

pub use player::Player;

pub type Error = Box<dyn std::error::Error>;
