//! Validates the assets when the extracted demo is available.
use timbury::{data::Files, demo, model::Geometry, tree};

fn files() -> Option<Files> {
    let path = std::env::var_os(demo::DATA_ENV)?;
    Some(Files::from_dir(std::path::Path::new(&path)).unwrap())
}

fn binary(files: &Files, name: &str) -> tree::Node {
    tree::read_binary(files.get(name).unwrap())
        .map_err(|e| format!("{name}: {e}"))
        .unwrap()
}

fn text(files: &Files, name: &str) -> tree::Node {
    let data = files.get(name).unwrap();
    tree::read_text(&String::from_utf8_lossy(data))
        .map_err(|e| format!("{name}: {e}"))
        .unwrap()
}

#[test]
fn assets_parse_and_round_trip() {
    let Some(files) = files() else { return };
    let packed = Files::open(&files.pack().unwrap()).unwrap();
    for path in files.needed().unwrap() {
        assert_eq!(
            files.get(&path).unwrap(),
            packed.get(&path).unwrap(),
            "{path}"
        );
    }
}

#[test]
fn binaries_read_to_the_last_byte() {
    let Some(files) = files() else { return };
    let timbury = binary(&files, demo::TIMBURY);
    let counts: std::collections::HashMap<_, _> = [
        ("lights", 1),
        ("cameras", 5),
        ("shaders", 70),
        ("textures", 168),
        ("renderParams", 10),
        ("renderPasses", 6),
        ("transforms", 21),
        ("shapes", 6),
        ("geometries", 201),
    ]
    .into_iter()
    .collect();
    for (field, count) in counts {
        assert_eq!(timbury.nodes(field).len(), count, "{field}");
    }
    let animation = binary(&files, demo::ANIMATION);
    assert_eq!(animation.nodes("animations").len(), 1);
    let channels = &animation.nodes("animations")[0].nodes("channels");
    assert_eq!(channels.len(), 350);
}

#[test]
fn texts_read_to_the_last_word() {
    let Some(files) = files() else { return };
    for name in [
        demo::HAIR,
        demo::GRASS,
        demo::BLUR,
        demo::BACKGROUND,
        demo::MENU,
        demo::SWARMBUG,
        demo::SWARMBUG_ANIM,
        demo::GRASS_TERRAIN,
    ] {
        let root = text(&files, name);
        assert_eq!(root.kind, "Scene", "{name}");
    }
    // The swarm bug model has two wings and a combined body.
    let swarm = text(&files, demo::SWARMBUG);
    assert_eq!(swarm.nodes("shapes")[0].nodes("children").len(), 3);
}

#[test]
fn the_timbury_rests_as_modelled_and_bends() {
    let Some(files) = files() else { return };
    let root = binary(&files, demo::TIMBURY);
    let mut timbury = timbury::model::Model::new(&root, &files).unwrap();
    let anim = binary(&files, demo::ANIMATION);
    let anim = &anim.nodes("animations")[0];
    timbury.add_animation(timbury::anim::Animation::read(anim).unwrap());
    assert_eq!(timbury.shapes.len(), 404);
    let main = timbury.shapes_in(Some("nvPrimaryRenderPass_group"));
    assert_eq!(main.len(), 200);
    let rest = timbury.pose(None, &[]);
    for &k in &main {
        let shape = &timbury.shapes[k];
        let Geometry::Mesh(mesh) = &shape.geometry else {
            continue;
        };
        for (bone, (_, bends)) in timbury.bones(shape, &rest).iter().zip(&shape.bones) {
            let off = *bone - glam::Mat4::IDENTITY;
            let most = off
                .to_cols_array()
                .iter()
                .fold(0.0_f32, |m, x| m.max(x.abs()));
            assert!(!bends || most < 1e-3, "{} {most}", shape.name);
        }
        for f in &mesh.fixed {
            let sum: f32 = f.weights.iter().sum();
            assert!((sum - 1.0).abs() < 1e-3, "{}", shape.name);
        }
    }
    // The character has morph targets driven by the animation.
    let morphs: usize = timbury
        .shapes
        .iter()
        .map(|s| match &s.geometry {
            Geometry::Mesh(m) => m.morphs.len(),
            _ => 0,
        })
        .sum();
    assert!(morphs > 200, "{morphs}");
    let dance = &timbury.animations[0];
    assert!(!dance.numbers.is_empty());
    for i in 0..2000 {
        for m in timbury.pose(Some((dance, f64::from(i) * 0.0125)), &[]) {
            assert!(m.is_finite(), "{i}");
        }
    }
    assert!(dance.numbers.iter().all(|n| n.curve.at(5.0).is_finite()));
}

