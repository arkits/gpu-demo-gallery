use glam::Vec3;
use rapier3d::prelude::Group;
use supersonic_sled::{nma, scene::Scene, sim::World, sliders::Sliders, xform::Hierarchy};

fn sled() -> World {
    let root = nma::parse(
        r#"Scene {
            transforms [
                MayaTransform chassis { translation 0 1 4 }
                MayaTransform leftSkid { translation -1 0 3 }
                MayaTransform rightSkid { translation 1 0 3 }
            ]
            simScenes [
                SimScene sled_SimScene {
                    actors [
                        SimActor s_p:sled:Chasis_SimActor {
                            animTransform chassis
                            shapes [ SimBoxShape chassisBox { dimensions 1 1 1 } ]
                        }
                        SimActor s_p:sled:FL_Skid_SimActor {
                            animTransform leftSkid
                            shapes [ SimBoxShape skidBox { dimensions 0.2 0.2 1 } ]
                        }
                        SimActor s_p:sled:FR_Skid_SimActor {
                            animTransform rightSkid
                            shapes [ SimBoxShape skidBox { dimensions 0.2 0.2 1 } ]
                        }
                    ]
                }
            ]
        }"#,
    )
    .unwrap();
    let mut scene = Scene::default();
    scene.merge(&root);
    let mut hierarchy = Hierarchy::default();
    for node in scene.list("transforms") {
        hierarchy.add_tree(node, None);
    }
    hierarchy.update();
    World::new(&scene, &hierarchy, &Sliders::default())
}

#[test]
fn skid_filters_do_not_extend_to_the_chassis() {
    let world = sled();
    let chassis = &world.actors[world.sled.chassis.unwrap()];
    let skid = &world.actors[world.skids[0].actor];
    let chassis_group = world.colliders[chassis.colliders[0]].collision_groups();
    let skid_group = world.colliders[skid.colliders[0]].collision_groups();
    assert!(chassis_group.filter.contains(Group::GROUP_4));
    assert!(!skid_group.filter.contains(Group::GROUP_4));
}

#[test]
fn skids_keep_their_positions_when_detached_and_restore_on_reset() {
    let mut world = sled();
    let right = Vec3::new(1.0, 0.0, 3.0);
    assert!(world.skid_position(1).abs_diff_eq(right, 1e-5));
    let rigid = world.track_joint.is_some();

    world.break_skid(0);
    assert!(world.skids[0].broken);
    assert!(world.skids[0].joint.is_none());
    assert!(world.skids[1].joint.is_some());
    world.explode();
    assert_eq!(world.exploded, rigid);
    assert!(world.skid_position(1).abs_diff_eq(right, 1e-5));
    assert!(world.skids[1].joint.is_some());

    world.reset();
    assert!(!world.derailed());
    assert!(!world.exploded);
    assert!(world.skid_position(1).abs_diff_eq(right, 1e-5));
    assert_eq!(world.track_joint.is_some(), rigid);
    assert_eq!(world.skids[0].joint.is_some(), !rigid);
}
