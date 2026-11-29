//! Task 038 TPSX animation type 8 (`23D5C`/`23FDC`) on a byte-exact synthetic owner.
use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_tpsx_animation::{
    COUNT_ADDRESS, INIT_FLAG_ADDRESS, Owner, TABLE_ADDRESS, TEXTURES_ADDRESS, frame_23fdc,
    init_23d5c,
};

#[derive(Default)]
struct Memory {
    bytes: BTreeMap<u32, u8>,
    stores: Vec<(u32, u32, u8, u32)>,
}

impl Memory {
    fn put(&mut self, address: u32, width: u8, value: u32) {
        for k in 0..u32::from(width) {
            self.bytes.insert(address + k, (value >> (8 * k)) as u8);
        }
    }
    fn get(&self, address: u32, width: u8) -> u32 {
        (0..u32::from(width)).fold(0, |v, k| {
            v | (u32::from(self.bytes[&(address + k)]) << (8 * k))
        })
    }
}

impl Owner for Memory {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        (0..u32::from(width))
            .map(|k| self.bytes.get(&(address + k)).copied())
            .collect::<Option<Vec<_>>>()
            .map(|b| b.iter().rev().fold(0, |v, x| (v << 8) | u32::from(*x)))
            .ok_or_else(|| ActorError::Range(format!("unknown byte {address:#x} at {pc:#x}")))
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.put(address, width, value);
        self.stores.push((pc, address, width, value));
        Ok(())
    }
}

const ENTRY: u32 = 0x1000;
const RECORDS: u32 = 0x2000;

fn scroll067(kind: u8, phase: u8) -> Memory {
    let mut m = Memory::default();
    for (k, byte) in [2, 0, kind, 1, 16, 3, phase, 250].into_iter().enumerate() {
        m.put(ENTRY + k as u32, 1, u32::from(byte));
    }
    m.put(COUNT_ADDRESS, 4, 1);
    m.put(TABLE_ADDRESS, 4, ENTRY);
    m.put(INIT_FLAG_ADDRESS, 4, 1);
    m.put(TEXTURES_ADDRESS, 4, RECORDS);
    for k in 0..48 {
        m.put(RECORDS + k, 1, k);
    }
    m
}

#[test]
fn scroll067_v_bytes_wrap_and_type1_reloads_after_signed_underflow() {
    let mut m = scroll067(1, 1);
    init_23d5c(&mut m).unwrap();
    assert_eq!(m.get(ENTRY + 6, 1), 1);
    m.stores.clear();
    frame_23fdc(&mut m).unwrap();
    assert_eq!(m.get(ENTRY + 6, 1), 16);
    for index in 2..=3 {
        for (offset, expected) in [(1, 11), (5, 11), (9, 251), (11, 251)] {
            assert_eq!(m.get(RECORDS + index * 12 + offset, 1), expected);
        }
        for offset in [0, 2, 3, 4, 6, 7, 8, 10] {
            assert_eq!(m.get(RECORDS + index * 12 + offset, 1), index * 12 + offset);
        }
    }
    assert_eq!(
        m.stores.iter().map(|s| s.0).collect::<Vec<_>>(),
        [
            0x24440, 0x24448, 0x24454, 0x24458, 0x24440, 0x24448, 0x24454, 0x24458, 0x24484,
            0x2449C
        ]
    );
}

#[test]
fn scroll067_signed_phase_and_type2_threshold_match_source() {
    let mut m = scroll067(2, 0xFE);
    frame_23fdc(&mut m).unwrap();
    assert_eq!(m.get(RECORDS + 24 + 9, 1), 248);
    assert_eq!(m.get(RECORDS + 24 + 1, 1), 8);
    assert_eq!(m.get(ENTRY + 6, 1), 1);
    let mut m = scroll067(2, 15);
    frame_23fdc(&mut m).unwrap();
    assert_eq!(m.get(ENTRY + 6, 1), 2);
}

#[test]
fn scroll067_missing_phase_is_a_typed_error_before_writes() {
    let mut m = scroll067(1, 0);
    m.bytes.remove(&(ENTRY + 6));
    assert!(matches!(frame_23fdc(&mut m), Err(ActorError::Range(_))));
    assert!(m.stores.is_empty());
}

