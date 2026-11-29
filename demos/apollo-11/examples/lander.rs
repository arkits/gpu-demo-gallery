//! Lists static mesh components under the lander with world bounds.
use apollo_11::scene::World;
use apollo_11::ue::{Assets, PakFile};
fn main() {
    let pak = PakFile::open(std::path::Path::new("data/Lunar/Content/Paks/Lunar-WindowsNoEditor.pak")).unwrap();
    let a = Assets::new(Box::new(pak));
    let w = World::load(&a).unwrap();
    for (i, o) in w.objects.iter().enumerate() {
        if o.class != "StaticMeshComponent" { continue; }
        let Some(mp) = o.get("StaticMesh").and_then(|v| w.ref_path(i, v)) else { continue };
        if !mp.contains("lander") { continue; }
        let Ok((p, e)) = a.object(&mp) else { continue };
        let Ok(m) = apollo_11::ue::mesh::load(&p, e) else { continue };
        let t = w.component_world(i, &|_, _| None);
        let mut lo = glam::Vec3::splat(1e9); let mut hi = -lo;
        for c in m.positions.chunks(12) {
            let v = glam::Vec3::new(f32::from_le_bytes(c[0..4].try_into().unwrap()), f32::from_le_bytes(c[4..8].try_into().unwrap()), f32::from_le_bytes(c[8..12].try_into().unwrap()));
            let wv = t.matrix().transform_point3(v);
            lo = lo.min(wv); hi = hi.max(wv);
        }
        let par = o.get("AttachParent").and_then(|v| w.obj_ref(i, v)).map(|p| w.objects[p].name.clone());
        println!("{:40} {:?} lo {:.0?} hi {:.0?} owner {:?} parent {:?}", mp.rsplit('/').next().unwrap(), o.vec3("RelativeLocation"), lo.to_array(), hi.to_array(), o.owner.map(|x| w.objects[x].name.clone()), par);
    }
}
