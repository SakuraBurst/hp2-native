//! Stateless native mode-1 stream refill callback `4F308..4F48C`.
//!
//! The integrating owner resolves every raw address in its actual driver, command, record, stream
//! and read-descriptor allocations. Callees execute on that same owner, so their mutations are
//! visible to subsequent loads. This component does not advance a clock, complete CD reads or keep
//! a semantic stream mirror.

use std::fmt;

use crate::sound_command_storage::Store;

/// Required source calls whose return registers are not consumed by the refill loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `4D418(driver+20, current, delay)`, entered with the masked stream flags in `v0`.
    Requeue4D418 {
        /// Exact `v0` at `4F348`; this is zero on the called path, not the handler address.
        entered_v0: u32,
        /// Actual driver passed in `a0` at function entry.
        driver: u32,
        /// Actual current command passed in `a1` at function entry.
        current: u32,
        /// Live driver word at `+58`.
        delay: u32,
    },
    /// `4D1C8(stream, position, ring_offset, bytes)`.
    Read4D1C8 {
        /// Actual acquired stream slot.
        stream: u32,
        /// Live stream position at `+14` immediately before the call.
        position: u32,
        /// Live stream ring offset at `+28` immediately before the call.
        ring_offset: u32,
        /// Selected refill length in `a3`.
        bytes: u32,
    },
}

/// Short-borrow operations on the one actual native sound owner.
pub trait WholeOwner {
    /// Owner access or required callee failure.
    type Error;

