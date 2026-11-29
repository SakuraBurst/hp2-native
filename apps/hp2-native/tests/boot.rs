//! Disc-backed regression for early confirm presses during startup.
#![allow(clippy::unwrap_used, clippy::panic)]
use hp2_native::player_preview::{Pad, PlayerPreview, checkpoint::Start};

use hp2_test_data::disc;
static GAME: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn early_boot_confirm_never_leaves_a_reverb_dma_pending() {
    let _serial = GAME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(cue) = disc() else { return };
    for press in 0..=20 {
        let mut scene = PlayerPreview::load_start(&cue, Start::Boot).unwrap();
        for frame in 0..300 {
            let mut pad = Pad::default();
            pad.set("CROSS", (press..press + 3).contains(&frame))
                .unwrap();
            scene
                .step_plain(pad, 2)
                .unwrap_or_else(|e| panic!("press {press}, frame {frame}: {e}"));
            let _ = scene.take_audio();
        }
    }
}

#[test]
fn repeated_confirm_from_loader_completes_reverb_dma() {
    let _serial = GAME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(cue) = disc() else { return };
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let work = std::env::temp_dir().join(format!("hp2-boot-{}-{nonce}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    let events = (0..4000)
        .step_by(7)
        .flat_map(|frame| {
            [
                format!(r#"{{"frame":{frame},"action":"press","button":"CROSS"}}"#),
                format!(
                    r#"{{"frame":{},"action":"release","button":"CROSS"}}"#,
                    frame + 2
                ),
            ]
        })
        .collect::<Vec<_>>()
        .join(",");
    let input = work.join("mash.json");
    std::fs::write(&input, format!(r#"{{"schema":"hp2.runtime.player-input-schedule/1","frames":4000,"events":[{events}],"captures":[]}}"#)).unwrap();
    // Without a card, and with a new formatted card: mashing then also declines save creation
    // (35E8C) and cycles through the card dialogs.
    for (run, card) in [("run", None), ("run-card", Some(work.join("new.mcd")))] {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_hp2-native"));
        command
            .arg("--cue")
            .arg(&cue)
            .args([
                "--headless",
                "--diagnostics",
                "bounded",
                "--frame-interpolation",
                "off",
                "--input",
            ])
            .arg(&input)
            .arg("--output")
            .arg(work.join(run))
            .env("XDG_CACHE_HOME", work.join("cache"))
            .env("XDG_DATA_HOME", work.join("data"));
        if let Some(card) = card {
            command.arg("--memory-card").arg(card);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{run}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    std::fs::remove_dir_all(work).unwrap();
}

fn arguments(scene: &PlayerPreview) -> [u32; 4] {
    let hp2_native::player_preview::SceneWorld::Native(native) = &scene.world;
    native.scene_arguments()
}
fn health(scene: &PlayerPreview) -> u32 {
    let hp2_native::player_preview::SceneWorld::Native(native) = &scene.world;
    native
        .parts
        .level
        .initial_memory()
        .unwrap()
        .read_current_u32(0x84A7C)
        .unwrap()
}
#[test]
fn game_over_retry_restores_health_and_player_control() {
    let _serial = GAME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(cue) = disc() else { return };
    let mut scene = PlayerPreview::load_start(&cue, Start::AfterCar).unwrap();
    for frame in 0..4600 {
        scene.step_plain(Pad::default(), 2).unwrap();
        let _ = scene.take_audio();
        if frame == 4521 {
            assert_eq!(arguments(&scene), [0, 0, 999, 3]);
        }
    }
    assert_eq!(arguments(&scene), [0, 0, 999, 3]);
    let mut returned = false;
    for frame in 4600..4900 {
        let mut pad = Pad::default();
        pad.set("CROSS", (4611..4614).contains(&frame)).unwrap();
        scene.step_plain(pad, 2).unwrap();
        let _ = scene.take_audio();
        let hp2_native::player_preview::SceneWorld::Native(native) = &scene.world;
        if arguments(&scene) == [1, 1, 5, 0] && native.loading_pixels().is_none() {
            returned = true;
            break;
        }
    }
    assert!(returned, "Retry must return to the Willow level");
    assert_eq!(health(&scene), 0x6000);
    // Retry replays the ordinary Willow introduction before returning control.
    let mut controllable = false;
    for _ in 0..1800 {
        if scene.world.engine.word(0x7F274).unwrap() == 0
            && scene.world.engine.word(0x7E160).unwrap() == 0
            && scene.world.global(36).unwrap() == hp2_potter_actors::value::Value::ZERO
        {
            controllable = true;
            break;
        }
        scene.step_plain(Pad::default(), 2).unwrap();
        let _ = scene.take_audio();
    }
    assert!(
        controllable,
        "Retry introduction must return player control"
    );
    let before = scene.player_position().unwrap();
    let mut left = Pad::default();
    left.set("LEFT", true).unwrap();
    for _ in 0..30 {
        scene.step_plain(left, 2).unwrap();
        let _ = scene.take_audio();
    }
    assert_ne!(scene.player_position().unwrap(), before);
}
#[test]
fn menu_demo_returns_to_menu_without_input() {
    let _serial = GAME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(cue) = disc() else { return };
    let mut scene = PlayerPreview::load_start(&cue, Start::Menu).unwrap();
    let mut demo = false;
    for frame in 0..2200 {
        scene.step_plain(Pad::default(), 2).unwrap();
        let _ = scene.take_audio();
        if scene.world.engine.word(0x7DBB8).unwrap() == 3 {
            assert_eq!(arguments(&scene), [1, 2, 4, 0]);
            demo = true;
        }
        if frame == 1520 {
            assert!(demo);
        }
    }
    assert!(demo);
    assert_eq!(scene.world.engine.word(0x7DBB8).unwrap(), 1);
    assert_eq!(arguments(&scene), [1, 0, 0, 3]);
}
