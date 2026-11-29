//! Official English ordinary-pad route to after-barrels, recorded in task 083.
//! Replays gameplay inputs from after-attic; production reads no evidence files.
use super::*;
const FRAMES: u32 = 4476;
const EDGES: &[(u32, u16)] = &[
    (0, 0x0010),
    (30, 0x0000),
    (1500, 0x0060),
    (1509, 0x0020),
    (1525, 0x0030),
    (1544, 0x0010),
    (1571, 0x0090),
    (1573, 0x0010),
    (1586, 0x0090),
    (1604, 0x0010),
    (1609, 0x0090),
    (1610, 0x0010),
    (1612, 0x0090),
    (1661, 0x0010),
    (1683, 0x0090),
    (1686, 0x0010),
    (1690, 0x0090),
    (1693, 0x0010),
    (1695, 0x0090),
    (1697, 0x0010),
    (1699, 0x0030),
    (1746, 0x0010),
    (1748, 0x0030),
    (1750, 0x8030),
    (1751, 0x0030),
    (1752, 0x0010),
    (1808, 0x0000),
    (1898, 0x0040),
    (1922, 0x0060),
    (1941, 0x0020),
    (1961, 0x0030),
    (1998, 0x0010),
    (2019, 0x0030),
    (2025, 0x0020),
    (2029, 0x0000),
    (2250, 0x8000),
    (2252, 0x0000),
    (2291, 0x8000),
    (2292, 0x0000),
    (2474, 0x4000),
    (2491, 0x0000),
    (2541, 0x0010),
    (2576, 0x0000),
    (2774, 0x4000),
    (2874, 0x0000),
    (2974, 0x4000),
    (2977, 0x0000),
    (3054, 0x0010),
    (3094, 0x0000),
    (3174, 0x4000),
    (3177, 0x0000),
    (3274, 0x0020),
    (3289, 0x0000),
    (3291, 0x0080),
    (3298, 0x0040),
    (3301, 0x0000),
    (3307, 0x0040),
    (3316, 0x0080),
    (3337, 0x0000),
    (3424, 0x4000),
    (3484, 0x0000),
    (3489, 0x0010),
    (3501, 0x0020),
    (3503, 0x0040),
    (3510, 0x0080),
    (3511, 0x0000),
    (3530, 0x0040),
    (3541, 0x0020),
    (3544, 0x0000),
    (3545, 0x0020),
    (3546, 0x0000),
    (3548, 0x0020),
    (3549, 0x0000),
    (3553, 0x0020),
    (3554, 0x0000),
    (3574, 0x4000),
    (3634, 0x0000),
    (3638, 0x0040),
    (3748, 0x0080),
    (3757, 0x0000),
    (3759, 0x0080),
    (3763, 0x0020),
    (3777, 0x0010),
    (3792, 0x0020),
    (3796, 0x0000),
    (3798, 0x0020),
    (3799, 0x0000),
    (3801, 0x0020),
    (3802, 0x0000),
    (3811, 0x0020),
    (3812, 0x0000),
    (3876, 0x4000),
    (3936, 0x0000),
    (3940, 0x0010),
    (3950, 0x0000),
    (3952, 0x0040),
    (3959, 0x0020),
    (3963, 0x0000),
    (3981, 0x0020),
    (4010, 0x0010),
    (4033, 0x0020),
    (4037, 0x0010),
    (4041, 0x0020),
    (4046, 0x4000),
    (4086, 0x0000),
    (4091, 0x0010),
    (4099, 0x0020),
    (4104, 0x0000),
    (4106, 0x0040),
    (4109, 0x0080),
    (4116, 0x0000),
    (4120, 0x0020),
    (4126, 0x0010),
    (4132, 0x0040),
    (4154, 0x0020),
    (4167, 0x0000),
    (4236, 0x8000),
    (4239, 0x0000),
    (4286, 0x0020),
    (4316, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_after_attic(cue)?;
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
                axes: None,
                start: false,
                select: false,
                r1: false,
                circle: false,
                triangle: false,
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
    if next != EDGES.len() || held != 0x0000 {
        return Err(PlayerError::Continuation(
            "after-barrels input boundary".into(),
        ));
    }
    validate(&scene)?;
    scene.native_start = Start::AfterBarrels;
    scene.native_reset = Some(scene.native_checkpoint_bytes()?);
    eprintln!("hp2-native: after-barrels ready; R restores this start from memory");
    Ok(scene)
}

pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterBarrels,
        22292,
        "T1L2M001.WAD",
        7,
        [1, 2, 1, 0],
    )?;
    // The original central-barrel success bit (source ASL, current 84720 bit 7).
    let SceneWorld::Native(native) = &scene.world;
    let memory = native
        .parts
        .level
        .initial_memory()
        .ok_or_else(|| PlayerError::Continuation("after-barrels current owner".into()))?;
    if memory
        .read_current_u8(0x84720)
        .map_err(|e| PlayerError::Continuation(e.to_string()))?
        & 0x80
        == 0
    {
        return Err(PlayerError::Continuation(
            "after-barrels lesson not completed".into(),
        ));
    }
    Ok(())
}
