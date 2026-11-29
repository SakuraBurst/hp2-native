//! Reached SCPH-101 BIOS A0(49h) GPU_cw and GPU_sync, transcribed to native control flow.
//! ROM anchors are BFC03FAC/BFC04138 in the project's hashed BIOS source. Runtime never loads or
//! executes that BIOS. Only immutable ROM pointer cells are constants; hardware belongs to Owner.
use crate::ActorError;
const GP0: u32 = 0x1F801810;
const GP1: u32 = 0x1F801814;
const CHCR: u32 = 0x1F8010A8;
/// Actual hardware and required diagnostic/progress services.
pub trait Owner {
    /// Reads consumed status/register bits without advancing time.
    fn read(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError>;
    /// Completes an actual port/register store.
    fn write(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError>;
    /// Allows the actual shared device clock to progress at a source spin loop.
    fn wait(&mut self, pc: u32) -> Result<(), ActorError>;
    /// Performs the selected BIOS timeout diagnostic with the original string pointer and status.
    fn timeout_report(&mut self, label: u32, status: u32) -> Result<(), ActorError>;
}
fn limit(pc: u32) -> ActorError {
    ActorError::Unsupported {
        what: format!("BIOS GPU native poll bound at {pc:X}"),
        site: None,
    }
}
fn poll(owner: &mut impl Owner, pc: u32, remaining: &mut u32) -> Result<(), ActorError> {
    if *remaining == 0 {
        return Err(limit(pc));
    }
    *remaining -= 1;
    owner.wait(pc)
}
fn timeout(owner: &mut impl Owner, label: u32) -> Result<(), ActorError> {
    let status = owner.read(0xBFC04278, GP1, u32::MAX)?;
    owner.timeout_report(label, status)?;
    // GPU_abort BFC040EC, including its JR delay-slot final GP1 store.
    owner.write(0xBFC04104, CHCR, 0x401)?;
    owner.write(0xBFC0410C, GP1, 0x04000000)?;
    owner.write(0xBFC04114, GP1, 0x02000000)?;
    owner.write(0xBFC0411C, GP1, 0x01000000)
}
/// Executes BFC04138 with an explicit host poll bound. Exhaustion is a typed native error, never
/// a fabricated original timeout. The original foreground/background countdown remains 10000000h.
/// In the final GP1-ready loop the BIOS never decrements v0: BG2 timeout is unreachable here.
pub fn sync(owner: &mut impl Owner, max_polls: u32) -> Result<u32, ActorError> {
    sync_inner(owner, max_polls, 0x10000000)
}
fn sync_inner(
    owner: &mut impl Owner,
    mut budget: u32,
    mut countdown: u32,
) -> Result<u32, ActorError> {
    if owner.read(0xBFC04148, GP1, 0x60000000)? & 0x60000000 == 0 {
        if owner.read(0xBFC0415C, GP1, 0x10000000)? & 0x10000000 != 0 {
            return Ok(0);
        }
        loop {
            let old = countdown;
            countdown = countdown.wrapping_sub(1); // BFC04178 branch delay slot
            if old == 0 {
                timeout(owner, 0xBFC0DED0)?;
                return Ok(u32::MAX);
            }
            poll(owner, 0xBFC04190, &mut budget)?;
            if owner.read(0xBFC04190, GP1, 0x10000000)? & 0x10000000 != 0 {
                return Ok(0);
            }
        }
    }
    if owner.read(0xBFC041B8, CHCR, 0x01000000)? & 0x01000000 != 0 {
        loop {
            let old = countdown;
            countdown = countdown.wrapping_sub(1); // BFC041D4 branch delay slot
            if old == 0 {
                timeout(owner, 0xBFC0DEE0)?;
                return Ok(u32::MAX);
            }
            poll(owner, 0xBFC041EC, &mut budget)?;
            if owner.read(0xBFC041EC, CHCR, 0x01000000)? & 0x01000000 == 0 {
                break;
            }
        }
    }
    let mut ready = owner.read(0xBFC04200, GP1, 0x04000000)?;
    while ready & 0x04000000 == 0 {
        poll(owner, 0xBFC04214, &mut budget)?;
        ready = owner.read(0xBFC04214, GP1, 0x04000000)?;
    }
    owner.write(0xBFC04248, GP1, 0x04000000)?;
    Ok(0)
}
/// Executes original A0(49h). GPU_cw preserves GPU_sync's v0, but still writes the command after
/// its original FFFFFFFF timeout return; a native owner error stops at its actual failure prefix.
pub fn write_command(
    owner: &mut impl Owner,
    command: u32,
    max_polls: u32,
) -> Result<u32, ActorError> {
    let result = sync(owner, max_polls)?;
    owner.write(0xBFC03FCC, GP0, command)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Busy {
        background: bool,
        writes: Vec<(u32, u32, u32)>,
        reports: Vec<u32>,
    }
    impl Owner for Busy {
        fn read(&mut self, _: u32, a: u32, m: u32) -> Result<u32, ActorError> {
            Ok((if a == CHCR {
                0x1000000
            } else if self.background {
                0x60000000
            } else {
                0
            }) & m)
        }
        fn write(&mut self, p: u32, a: u32, v: u32) -> Result<(), ActorError> {
            self.writes.push((p, a, v));
            Ok(())
        }
        fn wait(&mut self, _: u32) -> Result<(), ActorError> {
            Ok(())
        }
        fn timeout_report(&mut self, l: u32, _: u32) -> Result<(), ActorError> {
            self.reports.push(l);
            Ok(())
        }
    }
    #[test]
    fn source_countdown_timeout_runs_abort_in_both_counted_loops() {
        for background in [false, true] {
            let mut owner = Busy {
                background,
                writes: vec![],
                reports: vec![],
            };
            // Private helper test of the same source loop at its last iteration. Production
            // entry always supplies the actual 10000000h countdown, not this reduced value.
            assert_eq!(sync_inner(&mut owner, 4, 1), Ok(u32::MAX));
            assert_eq!(
                owner.reports,
                vec![if background { 0xBFC0DEE0 } else { 0xBFC0DED0 }]
            );
            assert_eq!(
                owner.writes,
                vec![
                    (0xBFC04104, CHCR, 0x401),
                    (0xBFC0410C, GP1, 0x4000000),
                    (0xBFC04114, GP1, 0x2000000),
                    (0xBFC0411C, GP1, 0x1000000)
                ]
            );
        }
    }
}