#[test]
fn the_hair_is_as_dense_as_asked() {
    let Some(files) = files() else { return };
    let root = text(&files, demo::HAIR);
    let hair = timbury::model::Model::new(&root, &files).unwrap();
    let strands = hair.shapes.iter().find_map(|s| match &s.geometry {
        Geometry::Hair(h) => Some(h),
        _ => None,
    });
    let strands = strands.unwrap();
    assert_eq!(strands.per_hair, 6);
    assert!(!strands.points.is_empty());
    assert_eq!(strands.points.len() % strands.per_hair, 0);
}

#[test]
fn the_swarm_flaps() {
    let Some(files) = files() else { return };
    let root = text(&files, demo::SWARMBUG);
    let swarm = timbury::model::Model::new(&root, &files).unwrap();
    assert_eq!(swarm.shapes.len(), 3);
    let anim = text(&files, demo::SWARMBUG_ANIM);
    let anim = &anim.nodes("animations")[0];
    let anim = timbury::anim::Animation::read(anim).unwrap();
    assert_eq!(anim.channels.len(), 2);
    for c in &anim.channels {
        for curve in c.curves.iter().flatten() {
            // The wingbeat loops every second.
            assert!((curve.at(0.0) - curve.at(2.0)).abs() < 1e-3);
            assert!(curve.at(0.5).is_finite());
        }
    }
}

#[test]
fn the_sky_and_cubes_decode() {
    let Some(files) = files() else { return };
    for (name, w, h) in [
        ("textures/bkg_xpos.exr", 512, 512),
        ("textures/bkg_yneg.exr", 512, 512),
        ("textures/envdiffusecubemap.exr", 384, 512),
        ("textures/envspecular_128_cubemap.exr", 192, 256),
    ] {
        let (fw, fh, px) = timbury::exr::read(files.get(name).unwrap()).unwrap();
        assert_eq!((fw, fh), (w, h), "{name}");
        assert!(px.iter().any(|&v| v != 0));
    }
}

#[test]
fn text_and_binary_agree() {
    let scene = tree::read_text(
        "Scene { transforms [ MayaTransform a { scalePivot 0 0 0 scalePivotTranslate 0 0 0 scale 1 1 1 rotationPivot 0 0 0 rotationPivotTranslate 0 0 0 rotationOrientation 0 0 0 rotation 0 0 0 translation 1 2 3 rotationOrder xyz } ] }",
    )
    .unwrap();
    let t = &scene.nodes("transforms")[0];
    assert_eq!((t.name.as_str(), t.kind), ("a", "MayaTransform"));
    assert_eq!(t.vec::<3>("translation"), Some([1.0, 2.0, 3.0]));
}

/// The signed `_norm` bump maps keep x, y, z in file byte order: z (byte 2)
/// is about +1 everywhere, so a BGR swap would tilt every normal sideways.
#[test]
fn signed_maps_face_out_in_file_order() {
    let Some(files) = files() else { return };
    let timbury = binary(&files, demo::TIMBURY);
    let mut checked = 0;
    for t in timbury.nodes("textures") {
        let name = t.text("filename");
        if t.kind != "2DTexture" || t.int("format") == 24 || !name.ends_with(".tga") {
            continue;
        }
        let data = files.get(&timbury::data::asset_name(name)).unwrap();
        let (_, _, px) = timbury::tga::read_raw(data).unwrap();
        let z: f64 = px
            .chunks_exact(4)
            .step_by(97)
            .map(|p| f64::from(p[2] as i8))
            .sum::<f64>()
            / (px.len() / 4 / 97 + 1) as f64;
        assert!(z > 100.0, "{name}: mean z {z}");
        checked += 1;
    }
    assert!(checked > 20, "only {checked} signed maps");
}

