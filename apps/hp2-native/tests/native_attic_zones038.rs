//! Source instruction audit through the actual courtyard owner, without a research WAD entry.
#![allow(clippy::unwrap_used, clippy::panic)]
#[test]
fn source_53088_pins_horizontal_mult_low_unsigned_distance_and_direct_group_start() {
    let Some(cue_path) = hp2_test_data::disc() else {
        return;
    };
    let cue = cue_path.as_path();
    let scene = hp2_native::player_preview::PlayerPreview::load_start(
        cue,
        hp2_native::player_preview::checkpoint::Start::Courtyard,
    )
    .unwrap();
    let hp2_native::player_preview::SceneWorld::Native(s) = scene.world;
    for (pc, expected) in [
        (0x52EF4, 0x00C60018),
        (0x52F14, 0x00A50018),
        (0x52F20, 0x00E38021),
        (0x52F48, 0x02002021),
        (0x52F58, 0x00021040),
        (0x5311C, 0xAE000020),
        (0x53134, 0xAE04000C),
        (0x53140, 0x0082102B),
        (0x53190, 0xAC820020),
        (0x53204, 0xAC22F7B8),
        (0x53318, 0xA423F7C6),
        (0x533D8, 0xAE020024),
        (0x53424, 0x0C014731),
        (0x53468, 0xAC820024),
    ] {
        let actual = u32::from_le_bytes(
            s.parts
                .world
                .exe
                .bytes_at(pc, 4)
                .unwrap()
                .try_into()
                .unwrap(),
        );
        assert_eq!(actual, expected, "source{pc:X}");
    }
}
