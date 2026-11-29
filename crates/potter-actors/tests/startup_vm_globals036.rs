#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use hp2_potter_actors::{
    actor::Block,
    initial_loader_globals::{reset_vm_globals_43c24, write_vm_language_after_constructors},
};

#[test]
fn reset_writes_every_word_in_source_order_and_retains_no_poison() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut block = Block::unknown(0x400, "VM globals");
    block.set_u32(0x9c, 0x12345678).unwrap();
    let mut stores = Vec::new();
    reset_vm_globals_43c24(&mut block, |s| stores.push(s)).unwrap();
    assert_eq!(stores.len(), 256);
    for (i, s) in stores.iter().enumerate() {
        assert_eq!(
            (s.pc, s.address, s.width, s.value),
            (0x43c30, 0x7f7ec + (i as u32) * 4, 4, 0)
        );
        assert_eq!(block.u32((i as u32) * 4).unwrap(), 0);
    }
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x3c14c, 0x0c010f09),
        (0x43c30, 0xac600000),
        (0x43c38, 0x2c820100),
        (0x43c40, 0x24630004),
        (0x3c170, 0xac22fa70),
        (0x3c178, 0x10620008),
        (0x3c17c, 0x24022000),
        (0x3c18c, 0x24025000),
        (0x3c1a0, 0xac22fbe8),
    ] {
        let offset = pc - 0xf800;
        assert_eq!(
            u32::from_le_bytes(source[offset..offset + 4].try_into().unwrap()),
            word,
            "{pc:x}"
        );
    }
}

#[test]
fn truncated_reset_reports_only_completed_word_stores() {
    let mut block = Block::unknown(6, "short globals");
    let mut stores = Vec::new();
    assert!(reset_vm_globals_43c24(&mut block, |s| stores.push(s)).is_err());
    assert_eq!(stores.len(), 1);
    assert_eq!(block.u32(0).unwrap(), 0);
    assert!(block.u16(4).is_err());
}

#[test]
fn postconstructor_language_branches_preserve_unknown_selector_tail() {
    for (language, last) in [
        (0, 0xd000),
        (1, 0x2000),
        (2, 0x5000),
        (3, 0xabcdef01),
        (u32::MAX, 0xabcdef01),
    ] {
        let mut block = Block::unknown(0x400, "globals");
        block.set_u32(0x3fc, 0xabcdef01).unwrap();
        let mut stores = Vec::new();
        write_vm_language_after_constructors(&mut block, language, |s| stores.push(s)).unwrap();
        assert_eq!(block.u32(0x284).unwrap(), language.wrapping_shl(12));
        assert_eq!(block.u32(0x3fc).unwrap(), last);
        assert_eq!(stores.len(), if language <= 2 { 2 } else { 1 });
        assert!(block.u32(0x9c).is_err());
    }
}

#[test]
fn postconstructor_short_owner_keeps_first_completed_store() {
    let mut block = Block::unknown(0x288, "short globals");
    let mut stores = Vec::new();
    assert!(write_vm_language_after_constructors(&mut block, 2, |s| stores.push(s)).is_err());
    assert_eq!(stores.len(), 1);
    assert_eq!(block.u32(0x284).unwrap(), 0x2000);
}
