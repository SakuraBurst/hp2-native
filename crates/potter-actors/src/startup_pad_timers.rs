//! Bounded PAD timer prefix `68F48..68FDC` from `US.GAM` (load bias `F800`).
//!
//! The owner supplies the actual pointer at `759BC`; its `+0A` halfword is the JOYSTICK/SIO
//! control register, not an ordinary PAD record. The tail beginning at `68FE0`, PAD transport,
//! stack effects, and whole-callback completion are outside this component.

use crate::ActorError;

/// Actual owner of the scalar globals and the SIO control halfword used by the prefix.
pub trait Owner {
    /// Executes an unsigned little-endian halfword load at its source PC.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;

    /// Executes a little-endian word load at its source PC.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Completes a little-endian halfword store with its actual value at its source PC.
    fn write16(&mut self, pc: u32, address: u32, value: u16) -> Result<(), ActorError>;

    /// Completes a little-endian word store with its actual value at its source PC.
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError>;
}

/// Explicit endpoint of the bounded prefix, not a result of the complete PAD callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// `control & 2 != 0` selected the jump at `68F6C` and completed its delay-slot clear.
    EarlyControlReset,
    /// Execution reached the unported `68FE0` tail after the two timer gates.
    TimersComplete,
}

/// Executes only `68F48..68FDC`, preserving source read order and completed-write prefixes.
///
/// `68F88` is the first branch's delay slot, so its `759B4 = 1` store occurs for both first-mode
/// values. Counter loads and increments are gated by their respective modes. Both signed `< 150`
/// tests use the original word interpretation and increments wrap. The second mode is reloaded at
/// `68FB0`, after all first-port effects.
pub fn execute(owner: &mut impl Owner) -> Result<Outcome, ActorError> {
    let record = owner.read32(0x0006_8F4C, 0x0007_59BC)?;
    let control_address = record.wrapping_add(0x0A);
    let control = owner.read16(0x0006_8F58, control_address)?;
    if control & 2 != 0 {
        owner.write16(0x0006_8F70, control_address, 0)?;
        return Ok(Outcome::EarlyControlReset);
    }

    let first_enabled = owner.read32(0x0006_8F78, 0x0007_5994)?;
    owner.write32(0x0006_8F88, 0x0007_59B4, 1)?;
    if first_enabled != 0 {
        let counter = owner.read32(0x0006_8F94, 0x0008_B9E8)?;
        if (counter as i32) < 150 {
            owner.write32(0x0006_8FA8, 0x0008_B9E8, counter.wrapping_add(1))?;
        }
    }

    let second_enabled = owner.read32(0x0006_8FB0, 0x0007_5998)?;
    if second_enabled == 0 {
        let counter = owner.read32(0x0006_8FC8, 0x0008_B9EC)?;
        if (counter as i32) < 150 {
            owner.write32(0x0006_8FDC, 0x0008_B9EC, counter.wrapping_add(1))?;
        }
    }
    Ok(Outcome::TimersComplete)
}
