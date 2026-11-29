#![allow(clippy::unwrap_used, clippy::panic)]

use hp2_native::player_preview::{Pad, PlayerPreview, SceneWorld};

fn reject_frame_without_effects(scene: &mut PlayerPreview, case: &str) {
    let SceneWorld::Native(native) = &scene.world;
    let journal = native.parts.initial.startup_journal().events().to_vec();
    let journal_count = native.parts.initial.startup_journal().event_count();
    let history = format!("{:?}", native.parts.world.progress_history);
    let engine = native.parts.world.engine.clone();
    let actors = native.parts.world.actors.clone();
    let objects = native.parts.world.objects.clone();
    let object_order = native.parts.world.object_order.clone();
    let heap = format!("{:?}", native.parts.world.heap.frame_blocks());
    let payload = native
        .parts
        .world
        .heap
        .frame_blocks()
        .unwrap()
        .payload_snapshots();
    let current = native.parts.level.initial_memory().unwrap().clone();
    let level = native.parts.level.snapshot();
    let rand = native.parts.world.rand;
    let rng_log = native.parts.world.rng_log.clone();
    let rng_actor = native.parts.world.rng_actor;
    let effects = native.parts.world.effects.clone();
    let requests = (
        native.parts.world.sound.clone(),
        native.parts.world.light_requests.clone(),
        native.parts.world.record_requests.clone(),
    );
    let vm = format!("{:?}", native.parts.vm);
    let driver = format!("{:?}", native.parts.driver);
    let sound = native.parts.vm.sound_owner().unwrap();
    let sound_table = format!("{:?}", sound.table());
    let sound_voices = format!("{:?}", sound.services().voices());
    let game_counter = sound.services().platform().backend().game_counter();
    let frames = scene.frames;
    let ticks = scene.ticks;
    let camera = scene.camera;
    let marks = scene.marks.clone();

    let error = scene.step_plain(Pad::default(), 2).unwrap_err();
    assert!(
        error.to_string().contains("lifecycle owner mismatch"),
        "{case}: unexpected error: {error}"
    );

    let SceneWorld::Native(native) = &scene.world;
    assert_eq!(scene.frames, frames, "{case}: outer frame counter");
    assert_eq!(scene.ticks, ticks, "{case}: outer tick counter");
    assert_eq!(scene.camera, camera, "{case}: outer camera");
    assert_eq!(scene.marks, marks, "{case}: outer visibility marks");
    assert_eq!(
        native.parts.initial.startup_journal().events(),
        journal,
        "{case}: startup journal"
    );
    assert_eq!(
        native.parts.initial.startup_journal().event_count(),
        journal_count,
        "{case}: journal hooks before rejection"
    );
    assert_eq!(
        format!("{:?}", native.parts.world.progress_history),
        history,
        "{case}: history ledger"
    );
    assert_eq!(native.parts.world.engine, engine, "{case}: engine");
    assert_eq!(native.parts.world.actors, actors, "{case}: actors");
    assert_eq!(native.parts.world.objects, objects, "{case}: objects");
    assert_eq!(
        native.parts.world.object_order, object_order,
        "{case}: object order"
    );
    assert_eq!(
        format!("{:?}", native.parts.world.heap.frame_blocks()),
        heap,
        "{case}: frame owner"
    );
    assert_eq!(
        native
            .parts
            .world
            .heap
            .frame_blocks()
            .unwrap()
            .payload_snapshots(),
        payload,
        "{case}: heap payload"
    );
    assert_eq!(
        native.parts.level.initial_memory(),
        Some(&current),
        "{case}: current/saved memory"
    );
    assert_eq!(
        native.parts.level.snapshot(),
        level,
        "{case}: level scalars"
    );
    assert_eq!(native.parts.world.rand, rand, "{case}: shared RNG");
    assert_eq!(native.parts.world.rng_log, rng_log, "{case}: RNG log");
    assert_eq!(native.parts.world.rng_actor, rng_actor, "{case}: RNG actor");
    assert_eq!(native.parts.world.effects, effects, "{case}: effects");
    assert_eq!(
        (
            &native.parts.world.sound,
            &native.parts.world.light_requests,
            &native.parts.world.record_requests,
        ),
        (&requests.0, &requests.1, &requests.2),
        "{case}: pending requests"
    );
    assert_eq!(format!("{:?}", native.parts.vm), vm, "{case}: VM state");
    assert_eq!(
        format!("{:?}", native.parts.driver),
        driver,
        "{case}: driver claim/terminal state"
    );
    let sound = native.parts.vm.sound_owner().unwrap();
    assert_eq!(
        format!("{:?}", sound.table()),
        sound_table,
        "{case}: sound table"
    );
    assert_eq!(
        format!("{:?}", sound.services().voices()),
        sound_voices,
        "{case}: sound voices"
    );
    assert_eq!(
        sound.services().platform().backend().game_counter(),
        game_counter,
        "{case}: service game counter"
    );
}

#[test]
fn native_frame_rejects_detached_cloned_and_foreign_history_before_effects() {
    let Some(cue_path) = hp2_test_data::disc() else {
        return;
    };
    let cue = cue_path.as_path();
    check_mode(cue, false);
    check_mode(cue, true);
}

fn check_mode(cue: &std::path::Path, traced: bool) {
    let start = if traced {
        hp2_native::player_preview::checkpoint::Start::Boot
    } else {
        hp2_native::player_preview::checkpoint::Start::Courtyard
    };
    let mut scene = if traced {
        PlayerPreview::load_start_traced(cue, start).unwrap()
    } else {
        PlayerPreview::load_start(cue, start).unwrap()
    };
    let mut foreign = PlayerPreview::load_start(cue, start).unwrap();
    let SceneWorld::Native(native) = &mut scene.world;
    let actual = native.parts.world.progress_history.take().unwrap();
    let cloned = actual.clone();
    let SceneWorld::Native(foreign_native) = &mut foreign.world;
    let foreign_history = foreign_native.parts.world.progress_history.take().unwrap();

    for (name, replacement) in [
        ("missing", None),
        ("cloned", Some(cloned)),
        ("coherent foreign", Some(foreign_history)),
    ] {
        let SceneWorld::Native(native) = &mut scene.world;
        native.parts.world.progress_history = replacement;
        reject_frame_without_effects(&mut scene, name);
    }

    let SceneWorld::Native(native) = &mut scene.world;
    native.parts.world.progress_history = Some(actual);
    let before = (scene.frames, scene.ticks);
    let report = scene.step_plain(Pad::default(), 2).unwrap();
    assert_eq!(scene.frames, before.0 + 1);
    assert_eq!(scene.ticks, before.1 + u64::from(report.ticks));
}
