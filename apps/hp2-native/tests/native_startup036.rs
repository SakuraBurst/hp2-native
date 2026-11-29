//! Native courtyard rendering and complete checkpoint reset, reached from the root.
#![allow(clippy::unwrap_used, clippy::panic)]
fn check_actual_stack_aliases(world: &hp2_potter_actors::world::World) {
    use hp2_potter_actors::value::{Ptr, Value};
    for (index, actor) in world.actors.iter().enumerate() {
        if world.actor_of(actor.object) != Some(index) {
            continue;
        }
        assert_eq!(
            world
                .load(Ptr::Field {
                    actor: index,
                    offset: 4
                })
                .unwrap(),
            Value::Ptr(Ptr::Heap(
                actor.frame.wrapping_add(actor.sp.wrapping_mul(4))
            )),
            "actor {index}/object {} retains an outdated source stack pointer",
            actor.object
        );
    }
}
#[test]
fn native_preview_renders_same_world_and_resets_from_checkpoint() {
    use hp2_native::player_preview::{Pad, PlayerPreview, SceneWorld};
    use hp2_psx_gpu_subset::ClutRule;
    let Some(cue_path) = hp2_test_data::disc() else {
        return;
    };
    let cue = cue_path.as_path();
    let mut scene = PlayerPreview::load_start(
        cue,
        hp2_native::player_preview::checkpoint::Start::Courtyard,
    )
    .unwrap();
    assert!(scene.is_native());
    check_actual_stack_aliases(&scene.world);
    let start = scene.player().unwrap();
    let seed = scene.world.rand.seed;
    let journal = match &scene.world {
        SceneWorld::Native(s) => s.parts.initial.startup_journal().events().len(),
    };
    let image = scene.render(ClutRule::Emulator2MiBView).unwrap();
    assert_eq!(
        image.rgb5_le_bytes(),
        scene
            .render(ClutRule::Emulator2MiBView)
            .unwrap()
            .rgb5_le_bytes()
    );
    assert_eq!(scene.world.rand.seed, seed);
    match &scene.world {
        SceneWorld::Native(s) => {
            assert_eq!(journal, s.parts.initial.startup_journal().events().len())
        }
    };
    for _ in 0..3 {
        scene.step_plain(Pad::default(), 2).unwrap();
    }
    scene.reset().unwrap();
    assert_eq!(scene.player().unwrap(), start);
    assert_eq!(scene.world.rand.seed, seed);
    assert_eq!(
        image.rgb5_le_bytes(),
        scene
            .render(ClutRule::Emulator2MiBView)
            .unwrap()
            .rgb5_le_bytes()
    );
    eprintln!("native preview: first source frame, pure repeated rendering, checkpoint reset");
}
