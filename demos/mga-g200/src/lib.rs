//! Port of the Matrox MGA-G200 Tech Demo (1998, ALIBI engine). See `docs/ENGINE.md`.
pub mod ctx;
pub mod dat;
pub mod data;
pub mod demo;
pub mod globe;
pub mod logo;
pub mod parts;
mod player;
#[cfg(target_arch = "wasm32")]
mod web;
pub mod fx;
pub mod gpu;
pub mod image;
pub mod math;
pub mod render;
pub mod rng;
pub mod scene;
pub mod seabed;
pub mod heaven;
pub mod tds;

pub use ctx::Ctx;
pub use player::Player;

pub type Error = Box<dyn std::error::Error>;
