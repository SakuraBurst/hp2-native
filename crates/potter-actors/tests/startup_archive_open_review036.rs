#![allow(clippy::unwrap_used)]
pub use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_archive_open as source;
use source::{Call, Owner};
#[derive(Default)]
struct Exact {
    zero: bool,
    stores: Vec<(u32, u32, u8, u32)>,
}
impl Owner for Exact {
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        match (pc, a) {
            (0x10B24, 0x7FBF4) => Ok(99),
            (0x10B6C, 0x7DD94) => Ok(if self.zero { 0 } else { 2 }),
            (0x10BB0, 0x7DD94) if !self.zero => Ok(2),
            (0x10B84 | 0x10BEC, 0x7DD80) => Ok(0x10000),
            (0x10BFC | 0x10C14, 0x10010) => Ok(0x1101),
            (0x10C00, 0x7DD68) => Ok(1002),
            _ => Err(ActorError::Range(format!(
                "unexpected read at {pc:#x}/{a:#x}"
            ))),
        }
    }
    fn write(&mut self, pc: u32, a: u32, width: u8, v: u32) -> Result<(), ActorError> {
        self.stores.push((pc, a, width, v));
        Ok(())
    }
    fn call(&mut self, pc: u32, call: Call) -> Result<u32, ActorError> {
        match call {
            Call::Call619Cc {
                filename: 0x5000,
                flags: 0x5C,
            } => Ok(0),
            Call::Call6194C {
                name: 0x5000,
                record: 0x10000,
                size: 12,
            } => Ok(0),
            Call::Call6252C {
                parameters: 0x7DD40,
            } => Ok(1000),
            Call::Call60Ddc { callback: 0x108C4 } => Ok(0),
            Call::Call61A1C { callback: 0x10968 } => Ok(0xFEED),
            Call::Call60D9C {
                message: 0x7CB48,
                name: 0x5000,
            } => Ok(0),
            Call::Call110A4 => Err(ActorError::Range("actual fatal boundary".into())),
            _ => Err(ActorError::Range(format!(
                "unexpected call at {pc:#x}: {call:?}"
            ))),
        }
    }
}
#[test]
fn sector_uses_actual_6252c_return_not_directory_count() {
    let mut owner = Exact::default();
    assert_eq!(source::open(&mut owner, 0x5000, 2, 2).unwrap(), 0xFEED);
    assert!(owner.stores.contains(&(0x10C28, 0x7DD64, 4, 0x6FF)));
    assert!(
        !owner
            .stores
            .iter()
            .any(|s| s.0 == 0x10C34 || s.0 == 0x10C3C)
    );
}
#[test]
fn zero_count_branch_skips_10bb0_reload() {
    let mut owner = Exact {
        zero: true,
        ..Default::default()
    };
    let error = source::open(&mut owner, 0x5000, 2, 2).unwrap_err();
    assert!(
        error.to_string().contains("actual fatal boundary"),
        "{error}"
    );
}
