#![allow(clippy::unwrap_used)]

use hp2_potter_actors::startup_sound_request::Scratch;

#[test]
fn half_store_keeps_neighbor_unknown_and_then_merges_two_source_writes() {
    let mut scratch = Scratch::unknown();
    let mut stores = Vec::new();
    scratch
        .write_half(0x3DC5C, 0x0E, 0, |s| stores.push(s))
        .unwrap();
    assert_eq!(scratch.half(0x0E), Ok(0));
    assert!(scratch.half(0x0C).is_err());
    assert!(scratch.word(0x0C).is_err());
    scratch
        .write_half(0x52CA0, 0x0C, 38, |s| stores.push(s))
        .unwrap();
    assert_eq!(scratch.word(0x0C), Ok(38));
    scratch
        .write_half(0x3DC78, 0x0E, u16::MAX, |s| stores.push(s))
        .unwrap();
    assert_eq!(scratch.word(0x0C), Ok(0xFFFF_0026));
    assert!(scratch.word(0x14).is_err());
    assert_eq!(stores.len(), 3);
}

#[test]
fn invalid_store_has_no_observation_and_cannot_damage_adjacent_bytes() {
    let mut scratch = Scratch::unknown();
    scratch.write_word(1, 0x2C, 0xAABB_CCDD, |_| {}).unwrap();
    let before = scratch.clone();
    let mut stores = Vec::new();
    assert!(scratch.write_word(2, 0x2E, 0, |s| stores.push(s)).is_err());
    assert_eq!(scratch, before);
    assert!(scratch.write_half(2, 0x30, 0, |s| stores.push(s)).is_err());
    assert_eq!(scratch, before);
    assert!(stores.is_empty());
}

#[test]
fn loader_reset_writes_only_its_three_source_fields() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    use hp2_potter_actors::startup_sound_request::ADDRESS;
    let mut scratch = Scratch::unknown();
    scratch.write_word(1, 0x1C, 0x1122_3344, |_| {}).unwrap();
    let mut stores = Vec::new();
    scratch.reset_for_level(|s| stores.push(s)).unwrap();
    assert_eq!(scratch.word(0), Ok(0));
    assert_eq!(scratch.word(8), Ok(0));
    assert_eq!(scratch.half(0x0E), Ok(u16::MAX));
    assert_eq!(scratch.word(0x1C), Ok(0x1122_3344));
    for offset in [4, 0x0C, 0x10, 0x14, 0x18, 0x20, 0x24, 0x28, 0x2C] {
        assert!(scratch.word(offset).is_err(), "offset {offset:x}");
    }
    assert_eq!(
        stores
            .iter()
            .map(|s| (s.pc, s.address, s.width, s.value))
            .collect::<Vec<_>>(),
        vec![
            (0x10B3C, ADDRESS, 4, 0),
            (0x10B44, ADDRESS + 8, 4, 0),
            (0x10B4C, ADDRESS + 0x0E, 2, 0xFFFF)
        ]
    );
    let exe = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x10B3C_usize, 0xAC20_F7B8_u32),
        (0x10B44, 0xAC20_F7C0),
        (0x10B4C, 0xA422_F7C6),
    ] {
        assert_eq!(
            exe.get(pc - 0xF800..pc - 0xF800 + 4).unwrap(),
            word.to_le_bytes()
        );
    }
}
