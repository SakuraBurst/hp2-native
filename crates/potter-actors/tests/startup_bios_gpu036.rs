use hp2_potter_actors::{
    ActorError,
    startup_bios_gpu::{self, Owner},
};
#[derive(Debug, PartialEq, Eq)]
enum E {
    Read(u32, u32, u32),
    Write(u32, u32, u32),
    Wait(u32),
}
struct Device {
    status: u32,
    busy: bool,
    progress: bool,
    e: Vec<E>,
    fail: bool,
}
impl Owner for Device {
    fn read(&mut self, p: u32, a: u32, m: u32) -> Result<u32, ActorError> {
        self.e.push(E::Read(p, a, m));
        Ok((if a == 0x1F801814 {
            self.status
        } else if self.busy {
            0x1000000
        } else {
            0
        }) & m)
    }
    fn write(&mut self, p: u32, a: u32, v: u32) -> Result<(), ActorError> {
        if self.fail && a == 0x1F801810 {
            return Err(ActorError::Range("GP0 error".into()));
        }
        self.e.push(E::Write(p, a, v));
        Ok(())
    }
    fn wait(&mut self, p: u32) -> Result<(), ActorError> {
        self.e.push(E::Wait(p));
        if self.progress {
            self.busy = false;
            self.status |= 0x14000000;
        }
        Ok(())
    }
    fn timeout_report(&mut self, _: u32, _: u32) -> Result<(), ActorError> {
        Err(ActorError::Range("unexpected timeout".into()))
    }
}
fn device(status: u32) -> Device {
    Device {
        status,
        busy: false,
        progress: true,
        e: vec![],
        fail: false,
    }
}
#[test]
fn foreground_ready_retains_sync_return_and_writes_actual_command() {
    let mut d = device(0x14802000);
    assert_eq!(
        startup_bios_gpu::write_command(&mut d, 0x74A38, 1).unwrap(),
        0
    );
    assert_eq!(
        d.e,
        vec![
            E::Read(0xBFC04148, 0x1F801814, 0x60000000),
            E::Read(0xBFC0415C, 0x1F801814, 0x10000000),
            E::Write(0xBFC03FCC, 0x1F801810, 0x74A38)
        ]
    );
}
#[test]
fn background_waits_dma_then_disables_direction_before_command_and_preserves_failed_prefix() {
    let mut d = device(0x40000000);
    d.busy = true;
    assert_eq!(startup_bios_gpu::write_command(&mut d, 0x55, 2).unwrap(), 0);
    assert_eq!(
        d.e,
        vec![
            E::Read(0xBFC04148, 0x1F801814, 0x60000000),
            E::Read(0xBFC041B8, 0x1F8010A8, 0x1000000),
            E::Wait(0xBFC041EC),
            E::Read(0xBFC041EC, 0x1F8010A8, 0x1000000),
            E::Read(0xBFC04200, 0x1F801814, 0x4000000),
            E::Write(0xBFC04248, 0x1F801814, 0x4000000),
            E::Write(0xBFC03FCC, 0x1F801810, 0x55)
        ]
    );
    let mut d = device(0x44000000);
    d.fail = true;
    assert!(startup_bios_gpu::write_command(&mut d, 0x55, 2).is_err());
    assert_eq!(
        d.e.last(),
        Some(&E::Write(0xBFC04248, 0x1F801814, 0x4000000))
    );
}
#[test]
fn native_poll_exhaustion_is_not_original_timeout_and_bg2_loop_has_no_countdown() {
    for status in [0, 0x40000000] {
        let mut d = device(status);
        d.progress = false;
        assert!(startup_bios_gpu::write_command(&mut d, 0x55, 2).is_err());
        assert!(!d.e.iter().any(|e| matches!(e, E::Write(..))));
        assert_eq!(d.e.iter().filter(|e| matches!(e, E::Wait(_))).count(), 2);
    }
}
