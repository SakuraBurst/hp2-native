//! Independent source review of the game graphics setup return and allocator handoff.
#![allow(dead_code)]
use hp2_potter_actors::startup_graphics_setup as port;
use hp2_potter_actors::{ActorError, engine_globals::Globals};
use port::{Call, Owner};
struct State {
    g: Globals,
    calls: Vec<Call>,
    stores: Vec<(u32, u32, u32)>,
}
impl Owner for State {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.g.read(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.g.read(p, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.g.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.g.write(p, a, w, v)?;
        self.stores.push((p, a, v));
        Ok(())
    }
    fn call(&mut self, c: Call) -> Result<u32, ActorError> {
        self.calls.push(c);
        match c {
            Call::Allocate107EC { pc: 0x13C20, .. } => {
                self.g.insert(0x7E51C, 0x110000);
                self.g.write(0, 0x110006, 2, 3)?;
                Ok(0)
            }
            Call::Allocate107EC {
                pc: 0x13CAC,
                bytes: 0xC00,
            } => Ok(0x120000),
            Call::GteControlWrite { pc: 0x13B84, .. } => {
                self.g.insert(0x7DB50, 7);
                Ok(0xDEADBEEF)
            }
            Call::GteInit63590 { .. } | Call::GteControlWrite { .. } => Ok(0xDEADBEEF),
            _ => Err(ActorError::Range("unexpected service".into())),
        }
    }
}
fn state() -> State {
    State {
        g: Globals::new(),
        calls: vec![],
        stores: vec![],
    }
}
#[test]
fn final_v0_is_reloaded_toggle_shift_plus_ot_base_not_projection_helper_return() {
    let mut s = state();
    s.g.insert(0x7DB50, 1);
    let result = port::execute_13b98(&mut s).unwrap();
    //13BD4 LW v0,13BDC SLL v0,13BE0 ADDU v0,13BE8 SW v0. No subsequent v0 writer.
    assert_eq!(result, 0x8C1C4);
    assert_eq!(s.g.read(0, 0x7FC00, 4).unwrap(), result);
    assert_eq!(s.g.read(0, 0x80230, 4).unwrap(), 0x120);
}
#[test]
fn dynamic_allocator_pointer_is_reloaded_before_null_first_result_is_stored() {
    let mut s = state();
    s.g.insert(0x7DFC4, 0x20000);
    s.g.insert(0x7E51C, 0x100000);
    s.g.write(0, 0x100006, 2, 2).unwrap();
    assert_eq!(port::execute_13bf4(&mut s, 1).unwrap(), 0x120000);
    assert_eq!(
        s.calls,
        vec![
            Call::Allocate107EC {
                pc: 0x13C20,
                bytes: 0x800
            },
            Call::Allocate107EC {
                pc: 0x13CAC,
                bytes: 0xC00
            }
        ]
    );
    assert_eq!(
        s.stores,
        vec![(0x13C34, 0x80330, 0), (0x13CB8, 0x80334, 0x120000)]
    );
}
