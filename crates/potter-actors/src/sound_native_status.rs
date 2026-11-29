//! Stateless native `52DC0` status query and its reached `51F24` helpers.
//!
//! The integrating owner retains the actual driver table, request, headers, records and stream
//! slots. This module keeps none of their state and returns the exact source `v0` bits; its caller
//! applies the consumer's zero/nonzero test rather than treating a queue insertion link as status.

use std::fmt;

/// First outer driver-slot address used by `52DC0`.
pub const DRIVER_SLOTS: u32 = 0x0007_D9F4;
/// Actual mutable request addressed by the second `52DC0` argument.
pub const REQUEST: u32 = 0x0007_F7B8;

/// Short-borrow access to the actual owners reached by this query.
///
/// Every guest pointer is resolved by the implementation into its own allocations. Unknown input
/// and foreign pointers are caller-owned source failures, never implicit zeroes. `record_count`
/// is the physical allocation count used only to type otherwise-unbounded source list cycles.
pub trait WholeOwner {
    /// Caller-owned access failure, retained with the exact source PC.
    type Error;

    /// Reads the current global context pointer at `gp+0xFFC`.
    fn global_context(&mut self, pc: u32) -> Result<u32, Self::Error>;
    /// Reads one actual outer driver-table slot.
    fn driver_slot(&mut self, pc: u32, slot: u32) -> Result<u32, Self::Error>;
    /// Reads one actual driver word.
    fn driver_word(&mut self, pc: u32, driver: u32, offset: u32) -> Result<u32, Self::Error>;
    /// Returns the physical record allocation count of an actual driver.
    fn record_count(&mut self, driver: u32) -> Result<usize, Self::Error>;
    /// Reads one actual resource-header word.
    fn header_word(&mut self, pc: u32, header: u32, offset: u32) -> Result<u32, Self::Error>;
    /// Reads complete raw-record bits at the requested width.
    fn record_bits(
        &mut self,
        pc: u32,
        record: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error>;
    /// Reads one actual mode-1 stream-slot word selected by raw record `+0x18`.
    fn stream_word(&mut self, pc: u32, stream: u32, offset: u32) -> Result<u32, Self::Error>;
    /// Reads one actual request word.
    fn request_word(&mut self, pc: u32, offset: u32) -> Result<u32, Self::Error>;
    /// Reads one actual request halfword without reading its neighbor.
    fn request_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error>;
    /// Completes one request store of exactly the source width.
    fn request_store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<(), Self::Error>;
}

/// First terminal source failure; completed request stores are not rolled back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Actual owner input or access failed at this source instruction.
    Source {
        /// Source load/store instruction.
        pc: u32,
        /// Caller-owned missing-input, foreign-pointer or storage failure.
        source: E,
    },
    /// An original record-list traversal did not terminate within its physical allocation.
    ListCycle {
        /// Source instruction which would follow or inspect the excessive link.
        pc: u32,
        /// Actual driver whose list was traversed.
        driver: u32,
        /// Physical record count supplied by the owner.
        records: usize,
    },
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Source { pc, source } => {
                write!(f, "native sound status source at {pc:#x}: {source}")
            }
            Self::ListCycle {
                pc,
                driver,
                records,
            } => write!(
                f,
                "native sound status list cycle at {pc:#x}, driver {driver:#x}, records {records}"
            ),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes `52DC0`, including its wrapping slot calculation and direct tail call to `51F24`.
///
/// The return is the exact original `v0`: the direct-descriptor path returns zero or eight, while
/// the `51030` path returns a canonical Boolean. No queue operation or readiness invention occurs.
pub fn query_52dc0<O: WholeOwner>(owner: &mut O, driver: u32) -> Result<u32, Error<O::Error>> {
    let slot = driver.wrapping_shl(2);
    let address = DRIVER_SLOTS.wrapping_add(slot);
    let driver = owner
        .driver_slot(0x52DD8, address)
        .map_err(|source| Error::Source {
            pc: 0x52DD8,
            source,
        })?;
    query_51f24(owner, driver)
}

/// Executes the body reached by `52DC0` with an already selected actual driver pointer.
pub fn query_51f24<O: WholeOwner>(owner: &mut O, driver: u32) -> Result<u32, Error<O::Error>> {
    let context = owner
        .global_context(0x51F30)
        .map_err(|source| Error::Source {
            pc: 0x51F30,
            source,
        })?;
    if context == 0 || driver == 0 {
        return Ok(0);
    }

    let flags = request_word(owner, 0x51F54, 0)?;
    let record = if flags & 1 == 0 {
        let bank = request_word(owner, 0x52038, 8)?;
        let selector = request_half(owner, 0x5203C, 0x0E)? as i16;
        select_51030(owner, driver, bank, selector)?
    } else {
        let mode = driver_word(owner, 0x51F68, driver, 0x4C)?;
        let descriptor = match mode {
            0 => descriptor_address(owner, 0x51F88, 0x51F8C, 20)?,
            1 => descriptor_address(owner, 0x51FBC, 0x51FC0, 16)?,
            _ => 0,
        };
        if descriptor == 0 {
            return Ok(0);
        }
        let bank = request_word(owner, 0x51FF4, 8)?;
        find_51eb0(owner, driver, bank, descriptor)?
    };
    if record == 0 {
        return Ok(0);
    }

    if flags & 1 != 0 {
        let flags = request_word(owner, 0x5200C, 0)?;
        let slot = record_bits(owner, 0x52010, record, 0x38, 2)?;
        request_store(owner, 0x5201C, 0x0E, 2, slot)?;
        if flags & 0x10 != 0 {
            let remaining = remaining_510c0(owner, record)?;
            request_store(owner, 0x52028, 0x28, 4, remaining)?;
        }
        Ok(record_bits(owner, 0x5202C, record, 0x1C, 4)? & 8)
    } else {
        let flags = request_word(owner, 0x5205C, 0)?;
        if flags & 0x10 != 0 {
            let remaining = remaining_510c0(owner, record)?;
            request_store(owner, 0x52078, 0x28, 4, remaining)?;
        }
        let record_flags = record_bits(owner, 0x5207C, record, 0x1C, 4)?;
        Ok(u32::from(record_flags & 0x28 == 8))
    }
}

fn descriptor_address<O: WholeOwner>(
    owner: &mut O,
    header_pc: u32,
    selector_pc: u32,
    stride: u32,
) -> Result<u32, Error<O::Error>> {
    let header = request_word(owner, header_pc, 4)?;
    let selector = request_half(owner, selector_pc, 0x0C)? as i16;
    if header == 0 {
        return Ok(0);
    }
    let (count_pc, base_pc) = if stride == 20 {
        (0x51F98, 0x51FB0)
    } else {
        (0x51FCC, 0x51FE0)
    };
    let count = header_word(owner, count_pc, header, 0)?;
    if (i32::from(selector) as u32) >= count {
        return Ok(0);
    }
    let base = header_word(owner, base_pc, header, 0x0C)?;
    Ok(base.wrapping_add((i32::from(selector) as u32).wrapping_mul(stride)))
}

fn find_51eb0<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    bank: u32,
    descriptor: u32,
) -> Result<u32, Error<O::Error>> {
    let records = owner.record_count(driver).map_err(|source| Error::Source {
        pc: 0x51EB0,
        source,
    })?;
    let mut current = driver_word(owner, 0x51EB0, driver, 0x18)?;
    let mut matched = 0u32;
    let mut steps = 0usize;
    while current != 0 {
        if steps >= records {
            return Err(Error::ListCycle {
                pc: 0x51F0C,
                driver,
                records,
            });
        }
        steps = steps.saturating_add(1);
        if record_bits(owner, 0x51EC0, current, 0x0C, 4)? == bank {
            let sample = record_bits(owner, 0x51ED0, current, 0x44, 4)?;
            if sample == descriptor && record_bits(owner, 0x51EE0, current, 0x1C, 4)? & 8 != 0 {
                return Ok(current);
            }
            matched = matched.wrapping_add(1);
            let group = record_bits(owner, 0x51EF4, current, 0x3D, 1)?;
            if matched == group {
                return Ok(0);
            }
        }
        current = record_bits(owner, 0x51F04, current, 0, 4)?;
    }
    Ok(0)
}

