mod assets;
mod city;
mod dds;
mod geometry;
mod nma;
mod render;
mod simulation;

#[cfg(not(target_arch = "wasm32"))]
pub mod native;
#[cfg(target_arch = "wasm32")]
mod web;

pub type Error = Box<dyn std::error::Error>;
