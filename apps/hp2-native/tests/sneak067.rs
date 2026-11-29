//! Official-disc cache/reset checks; the ordinary night route is covered by chain083.
#![allow(clippy::unwrap_used, clippy::panic)]
use hp2_native::player_preview::{Pad, PlayerPreview, SceneWorld, checkpoint::Start};
fn native(s: &PlayerPreview) -> &hp2_native::native_startup::NativeScene {
    let SceneWorld::Native(n) = &s.world;
    n
}

fn forest_boundary(s: &PlayerPreview) {
    assert_eq!(native(s).scene_arguments(), [1, 8, 5, 0]);
    assert_eq!(s.world.engine.word(0x7F274).unwrap(), 0);
    assert_eq!(s.world.engine.word(0x7E160).unwrap(), 0);
    assert_eq!(
        s.world.global(36).unwrap(),
        hp2_potter_actors::value::Value::ZERO
    );
    let actor = s.world.actor_of(s.world.player).unwrap();
    assert_eq!(
        s.world.local(actor, 12).unwrap(),
        hp2_potter_actors::value::Value::Int(0x1000)
    );
    assert_eq!(s.player().unwrap().state_flags & 0x01000000, 0);
    assert_eq!(
        native(s)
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
#[ignore = "long: ordinary after-sneak preparation, warm cache, reset and control"]
fn after_sneak_cache_roundtrip_reset() {
    let Some(cue_path) = hp2_test_data::disc() else {
        return;
    };
    let cue = cue_path.as_path();
    let cold = std::time::Instant::now();
    let s = PlayerPreview::load_start(cue, Start::AfterSneak).unwrap();
    eprintln!("after-sneak cold {:.3}s", cold.elapsed().as_secs_f64());
    forest_boundary(&s);
    let bytes = s.native_checkpoint_bytes().unwrap();
    eprintln!("after-sneak body {} bytes", bytes.len());
    assert!(bytes.len() <= 20_000_000);
    drop(s);
    let warm = std::time::Instant::now();
    let mut s = PlayerPreview::load_start(cue, Start::AfterSneak).unwrap();
    eprintln!("after-sneak warm {:.3}s", warm.elapsed().as_secs_f64());
    assert!(warm.elapsed().as_secs_f64() <= 15.0);
    assert_eq!(s.native_checkpoint_bytes().unwrap(), bytes);
    let position = s.player().unwrap().position;
    for _ in 0..16 {
        s.step_plain(
            Pad {
                up: true,
                ..Pad::default()
            },
            2,
        )
        .unwrap();
    }
    assert_ne!(s.player().unwrap().position, position);
    s.try_reset().unwrap();
    assert_eq!(s.start_point(), Start::AfterSneak);
    forest_boundary(&s);
    assert_eq!(s.native_checkpoint_bytes().unwrap(), bytes);
}
