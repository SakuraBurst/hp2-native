//! Official English ordinary-pad route to menu, recorded in task 083.
//! Replays gameplay inputs from after-duel; production reads no evidence files.
use super::*;
const FRAMES: u64 = 451;
const EDGES: &[(u64, u16)] = &[
    (30, 0x0008),
    (31, 0x0000),
    (60, 0x0040),
    (61, 0x0000),
    (90, 0x4000),
    (91, 0x0000),
    (120, 0x0080),
    (121, 0x0000),
    (150, 0x4000),
    (151, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterDuel)?;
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
                start: held & 8 != 0,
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
        return Err(PlayerError::Continuation("menu input boundary".into()));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(scene, Start::Menu, 46599, "T1I0M000.WAD", 13, [1, 0, 0, 3])?;
    if scene.world.engine.word(0x7DBB8)? != 1
        || scene.world.engine.word(0x7DBC0)? != 1
        || scene.world.engine.word(0x7DB58)? != 0
        || scene.world.engine.words.read(0, 0x7F770, 1)? != 0
    {
        return Err(PlayerError::Continuation("menu input boundary".into()));
    }
    Ok(())
}
