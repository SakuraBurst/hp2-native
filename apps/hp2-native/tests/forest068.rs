//! Official-disc cache/reset checks; ordinary routes are covered by chain083.
#![allow(clippy::unwrap_used, clippy::panic)]

use hp2_native::player_preview::{Pad, PlayerPreview, SceneWorld, checkpoint::Start};
use hp2_potter_actors::value::Value;

fn native(scene: &PlayerPreview) -> &hp2_native::native_startup::NativeScene {
    let SceneWorld::Native(native) = &scene.world;
    native
}

fn forest_boundary(scene: &PlayerPreview) {
    assert_eq!(scene.level.world.name, "T1L8M006.WAD");
    assert_eq!(native(scene).scene_arguments(), [1, 8, 6, 0]);
    assert_eq!(scene.world.engine.word(0x7F274).unwrap(), 0);
    assert_eq!(scene.world.engine.word(0x7E160).unwrap(), 0);
    assert_eq!(scene.world.global(36).unwrap(), Value::ZERO);
    let actor = scene.world.actor_of(scene.world.player).unwrap();
    assert_eq!(scene.world.local(actor, 12).unwrap(), Value::Int(0x1000));
    assert_eq!(scene.player().unwrap().state_flags & 0x01000000, 0);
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
}

fn cache_roundtrip_reset(start: Start, boundary: fn(&PlayerPreview)) {
    let Some(cue_path) = hp2_test_data::disc() else {
        return;
    };
    let cue = cue_path.as_path();
    let cold = std::time::Instant::now();
    let scene = PlayerPreview::load_start(cue, start).unwrap();
    eprintln!("{} cold {:.3}s", start.name(), cold.elapsed().as_secs_f64());
    boundary(&scene);
    let bytes = scene.native_checkpoint_bytes().unwrap();
    eprintln!("{} body {} bytes", start.name(), bytes.len());
    assert!(bytes.len() <= 20_000_000);
    drop(scene);
    let warm = std::time::Instant::now();
    let mut scene = PlayerPreview::load_start(cue, start).unwrap();
    eprintln!("{} warm {:.3}s", start.name(), warm.elapsed().as_secs_f64());
    assert!(warm.elapsed().as_secs_f64() <= 15.0);
    assert_eq!(scene.native_checkpoint_bytes().unwrap(), bytes);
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
    if start == Start::AfterChamberEntry {
        let mut neutral = PlayerPreview::from_native_checkpoint(cue, &bytes).unwrap();
        for _ in 0..16 {
            neutral.step_plain(Pad::default(), 2).unwrap();
        }
        assert_ne!(
            scene.player().unwrap().position,
            neutral.player().unwrap().position,
            "ordinary steering changes the slide trajectory"
        );
    }
    scene.try_reset().unwrap();
    assert_eq!(scene.start_point(), start);
    boundary(&scene);
    assert_eq!(scene.native_checkpoint_bytes().unwrap(), bytes);
}

#[test]
#[ignore = "long: ordinary after-dark-forest preparation, warm cache, movement and reset"]
fn after_dark_forest_cache_roundtrip_reset() {
    cache_roundtrip_reset(Start::AfterDarkForest, forest_boundary);
}

fn aragog_boundary(scene: &PlayerPreview) {
    assert_eq!(scene.level.world.name, "T1L4M005.WAD");
    assert_eq!(native(scene).scene_arguments(), [1, 4, 5, 0]);
    assert_eq!(scene.world.engine.word(0x7F274).unwrap(), 0);
    assert_eq!(scene.world.engine.word(0x7E160).unwrap(), 0);
    assert_eq!(scene.world.global(36).unwrap(), Value::ZERO);
    let actor = scene.world.actor_of(scene.world.player).unwrap();
    assert_eq!(scene.world.local(actor, 12).unwrap(), Value::Int(0x1000));
    assert_eq!(scene.player().unwrap().state_flags & 0x01000000, 0);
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
}

#[test]
#[ignore = "long: ordinary after-aragog preparation, warm cache, movement and reset"]
fn after_aragog_cache_roundtrip_reset() {
    cache_roundtrip_reset(Start::AfterAragog, aragog_boundary);
}

fn chamber_boundary(scene: &PlayerPreview) {
    assert_eq!(scene.level.world.name, "T1L5M007.WAD");
    assert_eq!(native(scene).scene_arguments(), [1, 5, 7, 0]);
    assert_eq!(scene.world.engine.word(0x7F274).unwrap(), 0);
    assert_eq!(scene.world.engine.word(0x7E160).unwrap(), 0);
    assert_eq!(scene.world.global(36).unwrap(), Value::ZERO);
    let actor = scene.world.actor_of(scene.world.player).unwrap();
    assert_eq!(scene.world.local(actor, 12).unwrap(), Value::Int(0x2c000));
    assert_eq!(scene.player().unwrap().state_flags & 0x01000000, 0);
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
}

#[test]
#[ignore = "long: after-chamber-entry preparation, warm cache, steering and reset"]
fn after_chamber_entry_cache_roundtrip_reset() {
    cache_roundtrip_reset(Start::AfterChamberEntry, chamber_boundary);
}

fn slide_boundary(scene: &PlayerPreview) {
    assert_eq!(scene.level.world.name, "T1L5M008.WAD");
    assert_eq!(native(scene).scene_arguments(), [1, 5, 8, 0]);
    assert_eq!(scene.world.engine.word(0x7F274).unwrap(), 0);
    assert_eq!(scene.world.engine.word(0x7E160).unwrap(), 0);
    assert_eq!(scene.world.global(36).unwrap(), Value::ZERO);
    let actor = scene.world.actor_of(scene.world.player).unwrap();
    assert_eq!(scene.world.local(actor, 12).unwrap(), Value::Int(0x1000));
    assert_eq!(scene.player().unwrap().state_flags & 0x01000000, 0);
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
}

#[test]
#[ignore = "long: after-chamber-slide preparation, warm cache, steering and reset"]
fn after_chamber_slide_cache_roundtrip_reset() {
    cache_roundtrip_reset(Start::AfterChamberSlide, slide_boundary);
}
