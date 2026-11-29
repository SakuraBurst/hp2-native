//! A user-owned official disc can validate the complete cold story chain.
#![allow(clippy::unwrap_used, clippy::panic)]
use hp2_native::player_preview::{PlayerPreview, SceneWorld};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};
#[test]
#[ignore = "cold full-game preparation from the loader handoff; run once after the final release build"]
fn official_disc_chain_prepares_and_validates_after_credits_from_root() {
    let Some(cue) = hp2_test_data::disc() else {
        return;
    };
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let work = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../target/work/task-085/chain-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir_all(&work).unwrap();
    let cache = std::env::var_os("HP2_CHAIN_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| work.join("cache"));
    assert!(!cache.exists(), "the chain check requires a cold cache");
    let input = work.join("one.json");
    fs::write(
        &input,
        r#"{"schema":"hp2.runtime.player-input-schedule/1","frames":1,"events":[],"captures":[]}"#,
    )
    .unwrap();
    let binary = Path::new(env!("CARGO_BIN_EXE_hp2-native"));
    let status = Command::new(binary)
        .arg(&cue)
        .args(["--start", "after-credits", "--headless", "--input"])
        .arg(input)
        .arg("--output")
        .arg(work.join("run"))
        .env("XDG_CACHE_HOME", &cache)
        .env("XDG_DATA_HOME", work.join("data"))
        .status()
        .unwrap();
    assert!(
        status.success(),
        "ordinary root routes must pass every production validate_boundary"
    );
    let engine = hp2_native::hash::sha256_hex(&fs::read(binary).unwrap());
    let directory = cache.join("hp2-native/checkpoints/v1").join(engine);
    let paths = fs::read_dir(directory)
        .unwrap()
        .map(|e| e.unwrap().path().join("after-credits.hp2"))
        .filter(|p| p.is_file())
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 1);
    let bytes = fs::read(paths.first().unwrap()).unwrap();
    let scene = PlayerPreview::from_native_checkpoint(&cue, bytes.get(212..).unwrap()).unwrap();
    let SceneWorld::Native(native) = &scene.world;
    assert_eq!(
        native
            .parts
            .level
            .initial_memory()
            .unwrap()
            .read_current_u32(0x84A7C)
            .unwrap(),
        0x8000
    );
    eprintln!(
        "cold after-credits validated: frame {}, {}",
        scene.frames, scene.level.world.name
    );
}