/// Every shadow caster (and lens copy) of a shape sits exactly where the
/// visible shape does: rigid copies that name only `modelViewProj` (map 9)
/// carry their transform rather than bend through the inverse bind pose.
#[test]
fn pass_copies_coincide_with_the_visible_shapes() {
    let Some(files) = files() else { return };
    let model = timbury::model::Model::new(&binary(&files, demo::TIMBURY), &files).unwrap();
    let anim = binary(&files, demo::ANIMATION);
    let dance = timbury::anim::Animation::read(&anim.nodes("animations")[0]).unwrap();
    let world = model.pose(Some((&dance, 25.0)), &[]);
    let index: std::collections::HashMap<_, _> = model
        .shapes
        .iter()
        .enumerate()
        .map(|(i, s)| (s.name.as_str(), i))
        .collect();
    let mut compared = 0;
    for pass in ["ShadowRenderTargetProxy", "LensRenderTargetProxy"] {
        for &k in &model.group(&format!("{pass}_group")).unwrap().1 {
            let copy = &model.shapes[k];
            let twin = copy.name.replace(pass, "nvPrimaryRenderPass");
            let Some(&t) = index.get(twin.as_str()) else {
                continue;
            };
            let (a, b) = (
                model.bones(copy, &world),
                model.bones(&model.shapes[t], &world),
            );
            assert_eq!(a.len(), b.len(), "{}", copy.name);
            for (x, y) in a.iter().zip(&b) {
                assert!(x.abs_diff_eq(*y, 1e-3), "{} strays from {twin}", copy.name);
            }
            compared += 1;
        }
    }
    assert!(compared > 100, "only {compared} copies compared");
}

/// Face culling follows the filed cullParams, not the shape's own `cull`
/// (view culling): garments and leaves filed _CullNoCull show both sides.
#[test]
fn double_sided_shapes_draw_both_sides() {
    let Some(files) = files() else { return };
    let model = timbury::model::Model::new(&binary(&files, demo::TIMBURY), &files).unwrap();
    let both: Vec<_> = model
        .shapes
        .iter()
        .filter(|s| !s.cull)
        .map(|s| s.name.as_str())
        .collect();
    assert!(both.len() >= 150, "only {} double-sided", both.len());
    for name in [
        "BL_SHORTSShapeShape_nvPrimaryRenderPass_2",
        "BL_SHIRTShapeShape_nvPrimaryRenderPass_5",
    ] {
        assert!(both.contains(&name), "{name} culls its back");
    }
}

/// The dance with the program's load-time changes (`Model::stage`).
fn staged(files: &Files) -> timbury::model::Model {
    let mut model = timbury::model::Model::new(&binary(files, demo::TIMBURY), files).unwrap();
    let anim = binary(files, demo::ANIMATION);
    model.add_animation(timbury::anim::Animation::read(&anim.nodes("animations")[0]).unwrap());
    model.stage();
    model
}

/// The beetle is modelled ~14,600 units below the island; the program's
/// offset lands it on the plant by Timbury, where he picks it up.
#[test]
fn the_beetle_lands_by_timbury() {
    let Some(files) = files() else { return };
    let model = staged(&files);
    let dance = &model.animations[0];
    let body = model
        .shapes
        .iter()
        .find(|s| s.name == "bug__Utar_Bug_GEO_DONTMOVE_bug__BG_BODYShapeShape_nvPrimaryRenderPass")
        .unwrap();
    let head = model.find("BL_Head_J").unwrap();
    // He walks up to it after ten seconds and holds it from about 18.
    for t in [20.0, 25.0, 30.0] {
        let world = model.pose(Some((dance, t)), &[]);
        let at = model.bones(body, &world)[0].transform_point3(body.center);
        let from_head = at.distance(world[head].w_axis.truncate());
        assert!(
            at.y.abs() < 200.0 && from_head < 150.0,
            "t={t}: {at} is {from_head} away"
        );
    }
}

/// Each guide is width, three directions, a texture coordinate, then four
/// points; reading the points two numbers early made every hair ~2 units long.
#[test]
fn hair_guides_are_short_curves() {
    let Some(files) = files() else { return };
    let hair = timbury::model::Model::new(&text(&files, demo::HAIR), &files).unwrap();
    let Some(h) = hair.shapes.iter().find_map(|s| match &s.geometry {
        Geometry::Hair(h) => Some(h),
        _ => None,
    }) else {
        panic!("no hair")
    };
    for strand in h.points.chunks(h.per_hair) {
        let length: f32 = strand
            .windows(2)
            .map(|p| p[0].position.distance(p[1].position))
            .sum();
        assert!(length < 0.7, "a strand {length} long");
    }
}

/// The hair hangs off `BL_HAIR_T`, made under the head joint at 20 times
/// scale, so the guides wrap the sides of the head around the ears.
#[test]
fn hair_wraps_the_head() {
    let Some(files) = files() else { return };
    let mut model = staged(&files);
    let hair = timbury::model::Model::new(&text(&files, demo::HAIR), &files).unwrap();
    model.absorb(hair).unwrap();
    let rest = model.pose(None, &[]);
    let head = rest[model.find("BL_Head_J").unwrap()];
    let k = model.absorbed()[0];
    let shape = &model.shapes[k];
    let place = model.bones(shape, &rest)[0];
    let Geometry::Hair(h) = &shape.geometry else {
        panic!("not hair")
    };
    for p in &h.points {
        let local = head
            .inverse()
            .transform_point3(place.transform_point3(p.position));
        assert!(local.length() > 15.0 && local.length() < 75.0, "{local}");
    }
}

