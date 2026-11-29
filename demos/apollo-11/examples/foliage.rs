//! Instanced foliage: draws, instance counts and bounds.
use apollo_11::gpu::Gpu;
use apollo_11::scene::World;
use apollo_11::ue::{Assets, PakFile};
fn main() {
    let pak = PakFile::open(std::path::Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let a = Assets::new(Box::new(pak));
    let w = World::load(&a).unwrap();
    let mut n = 0;
    for (i, o) in w.objects.iter().enumerate() {
        if o.class == "InstancedStaticMeshComponent" {
            let inst = w.instances(i);
            if n < 3 {
                println!("{} {:?} visible {:?} first {:?}", o.path, inst.as_ref().map(|v| v.len()), o.bool("bVisible"), inst.as_ref().and_then(|v| v.first().map(|r| [r[7], r[11], r[15], r[4], r[27]])));
                println!("   world {:?}", w.component_world(i, &|_, _| None));
            }
            n += 1;
        }
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let gpu = pollster::block_on(Gpu::new(&instance, None)).unwrap();
    let mut r = apollo_11::render::Renderer::new(gpu);
    r.build_scene(&a, &w);
    r.build_decals(&a, &w);
    println!("decals {}", r.decals.len());
    if let Some(d) = r.decals.first().map(|d| apollo_11::render::decals::Decal { material: d.material, to_world: d.to_world, component: d.component }) {
        println!("decal 0 to_world {:?}", d.to_world);
        let p = r.material_program_vf(d.material, None, "FDeferredDecalVS", Some("FDeferredDecalPS"));
        println!("program {:?}", p.is_some());
        let inst = &r.gpu_materials[d.material].instance;
        let data = inst.uniform_data(&apollo_11::material::Times { game: 0.0, real: 0.0 });
        let f: &[f32] = bytemuck::cast_slice(&data);
        println!("decal UB {:?}", f);
        println!("vectors {:?}", inst.shader_map().vectors);
        println!("scalars {:?}", inst.shader_map().scalars);
    }
    let inst: Vec<_> = r.draws.iter().filter(|d| d.instances.is_some()).collect();
    println!("{n} components, {} instanced draws, {} total; first box {:?}", inst.len(), r.draws.len(), inst.first().map(|d| d.world_box));
    println!("missing {:?}", r.missing);
}
