//! Official English ordinary-pad route to after-gloves, recorded in task 083.
//! Replays gameplay inputs from after-arthur; production reads no evidence files.
use super::*;
const FRAMES: u32 = 2819;
const EDGES: &[(u32, u16)] = &[
    (0, 0x0020),
    (7, 0x0060),
    (12, 0x0020),
    (27, 0x0030),
    (40, 0x0010),
    (400, 0x4000),
    (460, 0x4010),
    (680, 0x5000),
    (683, 0x0000),
    (865, 0x4000),
    (925, 0x4010),
    (1145, 0x5000),
    (1148, 0x0000),
    (1327, 0x0020),
    (1334, 0x0000),
    (1344, 0x4000),
    (1464, 0x4010),
    (1684, 0x5000),
    (1687, 0x0000),
    (2287, 0x8000),
    (2290, 0x0000),
    (2350, 0x8000),
    (2353, 0x0000),
    (2413, 0x8000),
    (2416, 0x0000),
    (2616, 0x0040),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let started = std::time::Instant::now();
    let mut scene = PlayerPreview::load_start(cue, Start::AfterArthur)?;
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
    if next != EDGES.len() || held != 0x0040 {
        return Err(PlayerError::Continuation(
            "after-gloves input boundary".into(),
        ));
    }
    validate(&scene)?;
    scene.native_start = Start::AfterGloves;
    scene.native_reset = Some(scene.native_checkpoint_bytes()?);
    eprintln!(
        "hp2-native: after-gloves ready in {:.3}s; R restores this start from memory",
        started.elapsed().as_secs_f64()
    );
    Ok(scene)
}

pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterGloves,
        30029,
        "T1L2M007.WAD",
        8,
        [1, 2, 7, 0],
    )
}
