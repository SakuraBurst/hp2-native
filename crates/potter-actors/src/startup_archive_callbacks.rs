//! Main-archive CD callback `108C4` and DMA3 callback `10968`.
//!
//! Both functions operate on the caller's actual GP-relative state. The sector callback's retry
//! bound and polling are explicit host execution policy for the source's otherwise unbounded loop;
//! they do not represent a game delay, interrupt, transfer completion or manufactured buffer.

use crate::ActorError;

/// GP value used by the reached main-archive code.
pub const GP: u32 = 0x0007_C918;
/// Number of sectors completed by the DMA3 callback.
pub const COMPLETED: u32 = GP.wrapping_add(0x1460);
/// Ring index at which the consumer reads.
pub const READ_INDEX: u32 = GP.wrapping_add(0x1464);
/// Number of sectors successfully issued by the CD callback.
pub const ISSUED: u32 = GP.wrapping_add(0x1470);
/// Source restart state.
pub const RESTART: u32 = GP.wrapping_add(0x1474);
/// Ring index at which the next sector is written.
pub const WRITE_INDEX: u32 = GP.wrapping_add(0x1478);
/// Sixteen destination pointers used by the reached ring.
pub const RING: u32 = 0x0007_CADC;

/// Actual scalar owner and nested machine services required by the two source callbacks.
pub trait GenericOwner {
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a little-endian word store at its source instruction PC.
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError>;
    /// Executes source `61A4C(destination, 0x200)` and returns its actual `v0`.
    fn get_sector61a4c(&mut self, pc: u32, destination: u32, words: u32)
    -> Result<u32, ActorError>;
    /// Makes host-side progress between zero-result retries without inventing a source delay.
    fn wait_poll(&mut self, pc: u32) -> Result<(), ActorError>;
}

/// Executes main-archive CD callback `108C4(status)` through its return at `10964`.
///
/// `retry_budget` is the maximum number of actual `61A4C` calls, not an original game limit.
/// A zero result retains all completed host operations and retries with a freshly loaded ring
/// index. Exhaustion is an explicit unsupported host-policy outcome, never a fabricated success.
pub fn sector(
    owner: &mut impl GenericOwner,
    status: u32,
    retry_budget: u32,
) -> Result<(), ActorError> {
    if status & 0xFF == 5 {
        return owner.write32(0x0001_08E0, RESTART, 4);
    }
    let issued = owner.read32(0x0001_08EC, ISSUED)?;
    let completed = owner.read32(0x0001_08F0, COMPLETED)?;
    if issued != completed {
        return owner.write32(0x0001_0900, RESTART, 2);
    }
    if owner.read32(0x0001_090C, RESTART)? != 0 {
        return Ok(());
    }

    for attempt in 0..retry_budget {
        let index = owner.read32(0x0001_0924, WRITE_INDEX)?;
        let destination = owner.read32(0x0001_0934, RING.wrapping_add(index.wrapping_shl(2)))?;
        if owner.get_sector61a4c(0x0001_0938, destination, 0x200)? != 0 {
            let issued = owner.read32(0x0001_0948, ISSUED)?;
            return owner.write32(0x0001_0954, ISSUED, issued.wrapping_add(1));
        }
        if attempt.wrapping_add(1) != retry_budget {
            owner.wait_poll(0x0001_0940)?;
        }
    }
    Err(ActorError::Unsupported {
        what: format!(
            "startup archive CD callback 61A4C returned zero for host retry budget {retry_budget}"
        ),
        site: None,
    })
}

/// Executes DMA3 callback `10968` through its return at `109B8`.
///
/// This is the only callback here that advances the completed counter. A full ring sets restart
/// to one and still performs that increment.
pub fn dma_complete(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    if owner.read32(0x0001_0968, RESTART)? != 0 {
        return Ok(());
    }
    let index = owner.read32(0x0001_0978, WRITE_INDEX)?;
    owner.write32(0x0001_0988, WRITE_INDEX, index.wrapping_add(1) & 0xF)?;
    let next = owner.read32(0x0001_098C, WRITE_INDEX)?;
    let read_index = owner.read32(0x0001_0990, READ_INDEX)?;
    if next == read_index {
        owner.write32(0x0001_09A0, RESTART, 1)?;
    }
    let completed = owner.read32(0x0001_09A4, COMPLETED)?;
    owner.write32(0x0001_09B0, COMPLETED, completed.wrapping_add(1))
}
