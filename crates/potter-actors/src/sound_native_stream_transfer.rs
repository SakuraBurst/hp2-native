//! Stateless native mode-1 stream transfer callback `4F6AC..4F8BC`.
//!
//! The integrating owner resolves every raw pointer in its actual driver, record and stream
//! allocations. The nested transfer executes on that same owner; no semantic stream mirror, DMA
//! completion or command wrapper is provided by this component.

use std::fmt;

use crate::sound_command_storage::Store;

/// Required source calls whose return registers are not consumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `4C948(context, stream, source, destination)`, with its fifth argument at caller `sp+10`.
    Transfer4C948 {
        /// Live driver context read at `4F7DC`.
        context: u32,
        /// Actual stream pointer passed in `a1`.
        stream: u32,
        /// Actual wrapping source address passed in `a2`.
        source: u32,
        /// Actual wrapping destination address completed in the `jal` delay slot.
        destination: u32,
        /// Signed transfer quotient stored at private caller `sp+10`, read as callee `sp+30`.
        stack_10: u32,
    },
}

/// Short-borrow raw access and typed calls over the one actual sound owner.
pub trait WholeOwner {
    /// Owner access or required callee failure.
    type Error;

    /// Reads known bits at an exact source address and width.
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error>;
    /// Completes a typed store and returns its actual before/after record only after mutation.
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
    /// A raw owner read or store failed at this exact source instruction.
    Access {
        /// Original load/store instruction.
        pc: u32,
        /// Wrapping diagnostic guest address.
        address: u32,
        /// Source access width in bytes.
        width: u8,
        /// Owner failure.
        source: E,
    },
    /// A required call failed after all register and private-stack arguments were consumed.
    Call {
        /// Original `jal` instruction.
        pc: u32,
        /// Exact attempted call.
        call: Call,
        /// Callee failure.
        source: E,
    },
    /// An original signed or unsigned division trapped on a zero divisor.
    DivideByZero {
        /// Original `break 7` instruction.
        pc: u32,
        /// Live divisor established by the source instructions.
        divisor: u32,
    },
    /// The explicit host bound stopped the outer transfer loop before its next owner read.
    IterationBudget {
        /// First instruction of the next source iteration.
        pc: u32,
        /// Local aligned byte count that still requested another iteration.
        remaining: u32,
        /// Maximum number of outer iterations permitted by the caller.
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
                "native stream transfer access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Call { pc, call, source } => {
                write!(f, "native stream transfer {call:?} at {pc:05X}: {source}")
            }
            Self::DivideByZero { pc, divisor } => {
                write!(
                    f,
                    "native stream transfer division by {divisor} at {pc:05X}"
                )
            }
            Self::IterationBudget {
                pc,
                remaining,
                budget,
            } => write!(
                f,
                "native stream transfer budget {budget} exhausted at {pc:05X} with {remaining} bytes"
            ),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes raw stream transfer `4F6AC(driver, record)` over the actual owner.
///
/// `iteration_budget` bounds only the backward branch at `4F884`. Exhaustion is an error, never a
/// normal return. The inner channel loop retains its original byte-reload and unsigned comparison.
pub fn source_stream_transfer<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    record: u32,
    iteration_budget: usize,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let stream = read(owner, 0x4F6D8, record.wrapping_add(0x18), 4)?;
    let mut ring_offset = read(owner, 0x4F6E0, stream.wrapping_add(0x2C), 4)?;
    let pending = read(owner, 0x4F6E4, stream.wrapping_add(0x30), 4)?;
    let mut position = read(owner, 0x4F6E8, stream.wrapping_add(0x38), 4)?;
    let mut remaining = pending & 0xFFFF_F800;
    let mut iterations = 0usize;

