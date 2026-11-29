//! Official English ordinary-pad route to after-duel, recorded in task 083.
//! Replays gameplay inputs from after-garden; production reads no evidence files.
use super::*;
const FRAMES: u32 = 9175;
// All pad edges of the accepted task049 duel schedule, in source order.
const EDGES: &[(u32, u16)] = &[
    (600, 0x8000),
    (603, 0x0000),
    (753, 0x8000),
    (756, 0x0000),
    (908, 0x8000),
    (911, 0x0000),
    (1061, 0x8000),
    (1064, 0x0000),
    (1364, 0x4000),
    (1394, 0x0000),
    (1484, 0x4000),
    (1514, 0x0000),
    (1604, 0x4000),
    (1634, 0x0000),
    (1724, 0x4000),
    (1754, 0x0000),
    (1844, 0x4000),
    (1874, 0x0000),
    (1964, 0x4000),
    (1994, 0x0000),
    (2294, 0x4000),
    (2384, 0x0000),
    (2804, 0x8000),
    (2807, 0x0000),
    (2957, 0x8000),
    (2960, 0x0000),
    (3110, 0x8000),
    (3113, 0x0000),
    (3263, 0x8000),
    (3266, 0x0000),
    (3416, 0x8000),
    (3419, 0x0000),
    (3569, 0x4000),
    (3571, 0x0000),
    (3752, 0x8000),
    (3755, 0x0000),
    (3905, 0x8000),
    (3908, 0x0000),
    (4058, 0x8000),
    (4061, 0x0000),
    (4211, 0x8000),
    (4214, 0x0000),
    (4364, 0x0020),
    (4404, 0x0010),
    (4434, 0x0000),
    (5014, 0x0090),
    (5046, 0x0000),
    (5048, 0x2000),
    (5093, 0x0000),
    (5128, 0x4080),
    (5186, 0x4020),
    (5221, 0x0020),
    (5222, 0x4020),
    (5284, 0x0020),
    (5285, 0x4020),
    (5347, 0x0020),
    (5348, 0x4020),
    (5442, 0x0020),
    (5443, 0x4020),
    (5507, 0x0020),
    (5508, 0x4020),
    (5526, 0x0000),
    (5706, 0x0080),
    (5709, 0x0000),
    (5711, 0x4000),
    (5714, 0x0000),
    (5894, 0x4080),
    (5933, 0x4020),
    (5957, 0x0020),
    (5958, 0x4020),
    (6020, 0x0020),
    (6021, 0x4020),
    (6028, 0x4080),
    (6093, 0x0080),
    (6094, 0x4080),
    (6114, 0x4020),
    (6156, 0x0020),
    (6157, 0x4020),
    (6205, 0x4080),
    (6219, 0x0080),
    (6220, 0x4080),
    (6282, 0x0080),
    (6283, 0x4080),
    (6296, 0x4020),
    (6345, 0x0020),
    (6346, 0x4020),
    (6382, 0x4080),
    (6408, 0x0080),
    (6409, 0x4080),
    (6470, 0x4020),
    (6505, 0x0020),
    (6506, 0x4020),
    (6565, 0x4080),
    (6616, 0x0080),
    (6617, 0x4080),
    (6650, 0x4020),
    (6679, 0x0020),
    (6680, 0x4020),
    (6743, 0x4080),
    (6785, 0x0080),
    (6786, 0x4080),
    (6836, 0x4020),
    (6848, 0x0020),
    (6849, 0x4020),
    (6917, 0x4080),
    (6948, 0x0080),
    (6949, 0x4080),
    (7011, 0x0080),
    (7012, 0x4080),
    (7016, 0x4020),
    (7101, 0x4080),
    (7121, 0x0080),
    (7122, 0x4080),
    (7184, 0x0080),
    (7185, 0x4080),
    (7194, 0x4020),
    (7606, 0x0020),
    (7607, 0x4020),
    (7618, 0x4080),
    (7669, 0x0080),
    (7670, 0x4080),
    (7703, 0x4020),
    (7732, 0x0020),
    (7733, 0x4020),
    (7795, 0x0020),
    (7796, 0x4020),
    (7801, 0x4080),
    (7888, 0x4020),
    (7909, 0x0020),
    (7910, 0x4020),
    (7972, 0x4080),
    (8007, 0x0080),
    (8008, 0x4080),
    (8070, 0x0080),
    (8071, 0x4020),
    (8102, 0x0020),
    (8103, 0x4020),
    (8222, 0x2020),
    (8223, 0x4020),
    (8238, 0x0000),
    (8811, 0x8000),
    (8812, 0x0000),
    (8962, 0x8000),
    (8965, 0x0000),
    (9115, 0x0040),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    let started = std::time::Instant::now();
    let mut scene = PlayerPreview::load_start(cue, Start::AfterGarden)?;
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
            "after-duel input boundary".into(),
        ));
    }
    validate(&scene)?;
    scene.native_start = Start::AfterDuel;
    scene.native_reset = Some(scene.native_checkpoint_bytes()?);
    eprintln!(
        "hp2-native: after-duel ready in {:.3}s; R restores this start from memory",
        started.elapsed().as_secs_f64()
    );
    Ok(scene)
}

pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterDuel,
        46148,
        "T1L2M008.WAD",
        12,
        [1, 2, 8, 0],
    )
}