    /// Reads known bits at a typed source width from an owned allocation.
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error>;
    /// Completes a typed store and returns its diagnostic record only after mutation.
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;
    /// Executes a required callee on the same owner, observing its completed stores.
    fn call(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error>;
}

/// First typed failure; every earlier completed owner mutation is retained.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A raw-address read or store failed at this source instruction.
    Access {
        /// Original load/store instruction, including a delay-slot store.
        pc: u32,
        /// Exact diagnostic guest address.
        address: u32,
        /// Source access width in bytes.
        width: u8,
        /// Owner failure.
        source: E,
    },
    /// A required call failed after the completed source prefix.
    Call {
        /// Original `jal` instruction.
        pc: u32,
        /// Exact attempted call.
        call: Call,
        /// Callee failure.
        source: E,
    },
    /// The original unsigned division trapped on a zero ring period.
    DivideByZero {
        /// Original `break 7` instruction.
        pc: u32,
        /// Live divisor read from stream `+4C`.
        divisor: u32,
    },
    /// The explicit host bound stopped a nonterminating guest refill loop before its next reads.
    IterationBudget {
        /// First instruction of the next source iteration, before any new owner access.
        pc: u32,
        /// Local free-byte value that still requested another iteration.
        remaining: u32,
        /// Maximum number of loop iterations permitted by the caller.
        budget: usize,
    },
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Access {
                pc,
                address,
                width,
                source,
            } => write!(
                f,
                "native stream refill access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Call { pc, call, source } => {
                write!(f, "native stream refill {call:?} at {pc:05X}: {source}")
            }
            Self::DivideByZero { pc, divisor } => {
                write!(f, "native stream refill division by {divisor} at {pc:05X}")
            }
            Self::IterationBudget {
                pc,
                remaining,
                budget,
            } => write!(
                f,
                "native stream refill budget {budget} exhausted at {pc:05X} with {remaining} free bytes"
            ),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes the raw mode-1 command-5 refill callback over the actual owner.
///
/// `iteration_budget` bounds only the backward branch at `4F46C`; exhaustion is an error, never a
/// normal return. The source return register is deliberately not exposed because its caller does
/// not consume it.
pub fn refill_4f308<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    current: u32,
    iteration_budget: usize,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4F320, current.wrapping_add(0x0C), 4)?;
    let stream = read(owner, 0x4F328, record.wrapping_add(0x18), 4)?;
    let flags = read(owner, 0x4F330, stream.wrapping_add(0x08), 4)?;
    let entered_v0 = flags & 2;
    if entered_v0 != 0 {
        return Ok(());
    }

    let delay = read(owner, 0x4F344, driver.wrapping_add(0x58), 4)?;
    required_call(
        owner,
        0x4F348,
        Call::Requeue4D418 {
            entered_v0,
            driver,
            current,
            delay,
        },
        observe,
    )?;

    let pending = read(owner, 0x4F354, stream.wrapping_add(0x20), 4)?;
    let gate = read(owner, 0x4F358, stream.wrapping_add(0x44), 4)?;
    if (pending & 0xFFFF_F800) < gate {
        return Ok(());
    }
    let mut free = read(owner, 0x4F36C, stream.wrapping_add(0x50), 4)?;
    let mut iterations = 0usize;
    while free != 0 {
        if iterations >= iteration_budget {
            return Err(Error::IterationBudget {
                pc: 0x4F37C,
                remaining: free,
                budget: iteration_budget,
            });
        }
        iterations = iterations.saturating_add(1);

        let end = read(owner, 0x4F37C, stream.wrapping_add(0x10), 4)?;
        let position = read(owner, 0x4F380, stream.wrapping_add(0x14), 4)?;
        let available = end.wrapping_sub(position);
        let aligned = available.wrapping_add(0x7FF) & 0xFFFF_F800;
        let bytes = free.min(aligned);

        let pending = read(owner, 0x4F3A8, stream.wrapping_add(0x20), 4)?;
        store(
            owner,
            0x4F3B4,
            stream.wrapping_add(0x20),
            pending.wrapping_sub(bytes),
            observe,
        )?;
        let old_position = read(owner, 0x4F3B8, stream.wrapping_add(0x14), 4)?;
        let old_end = read(owner, 0x4F3BC, stream.wrapping_add(0x10), 4)?;
        if old_position.wrapping_add(bytes) >= old_end {
            let complete = read(owner, 0x4F3D0, record.wrapping_add(0x40), 2)?;
            if complete != 0 {
                let live_flags = read(owner, 0x4F3E0, stream.wrapping_add(0x08), 4)?;
                store(
                    owner,
                    0x4F3EC,
                    stream.wrapping_add(0x08),
                    live_flags | 2,
                    observe,
                )?;
            }
        }

        let read_position = read(owner, 0x4F3F0, stream.wrapping_add(0x14), 4)?;
        let ring_offset = read(owner, 0x4F3F4, stream.wrapping_add(0x28), 4)?;
        required_call(
            owner,
            0x4F3F8,
            Call::Read4D1C8 {
                stream,
                position: read_position,
                ring_offset,
                bytes,
            },
            observe,
        )?;

        let old_ring = read(owner, 0x4F400, stream.wrapping_add(0x28), 4)?;
        let period = read(owner, 0x4F404, stream.wrapping_add(0x4C), 4)?;
        if period == 0 {
            return Err(Error::DivideByZero {
                pc: 0x4F418,
                divisor: period,
            });
        }
        let remainder = old_ring.wrapping_add(bytes) % period;
        free = free.wrapping_sub(bytes);

        let next_position = read(owner, 0x4F424, stream.wrapping_add(0x14), 4)?;
        let next_end = read(owner, 0x4F428, stream.wrapping_add(0x10), 4)?;
        let advanced = next_position.wrapping_add(bytes);
        store(owner, 0x4F430, stream.wrapping_add(0x14), advanced, observe)?;
        store(
            owner,
            0x4F43C,
            stream.wrapping_add(0x28),
            remainder,
            observe,
        )?;
        if advanced >= next_end {
            let complete = read(owner, 0x4F440, record.wrapping_add(0x40), 2)?;
            if complete != 0 {
                return Ok(());
            }
            let descriptor = read(owner, 0x4F450, record.wrapping_add(0x44), 4)?;
            let sector = read(owner, 0x4F458, descriptor.wrapping_add(0x08), 4)?;
            let base = read(owner, 0x4F45C, descriptor, 4)?;
            store(
                owner,
                0x4F468,
                stream.wrapping_add(0x14),
                base.wrapping_add(sector.wrapping_shl(11)),
                observe,
            )?;
        }
    }
    Ok(())
}

fn required_call<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    call: Call,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    owner
        .call(pc, call, observe)
        .map_err(|source| Error::Call { pc, call, source })
}

fn read<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    address: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .read_bits(pc, address, width)
        .map_err(|source| Error::Access {
            pc,
            address,
            width,
            source,
        })
}

fn store<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let store = owner
        .store_bits(pc, address, 4, value)
        .map_err(|source| Error::Access {
            pc,
            address,
            width: 4,
            source,
        })?;
    observe(store);
    Ok(())
}
