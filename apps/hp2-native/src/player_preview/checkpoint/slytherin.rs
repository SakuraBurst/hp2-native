//! Official English ordinary-pad route to after-slytherin, recorded in task 083.
//! Replays gameplay inputs from after-polyjuice; production reads no evidence files.
use super::*;
const FRAMES: u64 = 5383;
const EDGES: &[(u64, u16)] = &[
    (0, 0x0010),
    (131, 0x0090),
    (142, 0x0010),
    (155, 0x0090),
    (184, 0x0010),
    (201, 0x0090),
    (202, 0x0010),
    (215, 0x0090),
    (227, 0x0030),
    (240, 0x0020),
    (264, 0x0030),
    (274, 0x0010),
    (307, 0x0030),
    (337, 0x0010),
    (367, 0x0030),
    (372, 0x0010),
    (393, 0x0030),
    (401, 0x0010),
    (411, 0x0030),
    (421, 0x0010),
    (429, 0x0030),
    (440, 0x0090),
    (449, 0x0080),
    (476, 0x0090),
    (504, 0x0010),
    (549, 0x0030),
    (550, 0x0040),
    (555, 0x0010),
    (638, 0x0030),
    (672, 0x0010),
    (698, 0x0030),
    (701, 0x0010),
    (719, 0x0030),
    (728, 0x0090),
    (735, 0x0080),
    (764, 0x0090),
    (783, 0x0010),
    (809, 0x0090),
    (831, 0x0080),
    (835, 0x0090),
    (844, 0x0010),
    (864, 0x0030),
    (875, 0x0010),
    (883, 0x0030),
    (913, 0x0010),
    (924, 0x0090),
    (952, 0x0010),
    (967, 0x0090),
    (982, 0x0010),
    (989, 0x0090),
    (1009, 0x0010),
    (1047, 0x0030),
    (1051, 0x0090),
    (1062, 0x0080),
    (1098, 0x0090),
    (1110, 0x0010),
    (1127, 0x0030),
    (1157, 0x0010),
    (1161, 0x0030),
    (1175, 0x0010),
    (1217, 0x0030),
    (1250, 0x0010),
    (1299, 0x0030),
    (1301, 0x0020),
    (1327, 0x0030),
    (1346, 0x0010),
    (1356, 0x0090),
    (1375, 0x0010),
    (1381, 0x0080),
    (1399, 0x0090),
    (1421, 0x0010),
    (1429, 0x0090),
    (1443, 0x0010),
    (1458, 0x0090),
    (1462, 0x0030),
    (1487, 0x0010),
    (1503, 0x0030),
    (1518, 0x0080),
    (1541, 0x0090),
    (1558, 0x0010),
    (1582, 0x0090),
    (1583, 0x0010),
    (1588, 0x0090),
    (1592, 0x0010),
    (1601, 0x0090),
    (1608, 0x0010),
    (1618, 0x0090),
    (1628, 0x0010),
    (1638, 0x0090),
    (1653, 0x0020),
    (1684, 0x0030),
    (1699, 0x0010),
    (1743, 0x0030),
    (1751, 0x0020),
    (1762, 0x0030),
    (1784, 0x0010),
    (1824, 0x0030),
    (1836, 0x0090),
    (1842, 0x0080),
    (1850, 0x0090),
    (1876, 0x0010),
    (1891, 0x0030),
    (1913, 0x0020),
    (1925, 0x0060),
    (1931, 0x0040),
    (1951, 0x00C0),
    (1964, 0x0040),
    (1976, 0x00C0),
    (1982, 0x0090),
    (2029, 0x0080),
    (2031, 0x0090),
    (2048, 0x0010),
    (2071, 0x0090),
    (2074, 0x0030),
    (2110, 0x0020),
    (2111, 0x0010),
    (2112, 0x0090),
    (2155, 0x0010),
    (2157, 0x0090),
    (2171, 0x0010),
    (2194, 0x0090),
    (2211, 0x0010),
    (2219, 0x0080),
    (2241, 0x0090),
    (2263, 0x0010),
    (2301, 0x0030),
    (2313, 0x0010),
    (2336, 0x0030),
    (2344, 0x0020),
    (2364, 0x0030),
    (2375, 0x0010),
    (2433, 0x0030),
    (2444, 0x0010),
    (2453, 0x0030),
    (2490, 0x0010),
    (2521, 0x0030),
    (2533, 0x0010),
    (2557, 0x0090),
    (2579, 0x0010),
    (2584, 0x0080),
    (2587, 0x0090),
    (2614, 0x0010),
    (2665, 0x0090),
    (2675, 0x0010),
    (2685, 0x0090),
    (2717, 0x0010),
    (2721, 0x0090),
    (2727, 0x0010),
    (2744, 0x0090),
    (2760, 0x0010),
    (2778, 0x0030),
    (2788, 0x0010),
    (2811, 0x0030),
    (2812, 0x0020),
    (2844, 0x0030),
    (2849, 0x0010),
    (2912, 0x0030),
    (2921, 0x0020),
    (2935, 0x0030),
    (2955, 0x0010),
    (2993, 0x0030),
    (3000, 0x0010),
    (3005, 0x0030),
    (3010, 0x0010),
    (3018, 0x0090),
    (3026, 0x0080),
    (3039, 0x0090),
    (3060, 0x0010),
    (3087, 0x0090),
    (3112, 0x0010),
    (3134, 0x0090),
    (3169, 0x0010),
    (3226, 0x0020),
    (3259, 0x0030),
    (3273, 0x0010),
    (3303, 0x0090),
    (3314, 0x0010),
    (3316, 0x0030),
    (3354, 0x0010),
    (3373, 0x0030),
    (3407, 0x0010),
    (3428, 0x0030),
    (3432, 0x0010),
    (3469, 0x0090),
    (3498, 0x0010),
    (3510, 0x0090),
    (3547, 0x0010),
    (3580, 0x0090),
    (3592, 0x0010),
    (3599, 0x0090),
    (3625, 0x0010),
    (3639, 0x0090),
    (3656, 0x0010),
    (3671, 0x0090),
    (3685, 0x0010),
    (3690, 0x0030),
    (3700, 0x0020),
    (3722, 0x0030),
    (3739, 0x0010),
    (3741, 0x0090),
    (3757, 0x0080),
    (3772, 0x0090),
    (3787, 0x0010),
    (3807, 0x0090),
    (3847, 0x0010),
    (3853, 0x0030),
    (3872, 0x0010),
    (3880, 0x0030),
    (3900, 0x0010),
    (3928, 0x0030),
    (3930, 0x0090),
    (3943, 0x0080),
    (3967, 0x00C0),
    (3990, 0x0040),
    (4107, 0x0030),
    (4110, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterPolyjuice)?;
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
            "after-slytherin input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterSlytherin,
        277515,
        "T1L6M008.WAD",
        70,
        [1, 6, 8, 0],
    )?;
    let SceneWorld::Native(native) = &scene.world;
    let memory = native
        .parts
        .level
        .initial_memory()
        .ok_or_else(|| PlayerError::Continuation("after-slytherin current owner".into()))?;
    if scene.world.engine.word(0x7E160)? != 5
        || memory
            .read_current_u8(0x844C1)
            .map_err(|e| PlayerError::Continuation(e.to_string()))?
            != 1
        || memory
            .read_current_u8(0x844C2)
            .map_err(|e| PlayerError::Continuation(e.to_string()))?
            != 5
        || memory
            .read_current_u16(0x844C4)
            .map_err(|e| PlayerError::Continuation(e.to_string()))?
            != 5
        || !native
            .parts
            .level
            .progress_flag(hp2_potter_actors::level_state::ProgressFlagId(0xD2))
            .map_err(|e| PlayerError::Continuation(e.to_string()))?
    {
        return Err(PlayerError::Continuation(
            "after-slytherin completion request".into(),
        ));
    }
    Ok(())
}
