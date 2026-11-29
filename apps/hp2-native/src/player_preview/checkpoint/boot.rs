//! Fresh root boundary after the ordinary language fade-in; no pad edge or cache is needed.
use super::*;
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    run_mode(cue, false)
}
pub(super) fn run_traced(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    run_mode(cue, true)
}
fn run_mode(cue: &Path, trace: bool) -> Result<PlayerPreview, PlayerError> {
    let started = std::time::Instant::now();
    let mut scene = PlayerPreview::load_boot_root(cue, trace)?;
    for _ in 0..120 {
        if scene.world.engine.word(0x7DB58)? == 0 {
            validate(&scene)?;
            scene.native_start = Start::Boot;
            eprintln!(
                "hp2-native: boot ready in {:.3}s; R restores language",
                started.elapsed().as_secs_f64()
            );
            return Ok(scene);
        }
        scene.step_plain(Pad::default(), 2)?;
    }
    Err(PlayerError::Continuation(
        "boot language fade-in did not complete".into(),
    ))
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_full_health(scene, Start::Boot)?;
    let SceneWorld::Native(native) = &scene.world;
    if scene.level.world.name != "T1I0M001.WAD"
        || native.scene_arguments() != [1, 0, 1, 3]
        || scene.world.engine.word(0x7DBB8)? != 8
        || scene.world.engine.word(0x7DBC0)? != 0
        || scene.world.engine.word(0x7DB58)? != 0
        || scene.world.engine.words.read(0, 0x80210, 1)? != 1
    {
        return Err(PlayerError::Continuation("boot language boundary".into()));
    }
    Ok(())
}
