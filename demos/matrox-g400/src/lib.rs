//! Port of the Matrox G400 Tech Demo (Matrox.exe, 1999). See `docs/ENGINE.md`.
// The exe's own rounded constants (pi/4 and the like) are kept as it has them, and
// loops follow its index arithmetic.
#![allow(
    clippy::approx_constant,
    clippy::needless_range_loop,
    clippy::should_implement_trait
)]
#![allow(
    clippy::len_without_is_empty,
    clippy::collapsible_if,
    clippy::type_complexity
)]
pub mod d3d;
pub mod data;
pub mod demo;
#[macro_use]
pub mod dk;
pub mod dsc;
pub mod image;
pub mod menu;
pub mod particles;
mod player;
pub mod render;
pub mod scene;
pub mod tex;
#[cfg(target_arch = "wasm32")]
mod web;

pub use player::Player;

pub type Error = Box<dyn std::error::Error>;
