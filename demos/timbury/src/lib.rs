//! Port of NVIDIA's "Timbury" BugLooker demo (2003). See `docs/ENGINE.md`.
pub mod anim;
pub mod data;
pub mod dds;
pub mod demo;
pub mod exr;
pub mod gpu;
pub mod hair;
pub mod menu;
pub mod model;
mod player;
pub mod scene;
pub mod show;
pub mod subdiv;
pub mod swarm;
pub mod tga;
pub mod tree;
#[cfg(target_arch = "wasm32")]
mod web;

pub use player::Player;

pub type Error = Box<dyn std::error::Error>;
