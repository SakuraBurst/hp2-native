//! Official English ordinary-pad route to after-brewing, recorded in task 083.
//! Replays gameplay inputs from after-menagerie; production reads no evidence files.
use super::*;
const FRAMES: u64 = 2721;
const EDGES: &[(u64, u16)] = &[
    (0, 0x0080),
    (20, 0x0090),
    (35, 0x0010),
    (40, 0x0090),
    (42, 0x0000),
    (52, 0x8000),
    (54, 0x0000),
    (554, 0x0020),
    (565, 0x0030),
    (579, 0x0010),
    (586, 0x0030),
    (589, 0x0010),
    (592, 0x0030),
    (595, 0x0010),
    (640, 0x0090),
    (643, 0x0010),
    (647, 0x0090),
    (651, 0x0010),
    (734, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterMenagerie)?;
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
            "after-brewing input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterBrewing,
        247328,
        "T1L5M006.WAD",
        63,
        [1, 5, 6, 0],
    )?;
    if scene.world.engine.word(0x7F274)? != 0
        || scene.world.engine.word(0x7E160)? != 0
        || scene.player()?.state_flags & 0x0100_0000 != 0
    {
        return Err(PlayerError::Continuation(
            "after-brewing control boundary".into(),
        ));
    }
    let SceneWorld::Native(native) = &scene.world;
    // HermioneSitting8CA10 writes flag4F through3D120 at the end of the brewing scene.
    if !native
        .parts
        .level
        .progress_flag(hp2_potter_actors::level_state::ProgressFlagId(0x4F))
        .map_err(|e| PlayerError::Continuation(e.to_string()))?
    {
        return Err(PlayerError::Continuation(
            "after-brewing scene flag boundary".into(),
        ));
    }
    Ok(())
}
