//! Official English ordinary-pad route to after-chamber-entry, recorded in task 083.
//! Replays gameplay inputs from after-aragog; production reads no evidence files.
use super::*;
const FRAMES: u64 = 11406;
const EDGES: &[(u64, u16)] = &[
    (0, 0x00C0),
    (24, 0x0080),
    (45, 0x0090),
    (64, 0x0010),
    (71, 0x0090),
    (80, 0x0010),
    (100, 0x0090),
    (137, 0x0010),
    (152, 0x0090),
    (153, 0x0010),
    (154, 0x0090),
    (156, 0x0010),
    (158, 0x0090),
    (160, 0x0010),
    (183, 0x0090),
    (185, 0x0000),
    (485, 0x0020),
    (500, 0x0030),
    (515, 0x0010),
    (525, 0x0030),
    (526, 0x0010),
    (527, 0x0030),
    (529, 0x0010),
    (531, 0x0030),
    (533, 0x0010),
    (535, 0x0030),
    (538, 0x0010),
    (541, 0x0030),
    (544, 0x0010),
    (547, 0x0090),
    (559, 0x0010),
    (568, 0x0090),
    (570, 0x0010),
    (572, 0x0090),
    (574, 0x0010),
    (576, 0x0090),
    (579, 0x0010),
    (582, 0x0090),
    (585, 0x0010),
    (587, 0x0090),
    (588, 0x8000),
    (589, 0x0000),
    (2589, 0x0040),
    (2632, 0x0010),
    (2694, 0x8000),
    (2695, 0x0000),
    (3095, 0x0040),
    (3161, 0x00C0),
    (3174, 0x0000),
    (3194, 0x8000),
    (3195, 0x0000),
    (3595, 0x0020),
    (3606, 0x0030),
    (3617, 0x0010),
    (3663, 0x0000),
    (4028, 0x0010),
    (4071, 0x0000),
    (4093, 0x0020),
    (4112, 0x0060),
    (4116, 0x0020),
    (4120, 0x0000),
    (4158, 0x0010),
    (4182, 0x0090),
    (4186, 0x0010),
    (4190, 0x0000),
    (4223, 0x0080),
    (4243, 0x00C0),
    (4247, 0x0080),
    (4251, 0x0000),
    (4288, 0x0010),
    (4306, 0x0030),
    (4310, 0x0010),
    (4354, 0x0000),
    (4374, 0x8000),
    (4382, 0x0000),
    (4732, 0x0030),
    (4757, 0x0010),
    (4761, 0x0030),
    (4765, 0x0010),
    (4772, 0x0030),
    (4808, 0x0010),
    (4818, 0x0000),
    (5012, 0x0010),
    (5050, 0x0000),
    (5102, 0x0080),
    (5122, 0x00C0),
    (5126, 0x0080),
    (5129, 0x0000),
    (5147, 0x0010),
    (5168, 0x0030),
    (5172, 0x0010),
    (5175, 0x0000),
    (5192, 0x0020),
    (5205, 0x0060),
    (5209, 0x0020),
    (5213, 0x0000),
    (5237, 0x0010),
    (5261, 0x0030),
    (5263, 0x0000),
    (5282, 0x0020),
    (5301, 0x0060),
    (5305, 0x0020),
    (5308, 0x0010),
    (5356, 0x0080),
    (5385, 0x0090),
    (5389, 0x0080),
    (5393, 0x0090),
    (5397, 0x0080),
    (5401, 0x0090),
    (5403, 0x0010),
    (5408, 0x0000),
    (5428, 0x8000),
    (5436, 0x0000),
    (5786, 0x0020),
    (5797, 0x0030),
    (5813, 0x0010),
    (5824, 0x0030),
    (5826, 0x0010),
    (5829, 0x0030),
    (5831, 0x0010),
    (5833, 0x0030),
    (5836, 0x0010),
    (5840, 0x0030),
    (5843, 0x0010),
    (5845, 0x0030),
    (5847, 0x0010),
    (5873, 0x0030),
    (5891, 0x0010),
    (5901, 0x0030),
    (5902, 0x0010),
    (5903, 0x0030),
    (5905, 0x0010),
    (5907, 0x0030),
    (5909, 0x0010),
    (5911, 0x0030),
    (5913, 0x0010),
    (5914, 0x0030),
    (5915, 0x0010),
    (5916, 0x0030),
    (5917, 0x0010),
    (5918, 0x0030),
    (5920, 0x0010),
    (5922, 0x0030),
    (5925, 0x0010),
    (5929, 0x0030),
    (5931, 0x0010),
    (5935, 0x0030),
    (5937, 0x0010),
    (5940, 0x0030),
    (5957, 0x0010),
    (5963, 0x0030),
    (5967, 0x0010),
    (5985, 0x0090),
    (5986, 0x0010),
    (5987, 0x0090),
    (5988, 0x0010),
    (5989, 0x0090),
    (5991, 0x0010),
    (5994, 0x0090),
    (5997, 0x0000),
    (6017, 0x8000),
    (6025, 0x0000),
    (6825, 0x0020),
    (6836, 0x0030),
    (6851, 0x0010),
    (6860, 0x0030),
    (6862, 0x0010),
    (6864, 0x0030),
    (6867, 0x0010),
    (6870, 0x0030),
    (6873, 0x0000),
    (6893, 0x0030),
    (6911, 0x0090),
    (6917, 0x0030),
    (6931, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterAragog)?;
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
            "after-chamber-entry input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterChamberEntry,
        371647,
        "T1L5M007.WAD",
        89,
        [1, 5, 7, 0],
    )?;
    if scene.world.engine.word(0x7F274)? != 0
        || scene.world.engine.word(0x7E160)? != 0
        || scene.world.global(36)? != Value::ZERO
        || scene.player()?.state_flags & 0x0100_0000 != 0
    {
        return Err(PlayerError::Continuation(
            "after-chamber-entry control boundary".into(),
        ));
    }
    let actor = scene
        .world
        .actor_of(scene.world.player)
        .ok_or_else(|| PlayerError::Continuation("after-chamber-entry player actor".into()))?;
    if scene.world.local(actor, 12)? != Value::Int(0x2c000) {
        return Err(PlayerError::Continuation(
            "after-chamber-entry player mode boundary".into(),
        ));
    }
    Ok(())
}
