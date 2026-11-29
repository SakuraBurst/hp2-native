//! Official English ordinary-pad route to after-willow, recorded in task 083.
//! Replays gameplay inputs from after-car; production reads no evidence files.
use super::*;
const FRAMES: u64 = 6014;
const EDGES: &[(u64, u16)] = &[
    (1350, 0x4800),
    (1362, 0x0810),
    (1392, 0x0800),
    (1400, 0x4800),
    (1412, 0x08C0),
    (1442, 0x0800),
    (1450, 0x4800),
    (1462, 0x0810),
    (1492, 0x0800),
    (1500, 0x4800),
    (1512, 0x0860),
    (1542, 0x0800),
    (1550, 0x4800),
    (1562, 0x0830),
    (1592, 0x0800),
    (1600, 0x4800),
    (1612, 0x0800),
    (1650, 0x4800),
    (1662, 0x0820),
    (1700, 0x4800),
    (1712, 0x0880),
    (1742, 0x0800),
    (1750, 0x4800),
    (1762, 0x0820),
    (1800, 0x4800),
    (1812, 0x0880),
    (1850, 0x4800),
    (1862, 0x0800),
    (1900, 0x4800),
    (1912, 0x0880),
    (1942, 0x0800),
    (1950, 0x4800),
    (1962, 0x0820),
    (1992, 0x0800),
    (2000, 0x4800),
    (2012, 0x0880),
    (2042, 0x0800),
    (2050, 0x4800),
    (2062, 0x0820),
    (2092, 0x0800),
    (2100, 0x4800),
    (2112, 0x0800),
    (2150, 0x4800),
    (2162, 0x0890),
    (2192, 0x0800),
    (2200, 0x4800),
    (2212, 0x0860),
    (2242, 0x0800),
    (2250, 0x4800),
    (2262, 0x0890),
    (2292, 0x0800),
    (2300, 0x4800),
    (2312, 0x0860),
    (2342, 0x0800),
    (2350, 0x4800),
    (2362, 0x0830),
    (2392, 0x0800),
    (2400, 0x4800),
    (2412, 0x0820),
    (2450, 0x4800),
    (2462, 0x0860),
    (2492, 0x0800),
    (2500, 0x4800),
    (2512, 0x0890),
    (2542, 0x0800),
    (2550, 0x4800),
    (2562, 0x0800),
    (2600, 0x4800),
    (2612, 0x0820),
    (2650, 0x4800),
    (2662, 0x0800),
    (2700, 0x4800),
    (2712, 0x0880),
    (2742, 0x0800),
    (2750, 0x4800),
    (2762, 0x0800),
    (2800, 0x4800),
    (2812, 0x0880),
    (2842, 0x0800),
    (2850, 0x4800),
    (2862, 0x0800),
    (2900, 0x4800),
    (2912, 0x0820),
    (2950, 0x4800),
    (2962, 0x0800),
    (3000, 0x4800),
    (3012, 0x0880),
    (3042, 0x0800),
    (3050, 0x4800),
    (3062, 0x0800),
    (3100, 0x4800),
    (3112, 0x0820),
    (3142, 0x0800),
    (3150, 0x4800),
    (3162, 0x0830),
    (3192, 0x0800),
    (3200, 0x4800),
    (3212, 0x0820),
    (3250, 0x4800),
    (3262, 0x0830),
    (3292, 0x0800),
    (3300, 0x4800),
    (3312, 0x0800),
    (3350, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let mut scene = PlayerPreview::load_start(cue, Start::AfterCar)?;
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
            "after-willow input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterWillow,
        83329,
        "T1L1M007.WAD",
        19,
        [1, 1, 7, 0],
    )?;
    let SceneWorld::Native(native) = &scene.world;
    let memory = native
        .parts
        .level
        .initial_memory()
        .ok_or_else(|| PlayerError::Continuation("after-willow current owner".into()))?;
    if [
        u32::from(
            memory
                .read_current_u8(0x844C1)
                .map_err(|e| PlayerError::Continuation(e.to_string()))?,
        ),
        u32::from(
            memory
                .read_current_u8(0x844C2)
                .map_err(|e| PlayerError::Continuation(e.to_string()))?,
        ),
        u32::from(
            memory
                .read_current_u16(0x844C4)
                .map_err(|e| PlayerError::Continuation(e.to_string()))?,
        ),
        u32::from(
            memory
                .read_current_u8(0x844C3)
                .map_err(|e| PlayerError::Continuation(e.to_string()))?,
        ),
    ] != [1, 4, 1, 0]
        || scene.world.engine.word(0x7E160)? != 5
    {
        return Err(PlayerError::Continuation(
            "after-willow missing Hogwarts request".into(),
        ));
    }
    Ok(())
}
