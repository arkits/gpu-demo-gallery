pub mod app;
pub mod bvh;
pub mod camera;
pub mod content;
pub mod model;
pub mod pick;
pub mod ptx;
pub mod render;
pub mod sbf;
pub mod scene;
pub mod session;
pub mod shader;
pub mod ui;

#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
pub mod native;

pub type Error = Box<dyn std::error::Error>;
