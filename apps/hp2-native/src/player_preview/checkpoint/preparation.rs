//! Official English ordinary-pad route, transferred by control phases in task 083.
//! These are user inputs, not outputs or game-state assignments. The native VM decides all
//! movement, retries, success, rewards, reloads and dialogue completion.
use super::*;
const FRAMES: u32 = 12139;
const EDGES: &[(u32, u16)] = &[
    (0, 0x4000),
    (3, 0x0000),
    (75, 0x4000),
    (78, 0x0000),
    (150, 0x4000),
    (153, 0x0000),
    (225, 0x4000),
    (228, 0x0000),
    (300, 0x4000),
    (303, 0x0000),
    (375, 0x4000),
    (378, 0x0000),
    (450, 0x4000),
    (453, 0x0000),
    (525, 0x4000),
    (528, 0x0000),
    (600, 0x4000),
    (603, 0x0000),
    (675, 0x4000),
    (678, 0x0000),
    (750, 0x4000),
    (753, 0x0000),
    (825, 0x4000),
    (828, 0x0000),
    (900, 0x4000),
    (903, 0x0000),
    (975, 0x4000),
    (978, 0x0000),
    (1050, 0x4000),
    (1053, 0x0000),
    (1125, 0x4000),
    (1128, 0x0000),
    (1200, 0x4000),
    (1203, 0x0000),
    (1275, 0x4000),
    (1278, 0x0000),
    (1350, 0x4000),
    (1353, 0x0000),
    (1406, 0x0010),
    (1428, 0x0000),
    (1443, 0x0020),
    (1459, 0x0000),
    (1469, 0x0010),
    (1489, 0x0000),
    (1769, 0x0080),
    (1781, 0x0010),
    (1786, 0x0000),
    (1806, 0x4000),
    (1807, 0x0000),
    (3172, 0x0010),
    (3189, 0x0000),
    (3191, 0x0040),
    (3198, 0x0080),
    (3202, 0x0000),
    (3472, 0x0020),
    (3483, 0x0010),
    (3489, 0x0020),
    (3494, 0x0010),
    (3559, 0x0000),
    (3772, 0x0020),
    (3796, 0x0010),
    (3806, 0x0000),
    (4072, 0x0080),
    (4077, 0x0000),
    (4222, 0x0020),
    (4251, 0x0010),
    (4257, 0x0020),
    (4426, 0x0000),
    (8631, 0x0020),
    (8666, 0x0080),
    (8683, 0x0020),
    (8703, 0x0080),
    (8757, 0x0020),
    (8777, 0x0080),
    (8794, 0x0020),
    (8820, 0x0080),
    (8826, 0x0020),
    (8861, 0x0000),
    (8901, 0x0080),
    (8941, 0x0000),
    (8958, 0x0020),
    (8978, 0x0000),
    (8986, 0x0080),
    (9026, 0x0000),
    (9046, 0x0020),
    (9063, 0x0000),
    (9074, 0x0020),
    (9114, 0x0000),
    (9131, 0x0080),
    (9151, 0x0000),
    (9189, 0x0020),
    (9209, 0x0000),
    (9227, 0x0080),
    (9267, 0x0000),
    (9284, 0x0080),
    (9304, 0x0000),
    (9342, 0x0020),
    (9362, 0x0080),
    (9379, 0x0000),
    (9420, 0x0020),
    (9437, 0x0080),
    (9457, 0x0000),
    (9495, 0x0020),
    (9532, 0x0000),
    (9580, 0x0020),
    (9600, 0x0080),
    (9638, 0x0020),
    (9675, 0x0000),
    (9676, 0x0080),
    (9716, 0x0020),
    (9753, 0x0080),
    (9791, 0x0000),
    (9828, 0x0080),
    (9859, 0x0020),
    (9944, 0x0000),
    (9961, 0x0080),
    (9982, 0x0020),
    (10019, 0x0080),
    (10047, 0x0020),
    (10067, 0x0080),
    (10084, 0x0020),
    (10105, 0x0080),
    (10122, 0x0020),
    (10142, 0x0000),
    (10160, 0x0020),
    (10180, 0x0080),
    (10218, 0x0000),
    (10235, 0x0020),
    (10255, 0x0000),
    (10260, 0x0080),
    (10261, 0x0000),
];
pub(super) fn run(cue: &Path) -> Result<PlayerPreview, PlayerError> {
    eprintln!(
        "hp2-native: preparing after-attic checkpoint once: 0/{FRAMES} native frames (no rendering)"
    );
    let mut scene = cache::load(cue, Start::Courtyard)?;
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
        let pad = Pad {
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
        };
        scene.step_plain(pad, 2)?;
        if (frame + 1) % 1000 == 0 {
            eprintln!("hp2-native: preparing after-attic: {}/{FRAMES}", frame + 1);
        }
    }
    if held != 0 || next != EDGES.len() {
        return Err(PlayerError::Continuation(
            "checkpoint preparation input boundary".into(),
        ));
    }
    validate(&scene)?;
    Ok(scene)
}
pub(super) fn validate(scene: &PlayerPreview) -> Result<(), PlayerError> {
    validate_boundary(
        scene,
        Start::AfterAttic,
        17816,
        "T1L2M001.WAD",
        7,
        [1, 2, 1, 0],
    )?;
    let SceneWorld::Native(native) = &scene.world;
    let player = scene
        .world
        .actor_of(scene.world.player)
        .ok_or_else(|| PlayerError::Continuation("checkpoint player missing".into()))?;
    if native.reload_count() != 7
        || scene.level.world.name != "T1L2M001.WAD"
        || !scene.world.global(12)?.is_zero()
        || !scene.world.global(39)?.is_zero()
        || scene
            .world
            .local(player, 12)?
            .int("checkpoint control mode")?
            != 0x1000
    {
        return Err(PlayerError::Continuation(
            "checkpoint has not reached the post-attic native control boundary".into(),
        ));
    }
    native.parts.validate_checkpoint()?;
    Ok(())
}
