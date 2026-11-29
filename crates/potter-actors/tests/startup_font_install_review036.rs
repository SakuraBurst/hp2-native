#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
pub use hp2_potter_actors::ActorError;
use hp2_potter_actors::engine_globals::Globals;
use hp2_potter_actors::startup_font_install as source;

struct Owner {
    globals: Globals,
    allocations: usize,
    images: Vec<[u16; 4]>,
}
impl source::Owner for Owner {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.globals.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.globals.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.globals.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.globals.write(pc, address, width, value)
    }
    fn call(&mut self, call: source::Call) -> Result<u32, ActorError> {
        let _ = call.pc();
        match call {
            source::Call::Allocate107ec { .. } => {
                let address = [0x100000, 0x110000, 0x120000][self.allocations];
                self.allocations += 1;
                Ok(address)
            }
            source::Call::LoadImage5e888 { rectangle, .. } => {
                self.images.push(rectangle);
                Ok(0)
            }
            _ => Ok(0), // Explicit callee mocks; only source argument routing is claimed here.
        }
    }
}
#[test]
fn icon_clut_and_image_x_come_from_x_while_y_comes_from_y() {
    // Independent raw anchors: 17BE0 LW v1,[7DCD8], 17BF0 ADDIU s1,v1,-16.
    // 17BC4/17BCC instead obtain the Y + 248 value in s4.
    let mut owner = Owner {
        globals: Globals::new(),
        allocations: 0,
        images: Vec::new(),
    };
    for (a, v) in [
        (0x10000C, 0),
        (0x100110, 1),
        (0x7DCD8, 976),
        (0x7DCDC, 256),
        (0x7DBB8, 2),
    ] {
        owner.globals.insert(a, v);
    }
    owner.globals.write(0, 0x100004, 2, 0).unwrap();
    owner.globals.write(0, 0x100120, 2, 16).unwrap();
    owner.globals.write(0, 0x100122, 2, 2).unwrap();
    owner.globals.write(0, 0x6FF28, 1, 0).unwrap();
    source::execute(&mut owner, 0x200).unwrap();
    assert_eq!(owner.images, [[960, 504, 16, 1], [960, 322, 4, 2]]);
    assert_eq!(owner.globals.read(0, 0x10011C, 2).unwrap(), 960);
}
