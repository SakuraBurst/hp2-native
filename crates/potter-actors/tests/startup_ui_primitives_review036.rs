#![allow(clippy::unwrap_used)]
use hp2_potter_actors::startup_ui_primitives as implementation;
use hp2_potter_actors::{ActorError, engine_globals::Globals};
struct Data(Globals);
impl implementation::Owner for Data {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.0.read(pc, a, 1).map(|x| x as u8)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.0.read(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.0.write(pc, a, w, v)
    }
}
fn data() -> Data {
    let mut d = Data(Globals::new());
    for (a, v) in [
        (0x7DB50, 1),
        (0x7F780, 0x10000),
        (0x7FC00, 0x20000),
        (0x20000, 0),
        (0x20004, 0),
        (0x10000, 0),
    ] {
        d.0.insert(a, v);
    }
    d
}
#[test]
fn textured_return_is_final_cursor_cell_address() {
    // 5A188 SLL v0,2; 5A18C ADDU v0,v0,v1; JR; SW t0,0(v0).
    let mut d = data();
    assert_eq!(
        implementation::execute_5a070(&mut d, [0; 8]).unwrap(),
        0x7F780
    );
}
#[test]
fn rectangle_return_is_final_cursor_cell_address() {
    // 2C6B4 SLL v0,2; 2C6B8 ADDU v0,v0,v1; JR; SW t0,0(v0).
    let mut d = data();
    assert_eq!(
        implementation::execute_2c5c8(&mut d, [0; 8]).unwrap(),
        0x7F780
    );
}
