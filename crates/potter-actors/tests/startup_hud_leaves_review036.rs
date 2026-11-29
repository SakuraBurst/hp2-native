#![allow(clippy::unwrap_used)]
use hp2_potter_actors::{
    ActorError,
    startup_hud_leaves::{Call, GenericOwner, execute_2c358, execute_2c420, execute_2ce08},
};
use std::collections::BTreeMap;
#[derive(Default)]
struct Owner {
    words: BTreeMap<u32, u32>,
    calls: Vec<Call>,
    mutate: bool,
    stores: Vec<(u32, u32, u32)>,
}
impl GenericOwner for Owner {
    fn read8(&mut self, _pc: u32, a: u32) -> Result<u8, ActorError> {
        Ok(self.words.get(&a).copied().unwrap_or(0) as u8)
    }
    fn read16(&mut self, _pc: u32, a: u32) -> Result<u16, ActorError> {
        Ok(self.words.get(&a).copied().unwrap_or(0) as u16)
    }
    fn read32(&mut self, _pc: u32, a: u32) -> Result<u32, ActorError> {
        Ok(self.words.get(&a).copied().unwrap_or(0))
    }
    fn write(&mut self, _pc: u32, a: u32, _w: u8, v: u32) -> Result<(), ActorError> {
        self.words.insert(a, v);
        self.stores.push((_pc, a, v));
        Ok(())
    }
    fn call(&mut self, c: Call) -> Result<u32, ActorError> {
        self.calls.push(c);
        if self.mutate {
            let n = self.calls.len() as u32;
            self.words.insert(0x7db50, n & 1);
            self.words.insert(0x7d21c, 0x9000 + n * 40);
        }
        Ok(0)
    }
}
#[test]
fn sprite_child_receives_original_a3_after_flags_are_consumed_in_v1() {
    let mut o = Owner::default();
    execute_2c420(&mut o, [1, 2, 3, 127, 0, 6, 4, 0]).unwrap();
    assert_eq!(
        o.calls.last(),
        Some(&Call::Call2C358 {
            pc: 0x2c508,
            args: [0x7d224, 6, 3, 127]
        })
    );
}
#[test]
fn mode_flash_delay_slot_sets_all_three_channels_to_ff() {
    let mut o = Owner::default();
    o.words
        .extend([(0x7dc6c, 0x1000), (0x84a7c, 0x8000), (0x7d478, 10)]);
    execute_2ce08(&mut o).unwrap();
    assert!(o.calls.contains(&Call::Call2BC40 {
        pc: 0x2cfcc,
        args: [255; 3]
    }));
}

#[test]
fn wrapper_reloads_cursor_and_toggle_after_each_sprite_pass() {
    let mut o = Owner {
        mutate: true,
        ..Owner::default()
    };
    o.words
        .extend([(0x7f77c, 0x9000), (0x7d224, 0xffff), (0x7d22c, 1)]);
    execute_2c358(&mut o, [0x7d224, 0x80000003, 0, 0]).unwrap();
    assert_eq!(
        o.calls,
        [
            Call::Call2BC68 {
                pc: 0x2c3ac,
                args: [0x7d224, 0x40000001, 0, 1]
            },
            Call::Call2BC68 {
                pc: 0x2c3e8,
                args: [0x7d224, 0x40000001, 1, 1]
            }
        ]
    );
    assert_eq!(
        o.stores,
        [
            (0x2c38c, 0x7d21c, 0x9000),
            (0x2c3c8, 0x7f780, 0x9028),
            (0x2c3e4, 0x7d21c, 0x9028),
            (0x2c404, 0x7f77c, 0x9050)
        ]
    );
}
#[test]
fn wrapper_zero_opacity_still_selects_current_cursor() {
    let mut o = Owner::default();
    o.words.insert(0x7f77c, 0x9000);
    execute_2c358(&mut o, [0x7d224, 0, 0, 0]).unwrap();
    assert!(o.calls.is_empty());
    assert_eq!(o.stores, [(0x2c38c, 0x7d21c, 0x9000)]);
}
