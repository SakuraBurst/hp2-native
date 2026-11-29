#![allow(clippy::unwrap_used)]
use hp2_potter_actors::{
    ActorError,
    engine_globals::Globals,
    startup_gpu_control::{Call, GenericOwner, execute_display_env_5ec38},
};

struct Owner {
    globals: Globals,
    calls: Vec<Call>,
    fail_read: Option<u32>,
}
impl Owner {
    fn new(marker: u8) -> Self {
        let mut globals = Globals::new();
        for base in [0x90000, 0x74AEC] {
            for i in 0..20 {
                globals.write(0, base + i, 1, 0).unwrap();
            }
            globals.write(0, base + 18, 1, u32::from(marker)).unwrap();
        }
        for (a, v) in [
            (0x74A78, 0x74A38),
            (0x74A48, 0x6005C),
            (0x74B88, 0x1F801814),
            (0x75614, 0),
        ] {
            globals.write(0, a, 4, v).unwrap();
        }
        globals.write(0, 0x74A82, 1, 0).unwrap();
        globals.write(0, 0x74A83, 1, 0).unwrap();
        globals.write(0, 0x74B7C, 1, 10).unwrap();
        globals.write(0, 0x74B54, 2, 600).unwrap();
        globals.write(0, 0x74B56, 2, 3160).unwrap();
        Self {
            globals,
            calls: Vec::new(),
            fail_read: None,
        }
    }
    fn read(&self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        if self.fail_read == Some(pc) {
            return Err(ActorError::Range(format!("injected {pc:x}")));
        }
        self.globals.read(pc, a, w)
    }
}
impl GenericOwner for Owner {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.read(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.globals.write(pc, a, w, v)
    }
    fn call(&mut self, c: Call) -> Result<(), ActorError> {
        self.calls.push(c);
        Ok(())
    }
}
#[test]
fn equal_ranges_with_marker_eight_recompute_ranges() {
    let mut o = Owner::new(8);
    execute_display_env_5ec38(&mut o, 0x90000).unwrap();
    let commands: Vec<_> = o
        .calls
        .iter()
        .filter_map(|c| {
            if let Call::Gp1 { command, .. } = c {
                Some(*command)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(commands, [0x05000000, 0x06C58258, 0x07040010]);
}
#[test]
fn equal_ranges_without_marker_eight_skip_range_recomputation() {
    let mut o = Owner::new(0);
    execute_display_env_5ec38(&mut o, 0x90000).unwrap();
    assert_eq!(o.calls.len(), 1);
}
#[test]
fn source_reload_failures_are_not_elided() {
    for pc in [0x5EDD8, 0x5EF1C, 0x5F030] {
        let mut o = Owner::new(0);
        o.globals.write(0, 0x90004, 2, 256).unwrap();
        o.fail_read = Some(pc);
        assert_eq!(
            execute_display_env_5ec38(&mut o, 0x90000),
            Err(ActorError::Range(format!("injected {pc:x}"))),
            "source pc {pc:x}"
        );
    }
}
