//! Official English ordinary-pad route to after-dwarf-chase, recorded in task 083.
//! Replays gameplay inputs from after-lumos; production reads no evidence files.
use super::*;
const FRAMES: u64 = 7046;
const EDGES: &[(u64, u16)] = &[
    (4454, 0x4000),
    (4455, 0x0000),
    (4467, 0x0040),
    (4897, 0x00C0),
    (4909, 0x0040),
    (5827, 0x00C0),
    (5831, 0x0040),
    (5887, 0x00C0),
    (5895, 0x0040),
    (6337, 0x00C0),
    (6341, 0x0040),
    (6577, 0x00C0),
    (6585, 0x0040),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterLumos)?;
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
            "after-dwarf-chase input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterDwarfChase,
        300860,
        "T1L4M004.WAD",
        78,
        [1, 4, 4, 0],
    )?;
    let SceneWorld::Native(native) = &scene.world;
    let memory = native
        .parts
        .level
        .initial_memory()
        .ok_or_else(|| PlayerError::Continuation("after-dwarf-chase current owner".into()))?;
    if scene.world.engine.word(0x7E160)? != 5
        || memory
            .read_current_u8(0x844C1)
            .map_err(|e| PlayerError::Continuation(e.to_string()))?
            != 1
        || memory
            .read_current_u8(0x844C2)
            .map_err(|e| PlayerError::Continuation(e.to_string()))?
            != 1
        || memory
            .read_current_u16(0x844C4)
            .map_err(|e| PlayerError::Continuation(e.to_string()))?
            != 7
        || !native
            .parts
            .level
            .progress_flag(hp2_potter_actors::level_state::ProgressFlagId(0x57))
            .map_err(|e| PlayerError::Continuation(e.to_string()))?
    {
        return Err(PlayerError::Continuation(
            "after-dwarf-chase book request boundary".into(),
        ));
    }
    Ok(())
}
