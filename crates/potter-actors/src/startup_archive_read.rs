//! Bounded native port of archive reader `10CF4..10F2C`.
//!
//! The caller owns the live globals, ring pointers, destination bytes and typed CD services.
//! No guest stack or synthetic RAM is created here. `wait_poll` is a host scheduling boundary,
//! not a claim about original CPU time, and is called only for actual polling backedges.

use crate::ActorError;

const REMAINING: u32 = 0x0007_DD60;
const SAVED_REMAINING: u32 = 0x0007_DD64;
const SECTOR: u32 = 0x0007_DD68;
const INTERLEAVE_INDEX: u32 = 0x0007_DD6C;
const INTERLEAVE_ENABLED: u32 = 0x0007_DD70;
const INTERLEAVE_SELECTOR: u32 = 0x0007_DD74;
const UNKNOWN_7DD78: u32 = 0x0007_DD78;
const RING_INDEX: u32 = 0x0007_DD7C;
const UNKNOWN_7DD88: u32 = 0x0007_DD88;
const RESTART: u32 = 0x0007_DD8C;
const SAVED_RING_INDEX: u32 = 0x0007_DD90;
const RING: u32 = 0x0007_CADC;
const PARAMETERS: u32 = 0x0007_DD20;
const RESULT: u32 = 0x0007_DD58;

/// Live storage and typed external services used by the original reader.
pub trait Owner {
    /// Executes an unsigned byte load at its source PC.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes a little-endian word load at its source PC.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1- or 4-byte little-endian store at its source PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Runs `6292C(9, 0, 0)` and returns its original success word.
    fn complete9_null(&mut self) -> Result<u32, ActorError>;
    /// Runs `625AC(sector, destination)` with the actual fixed parameter destination.
    fn int_to_pos(&mut self, sector: u32, destination: u32) -> Result<(), ActorError>;
    /// Runs `6292C(6, parameters, result)` and returns its original success word.
    fn complete6(&mut self, parameters: u32, result: u32) -> Result<u32, ActorError>;
    /// Allows host progress at one actual source polling backedge.
    fn wait_poll(&mut self, pc: u32) -> Result<(), ActorError>;
}

/// Host iteration allowance derived from the requested byte count.
///
/// The source copies one byte per loop iteration. Reserve eight additional iterations per
/// sector for ring/poll control and 4096 for stalled service polls. Polling still consumes the
/// same finite guard as copying; no guest state or I/O completion is supplied by this policy.
pub fn copy_budget(bytes: u32) -> Result<usize, ActorError> {
    let overflow = || ActorError::Range("startup archive read host budget overflow".into());
    let bytes = usize::try_from(bytes).map_err(|_| overflow())?;
    let reserve = bytes
        .div_ceil(0x800)
        .checked_mul(8)
        .and_then(|value| value.checked_add(4096))
        .ok_or_else(overflow)?;
    bytes.checked_add(reserve).ok_or_else(overflow)
}

/// Caller-selected host guard for a reader whose byte count is discovered during loading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyBudget {
    /// Exact component bound, including zero and failure-prefix probes.
    Fixed(usize),
    /// Derive a finite allowance from each actual read length.
    FromLength,
}
impl CopyBudget {
    /// Resolves the host allowance after the source has supplied the requested byte count.
    pub fn for_read(self, bytes: u32) -> Result<usize, ActorError> {
        match self {
            Self::Fixed(limit) => Ok(limit),
            Self::FromLength => copy_budget(bytes),
        }
    }
}

struct Budget {
    remaining: usize,
}

impl Budget {
    fn iteration(&mut self, pc: u32) -> Result<(), ActorError> {
        if self.remaining == 0 {
            return Err(ActorError::Unsupported {
                what: format!("startup archive read host budget exhausted at {pc:#x}"),
                site: None,
            });
        }
        self.remaining -= 1;
        Ok(())
    }
}

/// Starts the source restart path without copying bytes. Resumable callers use the same
/// command/ring stores, then suspend until an actual DMA callback supplies a sector.
pub fn restart(owner: &mut impl Owner, budget: usize) -> Result<(), ActorError> {
    restart_call(owner, &mut Budget { remaining: budget })
}

fn restart_call(owner: &mut impl Owner, budget: &mut Budget) -> Result<(), ActorError> {
    loop {
        budget.iteration(0x0001_0D44)?;
        if owner.complete9_null()? != 0 {
            break;
        }
        owner.wait_poll(0x0001_0D54)?;
    }
    let sector = owner.read32(0x0001_0D5C, SECTOR)?;
    owner.int_to_pos(sector, PARAMETERS)?;
    owner.write(0x0001_0D70, RING_INDEX, 4, 0)?;
    let ring_index = owner.read32(0x0001_0D74, RING_INDEX)?;
    owner.write(0x0001_0D7C, SAVED_RING_INDEX, 4, ring_index)?;
    owner.write(0x0001_0D80, UNKNOWN_7DD88, 4, 0)?;
    let unknown = owner.read32(0x0001_0D84, UNKNOWN_7DD88)?;
    owner.write(0x0001_0D8C, UNKNOWN_7DD78, 4, unknown)?;
    owner.write(0x0001_0D90, RESTART, 4, 0)?;
    loop {
        budget.iteration(0x0001_0D94)?;
        if owner.complete6(PARAMETERS, RESULT)? != 0 {
            return Ok(());
        }
        owner.wait_poll(0x0001_0DAC)?;
    }
}

