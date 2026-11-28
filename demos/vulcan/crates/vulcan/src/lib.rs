//! NVIDIA's Vulcan (2003, GeForce FX 5900): a fire demon at his anvil in a cathedral, with
//! flames from a particle system, heat haze, glow, sparks and fireflies.
pub mod args;
pub mod demo;

use nv_engine::gl::{Gl, Gpu};
use nv_engine::load::{self, Assets};
use nv_engine::viewer::Viewer;

pub type Error = Box<dyn std::error::Error>;

pub const TITLE: &str = "Vulcan";
/// The soundtrack, looped at full volume (`0x408c60`).
pub const SOUNDS: [&str; 1] = ["Vmix31m1"];
/// The viewer's depth formats (`0x4152d0` in its numbering).
pub const DEPTH_FORMATS: &[(u32, wgpu::TextureFormat)] =
    &[(14, wgpu::TextureFormat::Depth16Unorm), (15, wgpu::TextureFormat::Depth24Plus)];

/// The scene files in the order the viewer merges them (`0x40e6f0`, `0x406b00`).
pub fn scenes(args: &args::Args) -> Vec<String> {
    vec![load::path_of(&args.model), load::path_of("..\\models\\custom.nmb"), load::path_of("..\\models\\vulcan_anim.nmb")]
}

pub fn load(assets: &dyn Assets, gpu: Gpu, progress: &mut dyn FnMut(&str)) -> Result<Viewer, Error> {
    let text = assets.read("bin/args.txt").ok_or("missing bin/args.txt")?;
    let args = args::parse(&String::from_utf8_lossy(&text)).ok_or("bin/args.txt is not readable")?;
    let gl = Gl::new(gpu, args.window);
    let opts = load::LoadOptions { schema: nv_scene::Viewer::Vulcan, scenes: scenes(&args), window: args.window, depth_formats: DEPTH_FORMATS };
    let mut v = load::load(assets, gl, &opts, progress)?;
    v.bind_pose();
    Ok(v)
}