/// Wings and body hang under BugPlacement; moving only it keeps them together.
#[test]
fn swarm_bodies_carry_their_wings() {
    let Some(files) = files() else { return };
    let swarm = timbury::model::Model::new(&text(&files, demo::SWARMBUG), &files).unwrap();
    let at = glam::Vec3::new(120.0, 40.0, -80.0);
    let w = swarm.pose(
        None,
        &[("BugPlacement", at, glam::Vec3::new(0.0, 1.0, 0.0))],
    );
    for s in &swarm.shapes {
        let Geometry::Mesh(m) = &s.geometry else {
            continue;
        };
        let place = swarm.bones(s, &w)[0];
        let centre = m
            .moving
            .iter()
            .map(|v| place.transform_point3(glam::Vec3::from(v.position)))
            .sum::<glam::Vec3>()
            / m.moving.len() as f32;
        assert!(centre.distance(at) < 15.0, "{} at {centre}", s.name);
    }
}

/// Catmull-Clark cages are refined as they load: the head grows from its
/// 1391-point cage, with unit normals and tangents across the surface.
#[test]
fn cages_are_refined() {
    let Some(files) = files() else { return };
    let model = timbury::model::Model::new(&binary(&files, demo::TIMBURY), &files).unwrap();
    let head = model
        .shapes
        .iter()
        .find(|s| s.name == "BL_headMeshShapeShape_nvPrimaryRenderPass_5_<1>")
        .unwrap();
    let Geometry::Mesh(m) = &head.geometry else {
        panic!("head is not a mesh")
    };
    assert!(m.moving.len() > 16_000, "{} vertices", m.moving.len());
    assert!(m.morphs.len() >= 10, "{} morphs", m.morphs.len());
    for (v, f) in m.moving.iter().zip(&m.fixed) {
        let n = glam::Vec3::from_slice(&v.normal[..3]);
        let t = glam::Vec3::from_slice(&f.tangent[..3]);
        assert!((n.length() - 1.0).abs() < 1e-3 && (t.length() - 1.0).abs() < 1e-3);
        assert!(n.dot(t).abs() < 1e-3);
        assert!((f.weights.iter().sum::<f32>() - 1.0).abs() < 1e-3);
    }
}

/// The flock leaves the nest at 36 s and follows its animated targets.
#[test]
fn the_swarm_bursts_from_the_nest_and_follows_its_targets() {
    use timbury::swarm::{SHY_OF, SPAWN, START, Swarm, TARGETS};
    let Some(files) = files() else { return };
    let model = staged(&files);
    let dance = &model.animations[0];
    let names: Vec<&str> = [SHY_OF].into_iter().chain(TARGETS).collect();
    let rig = model.tracker(dance, &names);
    // The tracker agrees with the full pose.
    let full = model.pose(Some((dance, 44.0)), &[]);
    let tracked = model.track(&rig, dance, 44.0);
    for (name, m) in names.iter().zip(&tracked) {
        assert!(
            m.abs_diff_eq(full[model.find(name).unwrap()], 1e-2),
            "{name}"
        );
    }
    let places = |t: f64| {
        let at: Vec<glam::Vec3> = model
            .track(&rig, dance, t)
            .iter()
            .map(|m| m.w_axis.truncate())
            .collect();
        (at[0], at[1..].to_vec())
    };
    let mut swarm = Swarm::new(demo::BUGS);
    assert!(swarm.follow(30.0, places).is_empty());
    assert!(
        swarm
            .follow(START, places)
            .iter()
            .all(|b| b.position.distance(SPAWN) < 20.0)
    );
    let flock = swarm.follow(44.0, places).to_vec();
    let centre = flock.iter().map(|b| b.position).sum::<glam::Vec3>() / flock.len() as f32;
    let (_, targets) = places(44.0);
    let goal = targets.iter().sum::<glam::Vec3>() / targets.len() as f32;
    assert!(
        centre.distance(SPAWN) > 300.0,
        "the flock stays at {centre}"
    );
    assert!(
        centre.distance(goal) < centre.distance(SPAWN),
        "{centre} vs {goal}"
    );
}