/// The actual attic entry bytes (one type-8 entry, nine words) and four source records.
fn attic() -> Memory {
    let mut m = Memory::default();
    let entry = [
        0x0108_0155u32,
        0x0000_0404,
        0,
        0,
        0,
        0xFF,
        0,
        0x0637_0637,
        0x063B_0639,
    ];
    for (k, w) in entry.iter().enumerate() {
        m.put(ENTRY + 4 * k as u32, 4, *w);
    }
    m.put(COUNT_ADDRESS, 4, 1);
    m.put(TABLE_ADDRESS, 4, ENTRY);
    m.put(INIT_FLAG_ADDRESS, 4, 1);
    m.put(TEXTURES_ADDRESS, 4, RECORDS);
    for (index, base) in [
        (0x155u32, 0x10u32),
        (0x156, 0x20),
        (0x637, 0x30),
        (0x639, 0x40),
        (0x63B, 0x50),
    ] {
        for k in 0..12 {
            m.put(RECORDS + 12 * index + k, 1, base + k);
        }
    }
    m
}

#[test]
fn init_saves_the_base_record_and_clears_the_request() {
    let mut m = attic();
    init_23d5c(&mut m).unwrap();
    assert_eq!(m.get(ENTRY + 0x18, 4), ENTRY + 0x1C);
    // list[0] = h6 of record 0x155; saved h2/hA/h8/h4/h0 at +A/+C/+E/+10/+12.
    assert_eq!(m.get(ENTRY + 0x1C, 2), 0x1716);
    for (target, offset) in [(0x0A, 2), (0x0C, 0x0A), (0x0E, 8), (0x10, 4), (0x12, 0)] {
        assert_eq!(
            m.get(ENTRY + target, 2),
            m.get(RECORDS + 12 * 0x155 + offset, 2)
        );
    }
    assert_eq!(m.get(INIT_FLAG_ADDRESS, 4), 0);
    assert_eq!(m.stores.last().map(|s| s.0), Some(0x23FD0));
    // A cleared request skips the copy but still walks and clears.
    let mut m = attic();
    m.put(INIT_FLAG_ADDRESS, 4, 0);
    init_23d5c(&mut m).unwrap();
    assert_eq!(m.stores, [(0x23FD0, INIT_FLAG_ADDRESS, 4, 0)]);
}

#[test]
fn looping_sequence_copies_the_selected_record_into_both_targets_after_each_delay() {
    let mut m = attic();
    init_23d5c(&mut m).unwrap();
    let base = (0..12)
        .map(|k| m.get(RECORDS + 12 * 0x155 + k, 1))
        .collect::<Vec<_>>();
    let mut frames = Vec::new();
    for _ in 0..25 {
        frame_23fdc(&mut m).unwrap();
        frames.push((m.get(ENTRY + 6, 1), m.get(ENTRY + 7, 1)));
        let first = (0..12)
            .map(|k| m.get(RECORDS + 12 * 0x155 + k, 1))
            .collect::<Vec<_>>();
        let second = (0..12)
            .map(|k| m.get(RECORDS + 12 * 0x156 + k, 1))
            .collect::<Vec<_>>();
        assert_eq!(first, second);
        let frame = m.get(ENTRY + 6, 1);
        let expected = match frame {
            0 => base.clone(),
            f => {
                let selected = m.get(ENTRY + 0x1C + 2 * f, 2);
                (0..12)
                    .map(|k| m.get(RECORDS + 12 * selected + k, 1))
                    .collect()
            }
        };
        assert_eq!(first, expected, "frame {frame}");
    }
    assert_eq!(
        &frames[..6],
        [(1, 4), (1, 3), (1, 2), (1, 1), (1, 0), (2, 4)]
    );
    assert_eq!(frames[15], (0, 4));
}

#[test]
fn other_types_are_typed_boundaries_without_stores() {
    let mut m = attic();
    m.put(ENTRY + 2, 1, 7);
    assert!(matches!(
        init_23d5c(&mut m),
        Err(ActorError::Unsupported { .. })
    ));
    assert!(m.stores.is_empty());
    assert!(matches!(
        frame_23fdc(&mut m),
        Err(ActorError::Unsupported { .. })
    ));
}
