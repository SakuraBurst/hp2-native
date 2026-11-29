//! Official-disc Lockhart cache/reset checks; the route is covered by chain083.
#![allow(clippy::unwrap_used, clippy::panic)]

use hp2_native::player_preview::{Pad, PlayerPreview, SceneWorld, checkpoint::Start};
use hp2_potter_actors::value::Value;

fn native(scene: &PlayerPreview) -> &hp2_native::native_startup::NativeScene {
    let SceneWorld::Native(native) = &scene.world;
    native
}

fn control(scene: &PlayerPreview) {
    assert_eq!(scene.world.engine.word(0x7F274).unwrap(), 0);
    assert_eq!(scene.world.engine.word(0x7E160).unwrap(), 0);
    assert_eq!(scene.world.global(36).unwrap(), Value::ZERO);
    assert_eq!(scene.player().unwrap().state_flags & 0x0100_0000, 0);
}

fn boundary(scene: &PlayerPreview) {
    assert_eq!(scene.level.world.name, "T1L5M008.WAD");
    assert_eq!(native(scene).scene_arguments(), [1, 5, 8, 0]);
    assert_eq!(scene.world.global(188).unwrap(), Value::ZERO);
    assert_eq!(
        native(scene)
            .parts
            .level
            .initial_memory()
            .unwrap()
            .read_current_u32(0x84A7C)
            .unwrap(),
        0x8000
    );
    control(scene);
    let actor = scene.world.actor_of(scene.world.player).unwrap();
    assert_eq!(scene.world.local(actor, 12).unwrap(), Value::Int(0x1000));
}

#[test]
#[ignore = "long: new start preparation, warm cache, bounded body, movement and reset roundtrip"]
fn after_lockhart_duel_cache_roundtrip_reset() {
    let Some(cue_path) = hp2_test_data::disc() else {
        return;
    };
    let cue = cue_path.as_path();
    let cold = std::time::Instant::now();
    let scene = PlayerPreview::load_start(cue, Start::AfterLockhartDuel).unwrap();
    eprintln!(
        "after-lockhart-duel cold {:.3}s",
        cold.elapsed().as_secs_f64()
    );
    boundary(&scene);
    let bytes = scene.native_checkpoint_bytes().unwrap();
    eprintln!("after-lockhart-duel body {} bytes", bytes.len());
    assert!(bytes.len() <= 20_000_000);
    drop(scene);
    let warm = std::time::Instant::now();
    let mut scene = PlayerPreview::load_start(cue, Start::AfterLockhartDuel).unwrap();
    let elapsed = warm.elapsed().as_secs_f64();
    eprintln!("after-lockhart-duel warm {elapsed:.3}s");
    assert!(elapsed <= 15.0);
    assert_eq!(scene.native_checkpoint_bytes().unwrap(), bytes);
    let restored = PlayerPreview::from_native_checkpoint(cue, &bytes).unwrap();
    boundary(&restored);
    assert_eq!(restored.native_checkpoint_bytes().unwrap(), bytes);
    let position = scene.player().unwrap().position;
    for _ in 0..16 {
        scene
            .step_plain(
                Pad {
                    right: true,
                    ..Pad::default()
                },
                2,
            )
            .unwrap();
    }
    assert_ne!(scene.player().unwrap().position, position);
    scene.try_reset().unwrap();
    assert_eq!(scene.start_point(), Start::AfterLockhartDuel);
    boundary(&scene);
    assert_eq!(scene.native_checkpoint_bytes().unwrap(), bytes);
}
