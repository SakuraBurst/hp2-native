#![allow(
    clippy::indexing_slicing,
    clippy::reversed_empty_ranges,
    clippy::unwrap_used
)]

pub use hp2_potter_actors::*;

use startup_native_archive::Destination;
use startup_spsx_construction::{Construction, Input, Payload};

const BASE: u32 = 0x1000;

#[test]
fn fresh_construction_has_no_payload_effects_or_terminal_state() {
    let construction = Construction::new();
    assert!(construction.payload().is_none());
    assert!(construction.report().is_none());
    assert!(construction.stores().is_empty());
    assert!(construction.allocator_events().is_empty());
    assert!(construction.zone_events().is_empty());
    assert!(construction.mode1_stores().is_empty());
    assert!(construction.ordinary_events().is_empty());
    assert!(construction.rollback_outcome().is_none());
    assert!(!construction.reader().is_terminal());
    assert!(construction.reader().stores().is_empty());
    assert!(!construction.is_complete());
    assert!(!construction.is_terminal());

    let input = Input {
        chunk_len: 0x1234,
        copy_budget: 12345,
        io_budget: 67,
        ordinary_budget: 89,
    };
    assert_eq!(input.chunk_len, 0x1234);
    assert_eq!(input.copy_budget, 12345);
    assert_eq!(input.io_budget, 67);
    assert_eq!(input.ordinary_budget, 89);
}

#[test]
fn physical_payload_preserves_unknown_bytes_and_strict_read_bounds() {
    let mut payload = Payload::new(BASE, 16).unwrap();
    assert_eq!(payload.bytes(), &[None; 16]);
    assert_eq!(
        payload.read32(0x17EF4, BASE).unwrap_err().to_string(),
        "out of range: startup SPSX construction: unknown physical byte at 0x17ef4/0x1000"
    );
    assert!(payload.read32(0, BASE + 1).is_err());
    assert!(payload.read32(0, BASE + 14).is_err());
    assert_eq!(payload.read32(0, BASE - 4).unwrap(), None);
    assert_eq!(payload.read32(0, BASE + 16).unwrap(), None);

    for (offset, value) in [0x1Du8, 0, 0, 0].into_iter().enumerate() {
        assert!(
            payload
                .write_byte(0x10E28, BASE + offset as u32, value)
                .unwrap()
        );
    }
    assert_eq!(payload.read32(0x17EF4, BASE).unwrap(), Some(0x1D));
    assert_eq!(
        payload.bytes()[..4],
        [Some(0x1D), Some(0), Some(0), Some(0)]
    );
    assert!(payload.bytes()[4..].iter().all(Option::is_none));
    assert!(!payload.write_byte(0x10E28, BASE - 1, 0xFF).unwrap());
    assert!(!payload.write_byte(0x10E28, BASE + 16, 0xFF).unwrap());
}

#[test]
fn retired_descriptor_alias_is_rejected_without_hiding_adjacent_size_words() {
    let mut payload = Payload::new(BASE, 48).unwrap();
    for offset in 0..48u32 {
        assert!(
            payload
                .write_byte(0x10E80, BASE + offset, offset as u8)
                .unwrap()
        );
    }
    payload.retire(8..28).unwrap();
    assert_eq!(payload.retired_ranges().first(), Some(&(8..28)));
    assert_eq!(payload.retired_ranges().len(), 1);
    assert_eq!(
        payload.read32(0x17F00, BASE + 4).unwrap(),
        Some(0x0706_0504)
    );
    assert_eq!(
        payload.read32(0x17FDC, BASE + 28).unwrap(),
        Some(0x1F1E_1D1C)
    );
    let error = payload.read32(0x52ABC, BASE + 8).unwrap_err();
    assert!(error.to_string().contains("retired descriptor"), "{error}");
    assert!(payload.read32(0x52ABC, BASE + 24).is_err());
    assert_eq!(payload.bytes()[8], Some(8));
    assert!(payload.write_byte(0x10E80, BASE + 8, 0xAA).is_err());
    assert_eq!(payload.bytes()[8], Some(8));
}

#[test]
fn invalid_allocations_and_retired_ranges_do_not_invent_storage() {
    for (base, bytes) in [(0, 4), (BASE + 1, 4), (BASE, 0), (u32::MAX - 3, 4)] {
        assert!(Payload::new(base, bytes).is_err(), "{base:#x}/{bytes:#x}");
    }
    let mut payload = Payload::new(BASE, 16).unwrap();
    for range in [0..0, 4..4, 8..4, 12..20] {
        assert!(payload.retire(range.clone()).is_err(), "{range:?}");
    }
    payload.retire(4..8).unwrap();
    assert!(payload.retire(8..12).is_ok());
    assert!(payload.retire(6..10).is_err());
    assert_eq!(payload.retired_ranges().first(), Some(&(4..8)));
    assert_eq!(payload.retired_ranges().get(1), Some(&(8..12)));
    assert_eq!(payload.retired_ranges().len(), 2);
}

#[test]
fn odd_byte_allocation_keeps_last_byte_without_exposing_a_truncated_word() {
    let mut payload = Payload::new(BASE, 5).unwrap();
    for offset in 0..5 {
        assert!(
            payload
                .write_byte(0x10E80, BASE + offset, offset as u8)
                .unwrap()
        );
    }
    assert_eq!(payload.bytes().len(), 5);
    assert_eq!(payload.read32(0x17EF4, BASE).unwrap(), Some(0x0302_0100));
    assert_eq!(payload.bytes()[4], Some(4));
    assert!(payload.read32(0x17F00, BASE + 4).is_err());
    assert!(!payload.write_byte(0x10E80, BASE + 5, 99).unwrap());
}
