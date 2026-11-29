#![allow(clippy::unwrap_used)]
use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_hud_sprite as sprite;
use sprite::{GenericOwner, execute_2bc68};
use std::collections::BTreeMap;
#[derive(Default)]
struct Owner {
    values: BTreeMap<u32, u32>,
    reads: Vec<(u32, u32)>,
    writes: Vec<u32>,
    fail: Option<u32>,
}
impl Owner {
    fn read(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.reads.push((pc, a));
        if self.fail == Some(pc) {
            return Err(ActorError::Range("injected read".into()));
        }
        Ok(self.values.get(&a).copied().unwrap_or(0))
    }
}
impl GenericOwner for Owner {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.read(pc, a).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.read(pc, a).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read(pc, a)
    }
    fn write(&mut self, pc: u32, a: u32, _w: u8, v: u32) -> Result<(), ActorError> {
        self.writes.push(pc);
        self.values.insert(a, v);
        Ok(())
    }
}
#[test]
fn rotated_table_base_comes_from_the_lui_in_branch_delay_slot() {
    let mut o = Owner {
        fail: Some(0x2be18),
        ..Owner::default()
    };
    o.values.insert(0x7d440, 1);
    assert!(execute_2bc68(&mut o, [0x7d224, 0, 0, 0]).is_err());
    assert!(o.reads.contains(&(0x2be14, 0x718f8)));
}
#[test]
fn shared_color_cursor_is_loaded_once_for_three_stores() {
    let mut o = Owner::default();
    execute_2bc68(&mut o, [0x7d224, 0, 0, 0]).unwrap();
    assert_eq!(o.reads.iter().filter(|(pc, _)| *pc == 0x2bff8).count(), 1);
}
#[test]
fn missing_final_crop_gate_prevents_cursor_advance() {
    let mut o = Owner {
        fail: Some(0x2c318),
        ..Owner::default()
    };
    assert!(execute_2bc68(&mut o, [0x7d224, 0, 0, 0]).is_err());
    assert!(!o.writes.contains(&0x2c320));
}
#[test]
fn second_zero_uv_coordinate_still_reloads_the_cursor() {
    for (flag, pc) in [(0x7d252, 0x2c084), (0x7d253, 0x2c168)] {
        let mut o = Owner {
            fail: Some(pc),
            ..Owner::default()
        };
        o.values.insert(flag, 1);
        assert!(
            execute_2bc68(&mut o, [0x7d224, 0, 0, 0]).is_err(),
            "missing load {pc:x}"
        );
        assert!(o.reads.iter().any(|(p, _)| *p == pc));
    }
}
