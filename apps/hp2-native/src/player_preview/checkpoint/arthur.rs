//! Official English ordinary-pad route to after-arthur, recorded in task 083.
//! Replays gameplay inputs from after-card; production reads no evidence files.
use super::*;
const FRAMES: u32 = 1014;
const EDGES: &[(u32, u16)] = &[
    (6, 0x8000),
    (9, 0x0000),
    (309, 0x8000),
    (312, 0x0000),
    (352, 0x8000),
    (355, 0x0000),
    (567, 0x8000),
    (570, 0x0000),
    (610, 0x8000),
    (613, 0x0000),
    (653, 0x8000),
    (656, 0x0000),
    (696, 0x8000),
    (699, 0x0000),
    (739, 0x8000),
    (742, 0x0000),
    (782, 0x8000),
    (785, 0x0000),
    (825, 0x8000),
    (828, 0x0000),
    (868, 0x8000),
    (871, 0x0000),
    (911, 0x8000),
    (914, 0x0000),
    (954, 0x0040),
    (984, 0x0080),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterCard)?;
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
    if next != EDGES.len() || held != 0x0080 {
        return Err(PlayerError::Continuation(
            "after-arthur input boundary".into(),
        ));
    }
    validate(&scene)?;
    scene.native_start = Start::AfterArthur;
    scene.native_reset = Some(scene.native_checkpoint_bytes()?);
    eprintln!("hp2-native: after-arthur ready; R restores this start from memory");
    Ok(scene)
}

pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterArthur,
        27210,
        "T1L2M007.WAD",
        8,
        [1, 2, 7, 0],
    )
}