fn select_51030<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    bank: u32,
    selector: i16,
) -> Result<u32, Error<O::Error>> {
    if driver == 0 || bank == 0 {
        return Ok(0);
    }
    let records = owner.record_count(driver).map_err(|source| Error::Source {
        pc: 0x51058,
        source,
    })?;
    let mut current = driver_word(owner, 0x51058, driver, 0x18)?;
    let mut matched = 0u32;
    let mut steps = 0usize;
    while current != 0 {
        if steps >= records {
            return Err(Error::ListCycle {
                pc: 0x510B0,
                driver,
                records,
            });
        }
        steps = steps.saturating_add(1);
        if record_bits(owner, 0x51070, current, 0x0C, 4)? == bank {
            if selector == -1 {
                return Ok(bank);
            }
            if record_bits(owner, 0x51088, current, 0x38, 2)? == (i32::from(selector) as u32) {
                return Ok(current);
            }
            matched = matched.wrapping_add(1);
            if matched == record_bits(owner, 0x51098, bank, 0x3D, 1)? {
                return Ok(0);
            }
        }
        current = record_bits(owner, 0x510A8, current, 0, 4)?;
    }
    Ok(0)
}

fn remaining_510c0<O: WholeOwner>(owner: &mut O, record: u32) -> Result<u32, Error<O::Error>> {
    let flags = record_bits(owner, 0x510C0, record, 0x1C, 4)?;
    let stream = record_bits(owner, 0x510C4, record, 0x18, 4)?;
    if flags & 8 == 0 || stream == 0 {
        return Ok(0);
    }
    if stream_word(owner, 0x510E4, stream, 8)? & 1 == 0 {
        return Ok(0);
    }
    let current = stream_word(owner, 0x510F8, stream, 0x10)?;
    let start = stream_word(owner, 0x510FC, stream, 0x14)?;
    let end = stream_word(owner, 0x51100, stream, 0x18)?;
    let consumed = current.wrapping_sub(start);
    let remaining = end
        .wrapping_sub(consumed)
        .wrapping_sub(stream_word(owner, 0x51108, stream, 0x4C)?.wrapping_shl(1));
    if (remaining as i32) < 0 || remaining >= end {
        Ok(0)
    } else {
        Ok((remaining as i32 >> 11) as u32)
    }
}