    while remaining != 0 {
        if iterations >= iteration_budget {
            return Err(Error::IterationBudget {
                pc: 0x4F6F8,
                remaining,
                budget: iteration_budget,
            });
        }
        iterations = iterations.saturating_add(1);

        let channels = read(owner, 0x4F6F8, record.wrapping_add(0x3E), 1)?;
        let consumed = signed_mult_low(position, channels);
        let period = read(owner, 0x4F704, stream.wrapping_add(0x4C), 4)?;
        let queued = read(owner, 0x4F708, stream.wrapping_add(0x24), 4)?;
        let mut transfer = period.wrapping_sub(consumed);
        if queued < transfer {
            transfer = queued;
        }
        if channels >= 2 && (transfer as i32) >= 0x801 {
            transfer = 0x800;
        }
        if remaining < transfer {
            transfer = remaining;
        }
        if transfer == 0 {
            break;
        }

        let old_queued = read(owner, 0x4F758, stream.wrapping_add(0x24), 4)?;
        let old_pending = read(owner, 0x4F75C, stream.wrapping_add(0x30), 4)?;
        store(
            owner,
            0x4F768,
            stream.wrapping_add(0x24),
            old_queued.wrapping_sub(transfer),
            observe,
        )?;
        store(
            owner,
            0x4F76C,
            stream.wrapping_add(0x30),
            old_pending.wrapping_sub(transfer),
            observe,
        )?;

        let mut channels = read(owner, 0x4F770, record.wrapping_add(0x3E), 1)?;
        let mut channel = 0u32;
        while channel < channels {
            let stack_10 = signed_divide(transfer, channels, 0x4F78C)?;
            let stride = read(owner, 0x4F7AC, stream.wrapping_add(0x50), 4)?;
            let channel_stride = signed_mult_low(channel, stride);
            let source_base = read(owner, 0x4F7BC, stream.wrapping_add(0x54), 4)?;
            let destination_base = read(owner, 0x4F7C0, stream.wrapping_add(0x58), 4)?;
            let source = source_base
                .wrapping_add(ring_offset)
                .wrapping_add(channel.wrapping_shl(10));
            let destination = destination_base
                .wrapping_add(position)
                .wrapping_add(channel_stride);
            let context = read(owner, 0x4F7DC, driver.wrapping_add(8), 4)?;
            required_call(
                owner,
                0x4F7E0,
                Call::Transfer4C948 {
                    context,
                    stream,
                    source,
                    destination,
                    stack_10,
                },
                observe,
            )?;
            channels = read(owner, 0x4F7E8, record.wrapping_add(0x3E), 1)?;
            channel = channel.wrapping_add(1);
        }

        let period = read(owner, 0x4F7FC, stream.wrapping_add(0x4C), 4)?;
        if period == 0 {
            return Err(Error::DivideByZero {
                pc: 0x4F810,
                divisor: period,
            });
        }
        ring_offset = ring_offset.wrapping_add(transfer) % period;
        let channels = read(owner, 0x4F818, record.wrapping_add(0x3E), 1)?;
        let stack_10 = signed_divide(transfer, channels, 0x4F82C)?;
        if channels == 0 {
            return Err(Error::DivideByZero {
                pc: 0x4F860,
                divisor: channels,
            });
        }
        let frames = period / channels;
        remaining = remaining.wrapping_sub(transfer);
        if frames == 0 {
            return Err(Error::DivideByZero {
                pc: 0x4F87C,
                divisor: frames,
            });
        }
        position = position.wrapping_add(stack_10) % frames;
    }

    store(
        owner,
        0x4F88C,
        stream.wrapping_add(0x2C),
        ring_offset,
        observe,
    )?;
    store(owner, 0x4F890, stream.wrapping_add(0x38), position, observe)?;
    Ok(())
}

fn signed_mult_low(left: u32, right: u32) -> u32 {
    (left as i32).wrapping_mul(right as i32) as u32
}

fn signed_divide<E>(dividend: u32, divisor: u32, pc: u32) -> Result<u32, Error<E>> {
    if divisor == 0 {
        return Err(Error::DivideByZero { pc, divisor });
    }
    Ok((dividend as i32).wrapping_div(divisor as i32) as u32)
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