fn source_address(owner: &mut impl Owner, pc: u32, remaining: u32) -> Result<u32, ActorError> {
    let index = owner.read32(pc.wrapping_sub(0x10), RING_INDEX)?;
    let entry = owner.read32(pc, RING.wrapping_add(index.wrapping_shl(2)))?;
    Ok(entry.wrapping_add(0x800).wrapping_sub(remaining))
}

/// Executes the reader until the unsigned `len` becomes zero or an error/budget guard stops it.
///
/// A zero length returns before every owner operation, including budget checks. Errors return
/// immediately, leaving all earlier completed owner operations intact. The full-sector loop
/// deliberately reloads `7DD60` after every destination byte and uses that live value as its limit.
pub fn execute(
    owner: &mut impl Owner,
    destination: u32,
    len: u32,
    budget: usize,
) -> Result<(), ActorError> {
    if len == 0 {
        return Ok(());
    }
    let mut budget = Budget { remaining: budget };
    let mut destination = destination;
    let mut len = len;

    loop {
        budget.iteration(0x0001_0D1C)?;
        if owner.read32(0x0001_0D1C, REMAINING)? == 0 {
            let mut check_restart = true;
            loop {
                if check_restart {
                    budget.iteration(0x0001_0DB4)?;
                    if owner.read32(0x0001_0DB4, RESTART)? != 0 {
                        owner.wait_poll(0x0001_0DBC)?;
                        check_restart = false;
                        continue;
                    }
                    let ring_index = owner.read32(0x0001_0DC4, RING_INDEX)?;
                    let saved = owner.read32(0x0001_0DC8, SAVED_RING_INDEX)?;
                    if ring_index == saved {
                        owner.wait_poll(0x0001_0DD0)?;
                        check_restart = false;
                        continue;
                    }
                    let saved_remaining = owner.read32(0x0001_0DD8, SAVED_REMAINING)?;
                    owner.write(0x0001_0DDC, SAVED_REMAINING, 4, 0x800)?;
                    owner.write(0x0001_0DE0, REMAINING, 4, saved_remaining)?;
                    break;
                }
                budget.iteration(0x0001_0D34)?;
                if owner.read32(0x0001_0D34, RESTART)? == 0 {
                    check_restart = true;
                } else {
                    restart_call(owner, &mut budget)?;
                    check_restart = true;
                }
            }
        }

        let available = owner.read32(0x0001_0DE4, REMAINING)?;
        if len < available {
            let mut source = source_address(owner, 0x0001_0E08, available)?;
            let mut copied = 0_u32;
            while copied < len {
                budget.iteration(0x0001_0E1C)?;
                let byte = owner.read8(0x0001_0E1C, source)?;
                owner.write(0x0001_0E28, destination, 1, u32::from(byte))?;
                copied = copied.wrapping_add(1);
                source = source.wrapping_add(1);
                destination = destination.wrapping_add(1);
            }
            let remaining = owner.read32(0x0001_0E38, REMAINING)?;
            owner.write(0x0001_0E44, REMAINING, 4, remaining.wrapping_sub(len))?;
            len = 0;
        } else {
            let mut source = source_address(owner, 0x0001_0E60, available)?;
            let mut copied = 0_u32;
            loop {
                if available == 0 {
                    break;
                }
                budget.iteration(0x0001_0E74)?;
                let byte = owner.read8(0x0001_0E74, source)?;
                owner.write(0x0001_0E80, destination, 1, u32::from(byte))?;
                copied = copied.wrapping_add(1);
                source = source.wrapping_add(1);
                destination = destination.wrapping_add(1);
                let live_remaining = owner.read32(0x0001_0E84, REMAINING)?;
                if copied >= live_remaining {
                    break;
                }
            }
            let consumed = owner.read32(0x0001_0E98, REMAINING)?;
            let sector = owner.read32(0x0001_0E9C, SECTOR)?;
            let interleave = owner.read32(0x0001_0EA0, INTERLEAVE_ENABLED)?;
            owner.write(0x0001_0EA4, REMAINING, 4, 0)?;
            len = len.wrapping_sub(consumed);
            owner.write(0x0001_0EB0, SECTOR, 4, sector.wrapping_add(1))?;
            if interleave != 0 {
                let index = owner.read32(0x0001_0EBC, INTERLEAVE_INDEX)?;
                let selector = owner.read32(0x0001_0EC0, INTERLEAVE_SELECTOR)?;
                let next = index.wrapping_add(1);
                owner.write(0x0001_0EC8, INTERLEAVE_INDEX, 4, next)?;
                let threshold = if selector == 0 { 7 } else { 3 };
                if next == threshold {
                    owner.write(0x0001_0EE0, INTERLEAVE_INDEX, 4, 0)?;
                    owner.write(0x0001_0EE4, SECTOR, 4, sector.wrapping_add(2))?;
                }
            }
            let ring_index = owner.read32(0x0001_0EE8, RING_INDEX)?;
            owner.write(0x0001_0EF8, RING_INDEX, 4, ring_index.wrapping_add(1) & 0xF)?;
        }
        if len == 0 {
            return Ok(());
        }
    }
}

/// Returns the source `10F1C` position: `(sector << 11) + remaining`, with wrapping arithmetic.
pub fn position(owner: &mut impl Owner) -> Result<u32, ActorError> {
    let sector = owner.read32(0x0001_0F1C, SECTOR)?;
    let remaining = owner.read32(0x0001_0F20, REMAINING)?;
    Ok(sector.wrapping_shl(11).wrapping_add(remaining))
}
