#![allow(clippy::unwrap_used, clippy::indexing_slicing, dead_code)]
pub use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_fade_state;
use startup_fade_state::{Call, Owner};
use std::collections::BTreeMap;
#[derive(Default)]
struct Memory(BTreeMap<u32, u32>);
impl Owner for Memory {
    fn read32(&mut self, _pc: u32, a: u32) -> Result<u32, ActorError> {
        self.0
            .get(&a)
            .copied()
            .ok_or_else(|| ActorError::Range("missing".into()))
    }
    fn write(&mut self, _pc: u32, a: u32, _w: u8, v: u32) -> Result<(), ActorError> {
        self.0.insert(a, v);
        Ok(())
    }
    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        assert!(matches!(call, Call::Sound52520 { .. }));
        Ok(0)
    }
}
#[test]
fn every_selector_callback_matches_actual_signed_addiu_operand_not_retyped_label() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (selector, pc) in [
        (0, 0x2B568),
        (1, 0x2B590),
        (2, 0x2B5B4),
        (3, 0x2B618),
        (4, 0x2B63C),
        (7, 0x2B65C),
        (8, 0x2B680),
        (9, 0x2B6A0),
        (10, 0x2B6C0),
        (11, 0x2B6E4),
        (12, 0x2B714),
        (13, 0x2B724),
        (14, 0x2B750),
        (15, 0x2B5D4),
        (16, 0x2B5F8),
    ] {
        let offset = pc - 0xF800;
        let raw = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(raw >> 16, 0x2442);
        let target = 0x30000u32.wrapping_add(i32::from(raw as i16) as u32);
        let mut memory = Memory::default();
        startup_fade_state::execute_select(&mut memory, selector, |_| {}).unwrap();
        assert_eq!(
            memory.0[&0x7DB58], target,
            "selector{selector} immediate at{pc:X}"
        );
    }
}
