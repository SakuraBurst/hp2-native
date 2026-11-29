//! Fixed ordinary pad route from the root: language, new game without a card, book, Burrow.
use super::*;

const FRAMES: u32 = 5665;
const EDGES: &[(u32, u16)] = &[
    (120, 0x4000),
    (121, 0x0000),
    (300, 0x4000),
    (301, 0x0000),
    (400, 0x0020),
    (401, 0x0000),
    (430, 0x4000),
    (431, 0x0000),
    (500, 0x0080),
    (501, 0x0000),
    (530, 0x4000),
    (531, 0x0000),
];

pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = boot::run(cue)?;
    let mut next = 0;
    let mut held = 0;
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
                cross: held & PAD_CROSS != 0,
                left: held & PAD_LEFT != 0,
                right: held & PAD_RIGHT != 0,
                ..Pad::default()
            },
            2,
        )?;
    }
    if held != 0 || next != EDGES.len() {
        return Err(PlayerError::Continuation("courtyard input boundary".into()));
    }
    validate(&scene)?;
    Ok(scene)
}

pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::Courtyard,
        5677,
        "T1L2M001.WAD",
        5,
        [1, 2, 1, 0],
    )?;
    // English first-flag route, after the introductory camera/dialogue sequence.
    if scene.world.rand.seed != 1355377128 {
        return Err(PlayerError::Continuation("courtyard RNG boundary".into()));
    }
    if scene.world.engine.word(0x7F274)? != 0
        || scene.world.engine.word(0x7E160)? != 0
        || scene.player()?.state_flags & 0x0100_0000 != 0
    {
        return Err(PlayerError::Continuation(
            "courtyard player control boundary".into(),
        ));
    }
    Ok(())
}
