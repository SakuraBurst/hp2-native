#![allow(clippy::unwrap_used)]
use hp2_potter_actors::{
    ActorError,
    engine_globals::Globals,
    startup_ui_primitives::{self, Owner},
};

struct Packets(Globals);
impl Owner for Packets {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.0.read(pc, address, 1).map(|v| v as u8)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.0.read(pc, address, 4)
    }
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.0.read_masked_word(pc, address, mask)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.0.write(pc, address, width, value)
    }
}
fn packets() -> Packets {
    Packets(
        [
            (0x7DB50, 0),
            (0x7F77C, 0x100000),
            (0x7FC00, 0x90000),
            (0x90000, 0x74B40),
        ]
        .into_iter()
        .collect(),
    )
}
#[test]
fn textured_bar_overwrites_unknown_link_without_defining_unused_clut() {
    let mut p = packets();
    assert!(p.0.read(0, 0x100000, 4).is_err());
    assert_eq!(
        startup_ui_primitives::execute_5a070(&mut p, [10, 20, 3, 4, 30, 8, 40, 0]).unwrap(),
        0x7F77C
    );
    assert_eq!(p.0.read(0, 0x100000, 4).unwrap(), 0x09074B40);
    assert_eq!(p.0.read(0, 0x90000, 4).unwrap(), 0x100000);
    assert!(p.0.read(0, 0x10000E, 2).is_err());
    assert!(p.0.read(0, 0x10001E, 2).is_err());
    assert_eq!(p.0.read(0, 0x100016, 2).unwrap(), 0x11F);
}
#[test]
fn masked_read_does_not_mark_discarded_bytes_known_or_accept_missing_consumed_bits() {
    let mut g = Globals::new();
    g.write(0, 0x100003, 1, 9).unwrap();
    assert_eq!(
        g.read_masked_word(0x5A118, 0x100000, 0xFF000000).unwrap(),
        0x09000000
    );
    assert!(g.read(0, 0x100000, 4).is_err());
    assert!(g.read_masked_word(0, 0x100000, 0x00FFFFFF).is_err());
    assert!(g.read_masked_word(0, 0x100001, 0xFF000000).is_err());
}
#[test]
fn transparent_rectangle_requires_reaching_length_and_opcode() {
    let mut p = packets();
    p.0.write(0, 0x100007, 1, 0x28).unwrap();
    assert!(startup_ui_primitives::execute_2c5c8(&mut p, [10, 20, 30, 8, 1, 2, 3, 2]).is_err());
    assert_eq!(p.0.read(0, 0x100007, 1).unwrap(), 0x2A);
    assert!(p.0.read(0, 0x100003, 1).is_err());
    assert_eq!(p.0.read(0, 0x7F77C, 4).unwrap(), 0x100000);
    assert_eq!(p.0.read(0, 0x90000, 4).unwrap(), 0x74B40);
}
