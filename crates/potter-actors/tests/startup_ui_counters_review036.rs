#![allow(clippy::unwrap_used)]
use hp2_potter_actors::{
    ActorError,
    engine_globals::Globals,
    startup_ui_counters::{self, Call, Owner},
};

#[derive(Default)]
struct Actual {
    globals: Globals,
}
impl Owner for Actual {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.globals.read(pc, address, 1).map(|x| x as u8)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.globals.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.globals.write(pc, address, width, value)
    }
    fn call(&mut self, _call: Call) -> Result<u32, ActorError> {
        Ok(0xCAFE)
    }
}
#[test]
fn zero_latch_is_set_by_branch_delay_constant() {
    let mut owner = Actual::default();
    for (address, value) in [
        (0x80224, 0),
        (0x7DBD0, 0),
        (0x7DBB8, 2),
        (0x7E548, 1),
        (0x7DB58, 0),
        (0x7D220, 0),
    ] {
        owner.globals.insert(address, value);
    }
    // 2FC44 BEQZ, 2FC48 ADDIU v0,zero,1; 2FC5C SW v0,gp+908.
    assert_eq!(startup_ui_counters::execute_2fbb0(&mut owner).unwrap(), 1);
    assert_eq!(owner.globals.read(0, 0x7D220, 4).unwrap(), 1);
}
#[test]
fn omitted_second_rectangle_returns_comparison_constant() {
    let mut owner = Actual::default();
    owner.globals.insert(0x7DC68, 8);
    owner.globals.insert(0x7E148, 0);
    // 2FE74 ADDIU v0,zero,FF overwrites the first callee's v0 before BNE.
    assert_eq!(
        startup_ui_counters::execute_2fd98(&mut owner, 0).unwrap(),
        0xFF
    );
}
