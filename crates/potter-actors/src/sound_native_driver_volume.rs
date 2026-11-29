//! Stateless native driver-volume wrapper `5254C..525A4` and helper `52230..522C4`.
//!
//! Every context, driver, record and shared-pending access resolves through the one actual owner.
//! The required queue insertion remains a typed `4D418` call; this module owns no mutable mirror.

use std::fmt;

use crate::sound_command_storage::Store;

const CONTEXT: u32 = 0x0007_D914;
const DRIVERS: u32 = 0x0007_D9F4;
const PENDING: u32 = 0x0007_E078;
const PENDING_VALUE: u32 = 0x0007_E07C;
const PENDING_RECORD: u32 = 0x0007_E084;

/// Required nested queue insertion at `52298`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `4D418(driver+20, 7E078, 0)`, preserving source `v0` from `LBU record+3B`.
    Insert4D418 {
        /// Actual driver queue header.
        queue: u32,
        /// Shared pending command address passed in `a1`.
        pending: u32,
        /// Zero delay completed in the `jal` delay slot.
        delay: u32,
        /// Unsigned record volume loaded at `5228C`, inherited by the callee as entry `v0`.
        entry_v0: u32,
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
    /// Executes a required callee on the same owner and observes its completed stores.
    fn call(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error>;
}

/// First typed failure; all earlier completed owner mutations are retained.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A raw owner read or store failed at this exact source instruction.
    Access {
        /// Original load/store instruction.
        pc: u32,
        /// Wrapping diagnostic guest address.
        address: u32,
        /// Source width in bytes.
        width: u8,
        /// Owner failure.
        source: E,
    },
    /// Required `4D418` failed after all source arguments were consumed.
    Call {
        /// Original `jal` instruction.
        pc: u32,
        /// Exact attempted call.
        call: Call,
        /// Callee failure.
        source: E,
    },
    /// Original unsigned division trapped before any owner read.
    DivideByZero {
        /// Original `break 7` instruction.
        pc: u32,
        /// Live zero divisor.
        divisor: u32,
    },
    /// The explicit host bound stopped the active-record walk before its next owner read.
    IterationBudget {
        /// First record-processing instruction of the rejected iteration.
        pc: u32,
        /// Non-null record that still required processing.
        current: u32,
        /// Maximum number of active records permitted by the caller.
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
                "native driver volume access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Call { pc, call, source } => {
                write!(f, "native driver volume {call:?} at {pc:05X}: {source}")
            }
            Self::DivideByZero { pc, divisor } => {
                write!(f, "native driver volume division by {divisor} at {pc:05X}")
            }
            Self::IterationBudget {
                pc,
                current,
                budget,
            } => write!(
                f,
                "native driver volume budget {budget} exhausted at {pc:05X} for {current:#010X}"
            ),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes wrapper `5254C(driver_index, volume, divisor)` and returns original zero.
///
/// The numerator shift, unsigned division, global driver address and all helper addresses wrap as
/// guest `u32`. A zero divisor is a typed trap at `5255C`, before the first owner read.
pub fn driver_volume_5254c<O: WholeOwner>(
    owner: &mut O,
    driver_index: u32,
    volume: u32,
    divisor: u32,
    iteration_budget: usize,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    if divisor == 0 {
        return Err(Error::DivideByZero {
            pc: 0x5255C,
            divisor,
        });
    }
    let scaled = volume.wrapping_shl(7) / divisor;
    let clamped = if scaled <= 0x80 { scaled } else { 0x80 };
    let driver_address = DRIVERS.wrapping_add(driver_index.wrapping_shl(2));
    let driver = read(owner, 0x5258C, driver_address, 4)?;
    set_driver_volume_52230(owner, driver, clamped, iteration_budget, observe)
}

/// Executes helper `52230(driver, volume)` over actual shared state and returns original zero.
///
/// `iteration_budget` bounds only non-null active records. Exhaustion is an error, not a completed
/// walk; skipped records count toward the same bound and their next link is read after the skip.
pub fn set_driver_volume_52230<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    volume: u32,
    iteration_budget: usize,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    let context = read(owner, 0x52230, CONTEXT, 4)?;
    if context == 0 || driver == 0 {
        return Ok(0);
    }
    store(
        owner,
        0x52254,
        driver.wrapping_add(0x5C),
        4,
        volume,
        observe,
    )?;
    store(owner, 0x52258, PENDING, 2, 9, observe)?;
    let mut current = read(owner, 0x5225C, driver.wrapping_add(0x18), 4)?;
    let mut iterations = 0usize;
    while current != 0 {
        if iterations >= iteration_budget {
            return Err(Error::IterationBudget {
                pc: 0x5226C,
                current,
                budget: iteration_budget,
            });
        }
        iterations = iterations.saturating_add(1);

        let flags = read(owner, 0x5226C, current.wrapping_add(0x1C), 4)?;
        if flags & 0x100 == 0 {
            store(owner, 0x52288, PENDING_RECORD, 4, current, observe)?;
            let entry_v0 = read(owner, 0x5228C, current.wrapping_add(0x3B), 1)?;
            store(owner, 0x52294, PENDING_VALUE, 4, entry_v0, observe)?;
            required_call(
                owner,
                0x52298,
                Call::Insert4D418 {
                    queue: driver.wrapping_add(0x20),
                    pending: PENDING,
                    delay: 0,
                    entry_v0,
                },
                observe,
            )?;
        }
        current = read(owner, 0x522A0, current, 4)?;
    }
    Ok(0)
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
    width: u8,
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let store = owner
        .store_bits(pc, address, width, value)
        .map_err(|source| Error::Access {
            pc,
            address,
            width,
            source,
        })?;
    observe(store);
    Ok(())
}

/// Executes525A8/522C8 using the actual driver pointer and unsigned multiply/shift wrapper.
pub fn driver_volume_525a8<O: WholeOwner>(
    owner: &mut O,
    driver_index: u32,
    scale: u32,
) -> Result<u32, Error<O::Error>> {
    let driver = read(
        owner,
        0x525C4,
        DRIVERS.wrapping_add(driver_index.wrapping_shl(2)),
        4,
    )?;
    let context = read(owner, 0x522C8, CONTEXT, 4)?;
    let volume = if context != 0 && driver != 0 {
        read(owner, 0x522E0, driver.wrapping_add(0x5C), 4)?
    } else {
        0
    };
    Ok(volume.wrapping_mul(scale) >> 7)
}
