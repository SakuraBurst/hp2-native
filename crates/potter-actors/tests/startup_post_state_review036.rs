#![allow(clippy::unwrap_used)]
pub use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_post_state as source;

#[derive(Default)]
struct State {
    writes: Vec<(u32, u32, u8, u32)>,
}
impl source::Engine for State {
    fn read8(&mut self, _: u32, _: u32) -> Result<u8, ActorError> {
        Err(ActorError::Range("unexpected byte read".into()))
    }
    fn read16(&mut self, _: u32, _: u32) -> Result<u16, ActorError> {
        Err(ActorError::Range("unexpected halfword read".into()))
    }
    fn read32(&mut self, _: u32, address: u32) -> Result<u32, ActorError> {
        match address {
            0x7DB58 | 0x7FBB0 => Ok(0),
            0x7E160 => Ok(1),
            _ => Err(ActorError::Range("unexpected word read".into())),
        }
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.writes.push((pc, address, width, value));
        Ok(())
    }
    fn call(&mut self, call: source::Call) -> Result<u32, ActorError> {
        assert_eq!(call, source::Call::Source2B534 { pc: 0x26594, a0: 1 });
        Ok(0)
    }
}

#[test]
fn source_delay_slot_265ac_selects_six_when_pending_is_zero() {
    let mut owner = State::default();
    assert_eq!(source::execute(&mut owner).unwrap(), 0);
    // 265A8 tests the loaded pending word; its delay slot replaces v0 with 6.
    assert_eq!(
        owner.writes,
        [(0x265C4, 0x7DBC0, 4, 6), (0x265CC, 0x7FBB0, 4, 0)]
    );
}
