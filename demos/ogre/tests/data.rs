//! Validates the assets when the extracted demo is available.
use ogre::{
    data::Files,
    demo,
    model::{Channel, Geometry, Model},
    tree,
};

fn files() -> Option<Files> {
    let path = std::env::var_os(demo::DATA_ENV)?;
    Some(Files::from_dir(std::path::Path::new(&path)).unwrap())
}

#[test]
fn scenes_parse_strictly_and_round_trip() {
    let Some(files) = files() else { return };
    let packed = Files::open(&files.pack().unwrap()).unwrap();
    for path in files.needed().unwrap() {
        assert_eq!(
            files.get(&path).unwrap(),
            packed.get(&path).unwrap(),
            "{path}"
        );
    }
    // Every byte of every scene is understood.
    for file in demo::MODELS {
        let data = files.get(file).unwrap();
        tree::read_binary(data).unwrap_or_else(|e| panic!("{file}: {e}"));
    }
}

#[test]
fn the_cast_is_complete() {
    let Some(files) = files() else { return };
    let model = Model::new(&files).unwrap();
    // Nine files merge into one performance.
    assert_eq!(model.shapes.len(), 21, "{}", model.shapes.len());
    // Boss, vest, skirts, belt, eyes, teeth, rings, string, ground,
    // backdrop and five creeps all have geometry.
    for shape in &model.shapes {
        assert!(
            model.geometries.contains_key(&shape.geometry),
            "{}",
            shape.name
        );
        assert!(
            model.transforms.contains_key(&shape.transform),
            "{}",
            shape.name
        );
        assert!(!shape.vertex.is_empty(), "{}", shape.name);
        assert!(!shape.fragment.is_empty(), "{}", shape.name);
    }
    // The key light is warm and bright; the menu names its own pictures.
    assert_eq!(model.light_diffuse, [1.3, 1.15, 0.9, 1.0]);
    for t in model.menu.textures() {
        assert!(model.textures.contains_key(&t), "{t}");
    }
    // Every shape but the ground and the backdrop casts a shadow.
    assert_eq!(model.casters.len(), 19);
}

#[test]
fn the_boss_dances_and_the_creeps_wriggle() {
    let Some(files) = files() else { return };
    let model = Model::new(&files).unwrap();
    // 17 animations: 11 geometry and 6 transform channels, about 40 s long.
    assert_eq!(model.channels.len(), 17);
    assert!((model.length - 40.0).abs() < 2.0, "{}", model.length);
    let frames: usize = model
        .channels
        .iter()
        .map(|c| match c {
            Channel::Geometry { frames, .. } => frames.len(),
            Channel::Transform { poses, .. } => poses.len(),
        })
        .sum();
    assert!(frames > 4000, "{frames}");
    // The creeps' frames start when the program first shows them (8 s), the
    // string's when it appears (38.8 s).
    for c in &model.channels {
        if let Channel::Geometry { target, frames } = c {
            let first = frames[0].time;
            match target.as_str() {
                "creep_A_body" | "creepB_body" => {
                    assert!((first - 8.0).abs() < 1e-6, "{target} {first}")
                }
                "string" => assert!((first - 38.8).abs() < 1e-6, "{first}"),
                _ => {}
            }
        }
    }
    // Every moment samples finite matrices and positions.
    for t in [0.0, 5.0, 20.0, 39.0, 60.0] {
        let s = model.sample(t, false);
        assert!(s.matrices.values().all(|m| m.is_finite()));
        for f in s.frames.values() {
            assert!(f.positions.iter().flatten().all(|v| v.is_finite()));
        }
    }
    for g in model.geometries.values() {
        if let Geometry::Subdiv { rest, .. } = g {
            assert!(!rest.positions.is_empty());
        }
    }
}