fn driver_word<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    driver: u32,
    offset: u32,
) -> Result<u32, Error<O::Error>> {
    owner
        .driver_word(pc, driver, offset)
        .map_err(|source| Error::Source { pc, source })
}
fn header_word<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    header: u32,
    offset: u32,
) -> Result<u32, Error<O::Error>> {
    owner
        .header_word(pc, header, offset)
        .map_err(|source| Error::Source { pc, source })
}
fn record_bits<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    record: u32,
    offset: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .record_bits(pc, record, offset, width)
        .map_err(|source| Error::Source { pc, source })
}
fn stream_word<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    stream: u32,
    offset: u32,
) -> Result<u32, Error<O::Error>> {
    owner
        .stream_word(pc, stream, offset)
        .map_err(|source| Error::Source { pc, source })
}
fn request_word<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    offset: u32,
) -> Result<u32, Error<O::Error>> {
    owner
        .request_word(pc, offset)
        .map_err(|source| Error::Source { pc, source })
}
fn request_half<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    offset: u32,
) -> Result<u16, Error<O::Error>> {
    owner
        .request_half(pc, offset)
        .map_err(|source| Error::Source { pc, source })
}
fn request_store<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    offset: u32,
    width: u8,
    value: u32,
) -> Result<(), Error<O::Error>> {
    owner
        .request_store(pc, offset, width, value)
        .map_err(|source| Error::Source { pc, source })
}
