//! Official English ordinary-pad route to after-match-intro, recorded in task 083.
//! Replays gameplay inputs from after-boomslang; production reads no evidence files.
use super::*;
const FRAMES: u64 = 6744;
const EDGES: &[(u64, u16)] = &[
    (0, 0x0010),
    (12, 0x0030),
    (13, 0x0010),
    (18, 0x0030),
    (19, 0x0010),
    (23, 0x0030),
    (24, 0x0010),
    (27, 0x0030),
    (28, 0x0010),
    (31, 0x0030),
    (32, 0x0010),
    (34, 0x0030),
    (35, 0x0010),
    (38, 0x0030),
    (39, 0x0010),
    (41, 0x0030),
    (42, 0x0010),
    (45, 0x0030),
    (46, 0x0010),
    (48, 0x0030),
    (49, 0x0010),
    (51, 0x0030),
    (52, 0x0010),
    (54, 0x0030),
    (55, 0x0010),
    (57, 0x0030),
    (58, 0x0010),
    (60, 0x0030),
    (61, 0x0010),
    (63, 0x0030),
    (64, 0x0010),
    (73, 0x0030),
    (76, 0x0010),
    (80, 0x0030),
    (82, 0x0010),
    (84, 0x0030),
    (85, 0x0010),
    (86, 0x0030),
    (89, 0x0010),
    (97, 0x0030),
    (98, 0x0010),
    (99, 0x0030),
    (100, 0x0010),
    (101, 0x0030),
    (103, 0x0010),
    (106, 0x0030),
    (107, 0x0010),
    (108, 0x0030),
    (109, 0x0010),
    (133, 0x0030),
    (136, 0x0010),
    (139, 0x0030),
    (141, 0x0000),
    (161, 0x8000),
    (165, 0x0000),
    (1965, 0x0060),
    (1981, 0x0080),
    (1984, 0x0090),
    (1989, 0x8000),
    (1993, 0x0000),
    (3793, 0x0010),
    (3823, 0x0090),
    (3824, 0x0010),
    (3825, 0x0090),
    (3827, 0x0010),
    (3831, 0x0090),
    (3833, 0x0010),
    (3837, 0x0090),
    (3838, 0x0010),
    (3839, 0x0090),
    (3841, 0x0010),
    (3845, 0x0090),
    (3846, 0x0010),
    (3847, 0x0090),
    (3849, 0x0010),
    (3853, 0x0090),
    (3854, 0x0010),
    (3855, 0x0090),
    (3857, 0x0010),
    (3861, 0x0090),
    (3862, 0x0010),
    (3863, 0x0090),
    (3865, 0x0010),
    (3869, 0x0090),
    (3870, 0x0010),
    (3871, 0x0090),
    (3873, 0x0000),
    (5473, 0x8000),
    (5477, 0x0000),
    (5735, 0x4000),
    (5737, 0x0000),
    (5777, 0x4000),
    (5779, 0x0000),
    (5819, 0x4000),
    (5821, 0x0000),
    (5861, 0x4000),
    (5863, 0x0000),
    (5903, 0x4000),
    (5905, 0x0000),
    (5945, 0x4000),
    (5947, 0x0000),
    (5987, 0x4000),
    (5989, 0x0000),
    (6029, 0x4000),
    (6031, 0x0000),
    (6071, 0x4000),
    (6073, 0x0000),
    (6113, 0x4000),
    (6115, 0x0000),
    (6155, 0x4000),
    (6157, 0x0000),
    (6197, 0x4000),
    (6199, 0x0000),
    (6239, 0x4000),
    (6241, 0x0000),
    (6281, 0x4000),
    (6283, 0x0000),
    (6323, 0x4000),
    (6325, 0x0000),
    (6365, 0x4000),
    (6367, 0x0000),
    (6407, 0x4000),
    (6409, 0x0000),
    (6449, 0x4000),
    (6451, 0x0000),
    (6491, 0x4000),
    (6493, 0x0000),
    (6701, 0x4000),
    (6703, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterBoomslang)?;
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
            "after-match-intro input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterMatchIntro,
        225541,
        "T1L9M001.WAD",
        56,
        [1, 9, 1, 0],
    )?;
    if scene.world.engine.word(0x7F274)? != 0 || scene.world.engine.word(0x7E160)? != 0 {
        return Err(PlayerError::Continuation(
            "after-match-intro control boundary".into(),
        ));
    }
    let SceneWorld::Native(native) = &scene.world;
    // 061 Boomslang skin (0x47) is earned; the match result flag 0x82 is not yet set.
    let flag = |id| {
        native
            .parts
            .level
            .progress_flag(hp2_potter_actors::level_state::ProgressFlagId(id))
            .map_err(|e| PlayerError::Continuation(e.to_string()))
    };
    if !flag(0x47)? || flag(0x82)? {
        return Err(PlayerError::Continuation(
            "after-match-intro progress flags".into(),
        ));
    }
    Ok(())
}
