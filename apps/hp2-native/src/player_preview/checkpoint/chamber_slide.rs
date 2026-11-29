//! Official English ordinary-pad route to after-chamber-slide, recorded in task 083.
//! Replays gameplay inputs from after-chamber-entry; production reads no evidence files.
use super::*;
const FRAMES: u64 = 2776;
const EDGES: &[(u64, u16)] = &[
    (0, 0x0030),
    (12, 0x0000),
    (16, 0x4030),
    (24, 0x4010),
    (32, 0x4030),
    (36, 0x0000),
    (40, 0x0060),
    (44, 0x00C0),
    (48, 0x0000),
    (52, 0x4030),
    (56, 0x0010),
    (60, 0x0090),
    (64, 0x0030),
    (68, 0x0020),
    (72, 0x0030),
    (76, 0x0020),
    (80, 0x0000),
    (88, 0x0030),
    (100, 0x0000),
    (108, 0x0040),
    (112, 0x4030),
    (132, 0x0000),
    (136, 0x0060),
    (140, 0x0040),
    (144, 0x4030),
    (164, 0x4010),
    (204, 0x4030),
    (208, 0x4010),
    (220, 0x0030),
    (224, 0x0060),
    (236, 0x4090),
    (248, 0x0090),
    (252, 0x0080),
    (256, 0x00C0),
    (260, 0x0080),
    (264, 0x4090),
    (276, 0x0080),
    (280, 0x0000),
    (296, 0x4090),
    (300, 0x0000),
    (304, 0x0090),
    (308, 0x00C0),
    (312, 0x4090),
    (332, 0x4010),
    (336, 0x4090),
    (340, 0x4010),
    (472, 0x0000),
    (476, 0x0010),
    (480, 0x0040),
    (484, 0x0000),
    (488, 0x4030),
    (508, 0x0000),
    (512, 0x0030),
    (516, 0x0020),
    (520, 0x0060),
    (524, 0x0010),
    (528, 0x4030),
    (536, 0x4010),
    (544, 0x4030),
    (552, 0x4010),
    (616, 0x0000),
    (620, 0x0030),
    (624, 0x0060),
    (628, 0x0040),
    (632, 0x4030),
    (652, 0x0020),
    (656, 0x0040),
    (660, 0x0000),
    (664, 0x4030),
    (692, 0x4010),
    (716, 0x0040),
    (720, 0x0060),
    (724, 0x0040),
    (728, 0x4010),
    (736, 0x4030),
    (740, 0x4010),
    (756, 0x4030),
    (764, 0x0000),
    (772, 0x4010),
    (780, 0x0000),
    (784, 0x0020),
    (788, 0x00C0),
    (792, 0x4010),
    (804, 0x0000),
    (808, 0x0030),
    (812, 0x0080),
    (816, 0x4010),
    (856, 0x00C0),
    (864, 0x0040),
    (868, 0x4090),
    (892, 0x0090),
    (896, 0x0080),
    (900, 0x00C0),
    (904, 0x0040),
    (908, 0x4090),
    (928, 0x4010),
    (936, 0x4090),
    (948, 0x4010),
    (988, 0x0010),
    (996, 0x0040),
    (1000, 0x0000),
    (1004, 0x4030),
    (1016, 0x0000),
    (1024, 0x0030),
    (1028, 0x0000),
    (1032, 0x0030),
    (1036, 0x00C0),
    (1040, 0x0040),
    (1044, 0x4090),
    (1060, 0x0000),
    (1064, 0x0090),
    (1068, 0x0080),
    (1072, 0x00C0),
    (1076, 0x0090),
    (1084, 0x4090),
    (1088, 0x0090),
    (1096, 0x4090),
    (1108, 0x4010),
    (1160, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterChamberEntry)?;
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
            "after-chamber-slide input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterChamberSlide,
        374423,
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
            "after-chamber-slide control boundary".into(),
        ));
    }
    let actor = scene
        .world
        .actor_of(scene.world.player)
        .ok_or_else(|| PlayerError::Continuation("after-chamber-slide player actor".into()))?;
    if scene.world.local(actor, 12)? != Value::Int(0x1000) {
        return Err(PlayerError::Continuation(
            "after-chamber-slide player mode boundary".into(),
        ));
    }
    Ok(())
}
