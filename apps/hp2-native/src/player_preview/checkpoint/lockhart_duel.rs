//! Official English ordinary-pad route to after-lockhart-duel, recorded in task 083.
//! Replays gameplay inputs from after-chamber-slide; production reads no evidence files.
use super::*;
const FRAMES: u64 = 2605;
const EDGES: &[(u64, u16)] = &[
    (0, 0x4080),
    (72, 0x0080),
    (87, 0x4020),
    (159, 0x0020),
    (174, 0x4080),
    (246, 0x0080),
    (261, 0x4020),
    (333, 0x0020),
    (348, 0x4080),
    (420, 0x0080),
    (435, 0x4020),
    (507, 0x0020),
    (522, 0x4080),
    (594, 0x0080),
    (609, 0x4020),
    (681, 0x0020),
    (696, 0x4080),
    (768, 0x0080),
    (783, 0x4020),
    (855, 0x0020),
    (870, 0x4080),
    (942, 0x0080),
    (957, 0x4020),
    (1000, 0x4080),
    (1060, 0x0080),
    (1068, 0x4020),
    (1128, 0x0020),
    (1136, 0x4080),
    (1196, 0x0080),
    (1204, 0x4020),
    (1220, 0x0080),
    (1221, 0x4020),
    (1281, 0x0020),
    (1296, 0x4080),
    (1356, 0x0080),
    (1371, 0x4020),
    (1431, 0x0020),
    (1446, 0x4080),
    (1506, 0x0080),
    (1521, 0x4020),
    (1581, 0x0020),
    (1596, 0x4080),
    (1656, 0x0080),
    (1671, 0x4020),
    (1698, 0x0020),
    (1706, 0x4020),
    (1731, 0x0020),
    (1746, 0x4080),
    (1799, 0x0080),
    (1801, 0x4080),
    (1806, 0x0080),
    (1821, 0x4020),
    (1881, 0x0020),
    (1896, 0x4080),
    (1956, 0x0080),
    (1971, 0x4020),
    (1996, 0x0020),
    (1998, 0x4020),
    (2031, 0x0020),
    (2046, 0x4080),
    (2067, 0x0080),
    (2069, 0x4080),
    (2106, 0x0080),
    (2121, 0x4020),
    (2152, 0x0020),
    (2154, 0x4020),
    (2181, 0x0020),
    (2196, 0x0000),
    (2559, 0x0020),
    (2575, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterChamberSlide)?;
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
            "after-lockhart-duel input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterLockhartDuel,
        377028,
        "T1L5M008.WAD",
        90,
        [1, 5, 8, 0],
    )?;
    if scene.world.engine.word(0x7F274)? != 0
        || scene.world.engine.word(0x7E160)? != 0
        || scene.world.global(36)? != Value::ZERO
        || scene.player()?.state_flags & 0x0100_0000 != 0
    {
        return Err(PlayerError::Continuation(
            "after-lockhart-duel control boundary".into(),
        ));
    }
    let actor = scene
        .world
        .actor_of(scene.world.player)
        .ok_or_else(|| PlayerError::Continuation("after-lockhart-duel player actor".into()))?;
    if scene.world.local(actor, 12)? != Value::Int(0x1000) {
        return Err(PlayerError::Continuation(
            "after-lockhart-duel player mode boundary".into(),
        ));
    }
    Ok(())
}
