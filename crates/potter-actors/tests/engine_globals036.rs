#![allow(clippy::unwrap_used)]

use hp2_potter_actors::engine_globals::Globals;

#[test]
fn loader_byte_does_not_define_camera_neighbors() {
    let mut globals = Globals::new();
    globals.write(0x1777C, 0x7F1DC, 1, 0).unwrap();
    assert_eq!(globals.read(0x24D58, 0x7F1DC, 1).unwrap(), 0);
    assert!(globals.read(1, 0x7F1DC, 2).is_err());
    assert!(globals.read(2, 0x7F1DC, 4).is_err());
    assert_eq!(globals.bytes(0x7F1DC), [Some(0), None, None, None]);
    assert!(!globals.contains_key(&0x7F1DC));
}

#[test]
fn mixed_stores_preserve_neighbors_and_promote_only_complete_words() {
    let mut globals = Globals::new();
    globals.write(1, 0x1002, 2, 0xABCD).unwrap();
    globals.write(2, 0x1000, 1, 0x1122).unwrap();
    assert_eq!(
        globals.bytes(0x1000),
        [Some(0x22), None, Some(0xCD), Some(0xAB)]
    );
    globals.write(3, 0x1001, 1, 0x33).unwrap();
    assert_eq!(globals.get(&0x1000), Some(0xABCD3322));
    globals.write(4, 0x1002, 1, 0x77).unwrap();
    assert_eq!(globals.get(&0x1000), Some(0xAB773322));
    assert_eq!(globals.read(5, 0x1002, 2).unwrap(), 0xAB77);
    assert_eq!(globals.insert(0x1000, 0xFFFF0000), Some(0xAB773322));
    assert_eq!(globals.read(6, 0x1003, 1).unwrap(), 0xFF);
    assert_eq!(globals.remove(&0x1000), Some(0xFFFF0000));
    assert_eq!(globals.bytes(0x1000), [None; 4]);
}

#[test]
fn full_word_and_remove_discard_all_partial_residue() {
    let mut globals = Globals::new();
    globals.write(1, 0xFFFFFFFF, 1, 0xA5).unwrap();
    assert_eq!(globals.read(2, 0xFFFFFFFF, 1).unwrap(), 0xA5);
    assert_eq!(globals.insert(0xFFFFFFFC, 0x11223344), None);
    assert_eq!(globals.read(3, 0xFFFFFFFF, 1).unwrap(), 0x11);
    globals.remove(&0xFFFFFFFC);
    globals.write(4, 0xFFFFFFFD, 1, 0xA5).unwrap();
    assert_eq!(globals.remove(&0xFFFFFFFC), None);
    assert!(globals.read(5, 0xFFFFFFFD, 1).is_err());
}

#[test]
fn invalid_access_is_atomic_and_all_widths_require_known_bytes() {
    let mut globals: Globals = [(0x1000, 0x11223344)].into_iter().collect();
    let before = globals.clone();
    for (address, width) in [(0x1001, 2), (0x1002, 4), (0x1000, 3), (0x1000, 0)] {
        assert!(globals.write(1, address, width, 0).is_err());
        assert!(globals.read(2, address, width).is_err());
        assert_eq!(globals, before);
    }
    assert_eq!(globals.read(3, 0x1000, 2).unwrap(), 0x3344);
}
