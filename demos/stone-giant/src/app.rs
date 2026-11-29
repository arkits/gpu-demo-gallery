//! Loading the demo: bundles, shader libraries, render config, the level.

use std::rc::Rc;

use glam::{Mat4, Vec3};

use crate::gpu::Gpu;
use crate::render::frame::{Light, Renderer};
use crate::render::program::Programs;
use crate::res::bundle::{Bundles, kind};
use crate::res::{shaderlib, sjson, unit};
use crate::scene::{Instance, Resources};

pub fn load_renderer(
    gpu: &Gpu,
    res: &mut Resources,
    back: wgpu::TextureFormat,
) -> Result<Renderer, String> {
    let b = &res.bundles;
    let mut libs = Vec::new();
    for n in [
        "core/rendering/default_shaders",
        "core/rendering/deferred_shading",
        "base",
    ] {
        let d = b
            .get_named(kind::shader_library(), n)
            .ok_or(format!("shader library {n} missing"))?;
        libs.push(shaderlib::parse(d)?);
    }
    let cfg = b
        .get_named(kind::config(), "core/rendering/renderer")
        .ok_or("render config missing")?;
    let config = sjson::parse(cfg);
    let mut r = Renderer::new(gpu, config, Programs::new(libs), back);
    r.env = res.materials(gpu, "core/rendering/default_environment");
    r.proxies = res.unit(gpu, "core/rendering/light_proxies");
    Ok(r)
}

/// The level's static units, as Level:_spawn_units spawns them.
pub const LEVEL_UNITS: [&str; 19] = [
    "units/cave/cave",
    "units/cave/cave_shell",
    "units/crystal_cluster/crystal_cluster",
    "units/stone_shard/stone_shard",
    "units/walkway_01/walkway_01",
    "units/walkway_02/walkway_02",
    "units/walkway_ledge/walkway_ledge",
    "units/stalactite_01/stalactite_01",
    "units/stalactite_cluster/stalactite_cluster",
    "units/wall_big/wall_big",
    "units/cave_floor/cave_floor",
    "units/skydome/skydome",
    "units/platform/platform",
    "units/hallway/hallway",
    "units/stairs/stairs",
    "units/gate/gate",
    "units/gargoyle/gargoyle",
    "units/roots/roots",
    "units/mushroom_cluster/mushroom_cluster",
];

pub fn spawn(gpu: &Gpu, res: &mut Resources, name: &str, pose: Mat4) -> Option<Instance> {
    let u = res.unit(gpu, name)?;
    Some(Instance::new(u, pose))
}

/// Lights of a unit instance, in world space.
pub fn unit_lights(i: &Instance) -> Vec<Light> {
    i.res
        .unit
        .lights
        .iter()
        .map(|l: &unit::Light| {
            let pose = i
                .world
                .get(l.node as usize)
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            Light {
                position: pose.w_axis.truncate(),
                color: Vec3::new(l.v[0], l.v[1], l.v[2]),
                falloff_start: l.v[3],
                falloff_end: l.v[4],
                kind: l.kind,
                pose,
                spot_angle: l.v[7],
                flags: l.w.to_bits(),
            }
        })
        .collect()
}

pub fn bundles_from_dir(dir: &std::path::Path) -> Result<Bundles, String> {
    let mut b = Bundles::default();
    let rd =
        std::fs::read_dir(dir.join("bundle")).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none()
            && let Ok(d) = std::fs::read(&p)
        {
            b.add(d);
        }
    }
    if b.is_empty() {
        return Err("no bundles".into());
    }
    Ok(b)
}

/// Bundles from packs made by `examples/pack.rs` (each one a bundle of its own,
/// plain or compressed with xz).
pub fn bundles_from_packs(packs: &[Vec<u8>]) -> Result<Bundles, String> {
    let mut b = Bundles::default();
    for p in packs {
        add_pack(&mut b, p)?;
    }
    Ok(b)
}

pub fn add_pack(b: &mut Bundles, p: &[u8]) -> Result<(), String> {
    let data = if p.starts_with(b"\xfd7zXZ\0") {
        use std::io::Read;
        let mut raw = Vec::new();
        lzma_rust2::XzReader::new(p, false)
            .read_to_end(&mut raw)
            .map_err(|e| e.to_string())?;
        raw
    } else {
        p.to_vec()
    };
    if b.add(data) {
        Ok(())
    } else {
        Err("not a Stone Giant pack".into())
    }
}

pub type Shared<T> = Rc<std::cell::RefCell<T>>;
