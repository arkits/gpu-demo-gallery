//! Port of ATI Rage Dawning (Futuremark for ATI, 1998), Remedy's Prism engine as
//! Dawning.exe and e2mfc.dll drive it. See `docs/ENGINE.md`.
#![allow(
    clippy::needless_range_loop,
    clippy::too_many_arguments,
    clippy::type_complexity
)]
pub mod audio;
pub mod d3d;
pub mod data;
pub mod demo;
pub mod formats;
pub mod image;
pub mod particles;
mod player;
pub mod prism;
pub mod ras;
pub mod scene;
pub mod script;
#[cfg(target_arch = "wasm32")]
mod web;

pub use player::Player;

pub type Error = Box<dyn std::error::Error>;
