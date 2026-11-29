//! Official English ordinary-pad route to after-potions, recorded in task 083.
//! Replays gameplay inputs from after-deathday; production reads no evidence files.
use super::*;
const FRAMES: u64 = 3021;
const EDGES: &[(u64, u16)] = &[
    (26, 0x4000),
    (29, 0x0000),
    (32, 0x2000),
    (35, 0x0000),
    (38, 0x1000),
    (41, 0x0000),
    (44, 0x4000),
    (47, 0x0000),
    (50, 0x2000),
    (53, 0x0000),
    (56, 0x8000),
    (59, 0x0000),
    (62, 0x1000),
    (65, 0x0000),
    (68, 0x8000),
    (71, 0x0000),
    (74, 0x2000),
    (77, 0x0000),
    (80, 0x8000),
    (83, 0x0000),
    (86, 0x4000),
    (89, 0x0000),
    (92, 0x1000),
    (95, 0x0000),
    (98, 0x8000),
    (101, 0x0000),
    (104, 0x2000),
    (107, 0x0000),
    (110, 0x4000),
    (113, 0x0000),
    (116, 0x1000),
    (119, 0x0000),
    (122, 0x8000),
    (125, 0x0000),
    (128, 0x4000),
    (131, 0x0000),
    (134, 0x2000),
    (137, 0x0000),
    (140, 0x8000),
    (143, 0x0000),
    (146, 0x1000),
    (149, 0x0000),
    (152, 0x8000),
    (155, 0x0000),
    (158, 0x2000),
    (161, 0x0000),
    (164, 0x4000),
    (167, 0x0000),
    (170, 0x2000),
    (173, 0x0000),
    (176, 0x8000),
    (179, 0x0000),
    (182, 0x4000),
    (185, 0x0000),
    (188, 0x8000),
    (191, 0x0000),
    (194, 0x1000),
    (197, 0x0000),
    (200, 0x4000),
    (203, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterDeathday)?;
    let (mut next, mut held) = (0, 0);
    for frame in 0..FRAMES {
        while let Some(&(at, buttons)) = EDGES.get(next) {
            if at != frame {
                break;
            }
            held = buttons;
            next += 1;
        }
        scene.step_plain(
            Pad {
                axes: None,
                start: false,
                select: false,
                r1: held & 0x800 != 0,
                circle: held & PAD_CIRCLE != 0,
                triangle: held & PAD_TRIANGLE != 0,
                up: held & PAD_UP != 0,
                down: held & PAD_DOWN != 0,
                left: held & PAD_LEFT != 0,
                right: held & PAD_RIGHT != 0,
                cross: held & PAD_CROSS != 0,
                square: held & PAD_SQUARE != 0,
            },
            2,
        )?;
    }
    if next != EDGES.len() {
        return Err(PlayerError::Continuation(
            "after-potions input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterPotions,
        214875,
        "T1L8M003.WAD",
        54,
        [1, 8, 3, 0],
    )?;
    if scene.world.engine.word(0x7F274)? != 0 || scene.world.engine.word(0x7E160)? != 0 {
        return Err(PlayerError::Continuation(
            "after-potions control boundary".into(),
        ));
    }
    if scene.world.global(36)?.int("after-potions forced walk")? != 0 {
        return Err(PlayerError::Continuation(
            "after-potions forced walk still active".into(),
        ));
    }
    let SceneWorld::Native(native) = &scene.world;
    for flag in [0x46, 0x7E, 0x8C] {
        if !native
            .parts
            .level
            .progress_flag(hp2_potter_actors::level_state::ProgressFlagId(flag))
            .map_err(|e| PlayerError::Continuation(e.to_string()))?
        {
            return Err(PlayerError::Continuation(format!(
                "after-potions missing progress flag {flag:#x}"
            )));
        }
    }
    Ok(())
}
