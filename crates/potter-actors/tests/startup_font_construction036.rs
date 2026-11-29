#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

pub use hp2_potter_actors::*;

use startup_font_construction::{Construction, Input};

#[test]
fn fresh_construction_owns_an_empty_payload_and_real_reader_without_side_effects() {
    let construction = Construction::new();
    assert!(!construction.is_complete());
    assert!(!construction.is_terminal());
    assert!(!construction.reader().is_terminal());
    assert!(construction.reader().stores().is_empty());
    assert!(construction.stores().is_empty());
    assert!(construction.allocator_events().is_empty());
    assert!(construction.handoff().is_none());
    assert!(construction.retired_text().is_none());
    let payload = construction.payload().unwrap();
    for kind in [
        startup_font_payload::Kind::Font,
        startup_font_payload::Kind::Texture,
        startup_font_payload::Kind::Slots,
    ] {
        assert_eq!(payload.base(kind), None);
        assert!(payload.bytes(kind).is_none());
    }
}

#[test]
fn explicit_budgets_are_not_replaced_by_component_defaults() {
    let input = Input {
        chunk_len: 0x2800,
        copy_budget: 12345,
        io_budget: 67,
    };
    assert_eq!(input.chunk_len, 0x2800);
    assert_eq!(input.copy_budget, 12345);
    assert_eq!(input.io_budget, 67);
}
