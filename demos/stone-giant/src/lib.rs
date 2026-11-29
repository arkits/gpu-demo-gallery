//! Stone Giant (BitSquid and Fatshark, 2010): a port of the DirectX 11
//! tessellation benchmark that reads the original demo's bundles.
#![allow(clippy::type_complexity, clippy::too_many_arguments)]

pub mod anim;
pub mod app;
pub mod audio;
pub mod camanim;
pub mod game;
pub mod gpu;
pub mod particles;
pub mod physics;
pub mod player;
pub mod render;
pub mod res;
pub mod scene;
pub mod shader;

pub type Error = Box<dyn std::error::Error + Send + Sync>;

#[cfg(target_arch = "wasm32")]
mod web;
