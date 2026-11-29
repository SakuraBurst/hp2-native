//! Native record-group construction, selection, allocation and `50CBC` release.
//!
//! Record reads and writes go through the actual driver's guarded `PayloadAccess`; release uses
//! the shared pending payload and actual driver queue. No legacy semantic producer, record mirror
//! or synthetic three-driver table is created.

use std::fmt;

use crate::sound_command_storage::{CommandStorageError, Store};
use crate::sound_context_init::ContextInitState;
use crate::sound_native_driver::{Driver, PayloadAccess};

/// Result of one group constructor invocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Original bank on full success, zero on partial exhaustion or entry rejection.
    pub returned: u32,
    /// Actual requested count after the optional `52CB0` cap.
    pub requested: u32,
    /// Number of records moved and initialized before the terminal branch.
    pub moved: u32,
}

/// Result of `50CBC`; queue-full and zero old-link returns do not change the zero return value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReleaseReport {
    /// Original `v0`, always zero on every ordinary return.
    pub returned: u32,
    /// Matching records unlinked and inserted into the free list.
    pub released: u32,
    /// Commands inserted by `4D418`, including insertions whose old link was zero.
    pub inserted: u32,
    /// Matching active records whose insertion found an empty queue free list.
    pub queue_full: u32,
}

/// Entry or guarded-access failure with all completed stores retained by the actual Driver.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Shared request bytes were missing at the original source instruction.
    Request {
        /// Failed load instruction.
        pc: u32,
        /// Actual byte-valid request error.
        source: crate::ActorError,
    },
    /// Driver context lifetime did not match the supplied actual context.
    ContextMismatch,
    /// A guarded payload read or store failed at its exact source instruction.
    Storage(CommandStorageError),
    /// The actual driver's queue operation failed after its completed prefix.
    Driver(crate::sound_native_driver::Error<std::convert::Infallible>),
    /// A physical record-link cycle was detected after the completed source prefix.
    ListCycle(u32),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request { pc, source } => write!(f, "sound group request at {pc:#x}: {source}"),
            Self::ContextMismatch => f.write_str("native sound group context mismatch"),
            Self::Storage(error) => error.fmt(f),
            Self::Driver(error) => error.fmt(f),
            Self::ListCycle(pc) => write!(f, "cyclic native group record link at {pc:#x}"),
        }
    }
}
impl std::error::Error for Error {}

/// Executes `50D90`; count zero returns the bank without reading the free-list loop.
pub fn construct_50d90(
    context: &ContextInitState,
    driver: Option<&mut Driver>,
    count: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<Report, Error> {
    if context.global_context() == 0 {
        return Ok(Report {
            returned: 0,
            requested: count,
            moved: 0,
        });
    }
    let Some(driver) = driver else {
        return Ok(Report {
            returned: 0,
            requested: count,
            moved: 0,
        });
    };
    let mut access = driver
        .payload_access(context)
        .map_err(|_| Error::ContextMismatch)?;
    let bank = read(&access, 0x50DD4, access.address().wrapping_add(0x10), 4)?;
    let mut moved = 0u32;
    while moved < count {
        let current = read(&access, 0x50DE8, access.address().wrapping_add(0x10), 4)?;
        if current == 0 {
            break;
        }
        unlink_4d2a8(&mut access, current, observe)?;
        insert_4d280(&mut access, current, observe)?;

        for (pc, offset, width, value) in [
            (0x50E10, 0x38, 2, moved),
            (0x50E1C, 0x3E, 1, 1),
            (0x50E24, 0x24, 4, 0xAC44),
            (0x50E2C, 0x3B, 1, 0x80),
            (0x50E34, 0x40, 2, 1),
            (0x50E3C, 0x20, 4, 0x1000),
            (0x50E44, 8, 4, access.address()),
            (0x50E48, 0x0C, 4, bank),
            (0x50E4C, 0x3D, 1, count),
            (0x50E50, 0x1C, 4, 0),
            (0x50E54, 0x30, 4, 0x7F),
            (0x50E58, 0x34, 4, 0x7F),
            (0x50E5C, 0x3A, 1, 0),
            (0x50E60, 0x28, 4, 0x80),
        ] {
            store(
                &mut access,
                pc,
                current.wrapping_add(offset),
                width,
                value,
                observe,
            )?;
        }
        let next_count = moved.wrapping_add(1);
        store(
            &mut access,
            0x50E68,
            current.wrapping_add(0x2C),
            4,
            0x80,
            observe,
        )?;
        moved = next_count;
    }
    Ok(Report {
        returned: if moved == count { bank } else { 0 },
        requested: count,
        moved,
    })
}

/// Executes the unsigned `52CB0` cap before the same native helper; table selection stays outside.
pub fn construct_52cb0(
    context: &ContextInitState,
    driver: Option<&mut Driver>,
    count: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<Report, Error> {
    construct_50d90(context, driver, count.min(32), observe)
}

/// Executes `50CBC` from the supplied bank, preserving the shared pending and actual queue.
pub fn release_50cbc(
    context: &ContextInitState,
    driver: Option<&mut Driver>,
    bank: u32,
    pending: &mut crate::sound_pending::Pending,
    observe: &mut dyn FnMut(Store),
) -> Result<ReleaseReport, Error> {
    let empty = || ReleaseReport {
        returned: 0,
        released: 0,
        inserted: 0,
        queue_full: 0,
    };
    if context.global_context() == 0 {
        return Ok(empty());
    }
    let Some(driver) = driver else {
        return Ok(empty());
    };
    if bank == 0 {
        return Ok(empty());
    }
    driver
        .check_context(context)
        .map_err(|_| Error::ContextMismatch)?;
    observe(pending.store(0x50CFC, 0, 2, 3).map_err(Error::Storage)?);
    let record_count = driver
        .payload_access(context)
        .map_err(|_| Error::ContextMismatch)?
        .records_len();
    let mut report = empty();
    let mut matched = 0u32;
    let mut current = bank;
    let mut steps = 0usize;
    while current != 0 {
        if steps >= record_count {
            return Err(Error::ListCycle(0x50D04));
        }
        steps += 1;
        let (saved_next, active) = {
            let access = driver
                .payload_access(context)
                .map_err(|_| Error::ContextMismatch)?;
            let owner = read(&access, 0x50D04, current.wrapping_add(0x0C), 4)?;
            let saved_next = read(&access, 0x50D08, current.wrapping_add(4), 4)?;
            let active = if owner == bank {
                Some(read(&access, 0x50D14, current.wrapping_add(0x3A), 1)?)
            } else {
                None
            };
            (saved_next, active)
        };
        if let Some(active) = active {
            if active != 0 {
                observe(
                    pending
                        .store(0x50D24, 0x0C, 4, current)
                        .map_err(Error::Storage)?,
                );
                // The last v0 producer is LBU +3A at 50D14. A full queue preserves that
                // register; 50CBC ignores the return but must pass the actual call input.
                match driver
                    .insert_pending(context, pending, 0, active, observe)
                    .map_err(Error::Driver)?
                {
                    crate::sound_command_storage::InsertOutcome::Inserted { .. } => {
                        report.inserted = report.inserted.wrapping_add(1);
                    }
                    crate::sound_command_storage::InsertOutcome::Full { .. } => {
                        report.queue_full = report.queue_full.wrapping_add(1);
                    }
                }
            }
            let group_count = {
                let mut access = driver
                    .payload_access(context)
                    .map_err(|_| Error::ContextMismatch)?;
                store(
                    &mut access,
                    0x50D40,
                    current.wrapping_add(0x0C),
                    4,
                    0,
                    observe,
                )?;
                unlink_4d2a8(&mut access, current, observe)?;
                let free_list = access.address().wrapping_add(0x10);
                insert_4d280_at(&mut access, current, free_list, observe)?;
                read(&access, 0x50D50, current.wrapping_add(0x3D), 1)?
            };
            matched = matched.wrapping_add(1);
            report.released = matched;
            if matched == group_count {
                return Ok(report);
            }
        }
        current = saved_next;
    }
    Ok(report)
}

/// Executes `51E1C` with the same request, pending command and actual selected driver queue.
/// A zero insertion return is an old link, and does not change this helper's original zero return.
pub fn stop_51e1c(
    context: &ContextInitState,
    driver: Option<&mut Driver>,
    request: &crate::startup_sound_request::Scratch,
    pending: &mut crate::sound_pending::Pending,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error> {
    if context.global_context() == 0 {
        return Ok(0);
    }
    let Some(driver) = driver else {
        return Ok(0);
    };
    let bank = request.word(8).map_err(|source| Error::Request {
        pc: 0x51E4C,
        source,
    })?;
    let slot = request.half(0xE).map_err(|source| Error::Request {
        pc: 0x51E50,
        source,
    })? as i16;
    let record = select_51030(context, Some(driver), bank, slot)?;
    if record == 0 {
        return Ok(0);
    }
    let slot = request.half(0xE).map_err(|source| Error::Request {
        pc: 0x51E68,
        source,
    })? as i16;
    observe(
        pending
            .store(0x51E88, 0, 2, if slot == -1 { 14 } else { 1 })
            .map_err(Error::Storage)?,
    );
    observe(
        pending
            .store(0x51E8C, 0xC, 4, record)
            .map_err(Error::Storage)?,
    );
    driver
        .insert_pending(context, pending, 0, u32::MAX, observe)
        .map_err(Error::Driver)?;
    Ok(0)
}

/// Executes `51030` against the actual active-list links, with signed selector and unsigned LHU.
pub fn select_51030(
    context: &ContextInitState,
    driver: Option<&mut Driver>,
    bank: u32,
    selector: i16,
) -> Result<u32, Error> {
    let Some(driver) = driver else {
        return Ok(0);
    };
    if bank == 0 {
        return Ok(0);
    }
    let access = driver
        .payload_access(context)
        .map_err(|_| Error::ContextMismatch)?;
    let mut current = read(&access, 0x51058, access.address().wrapping_add(0x18), 4)?;
    let mut matched = 0u32;
    let mut steps = 0usize;
    while current != 0 {
        if steps >= access.records_len() {
            return Err(Error::ListCycle(0x51070));
        }
        steps += 1;
        if read(&access, 0x51070, current.wrapping_add(0x0C), 4)? == bank {
            if selector == -1 {
                return Ok(bank);
            }
            if read(&access, 0x51088, current.wrapping_add(0x38), 2)?
                == (i32::from(selector) as u32)
            {
                return Ok(current);
            }
            matched = matched.wrapping_add(1);
            if matched == read(&access, 0x51098, bank.wrapping_add(0x3D), 1)? {
                return Ok(0);
            }
        }
        current = read(&access, 0x510A8, current, 4)?;
    }
    Ok(0)
}

/// Executes `50EA4`, preserving early zero, `0xFFFFFFFF` and the full halfword slot result.
pub fn allocate_50ea4(
    context: &ContextInitState,
    driver: Option<&mut Driver>,
    bank: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error> {
    if context.global_context() == 0 || bank == 0 {
        return Ok(0);
    }
    let Some(driver) = driver else {
        return Ok(0);
    };
    let mut access = driver
        .payload_access(context)
        .map_err(|_| Error::ContextMismatch)?;
    let record_count = access.records_len();
    let mut current = bank;
    let mut slot_count = 0u32;
    let mut steps = 0usize;
    loop {
        if steps >= record_count {
            return Err(Error::ListCycle(0x50F1C));
        }
        steps += 1;
        if read(&access, 0x50EE8, current.wrapping_add(0x0C), 4)? == bank {
            if read(&access, 0x50EF8, current.wrapping_add(0x1C), 4)? & 8 == 0 {
                return read(&access, 0x50F50, current.wrapping_add(0x38), 2);
            }
            slot_count = slot_count.wrapping_add(1);
            if slot_count == read(&access, 0x50F0C, current.wrapping_add(0x3D), 1)? {
                break;
            }
        }
        current = read(&access, 0x50F1C, current.wrapping_add(4), 4)?;
        if current == 0 {
            break;
        }
    }

    let free = read(&access, 0x50F2C, access.address().wrapping_add(0x10), 4)?;
    if free == 0 || slot_count >= 32 {
        return Ok(u32::MAX);
    }
    unlink_4d2a8(&mut access, free, observe)?;
    insert_4d280(&mut access, free, observe)?;
    for (pc, offset, width, value) in [
        (0x50F74, 8, 4, access.address()),
        (0x50F78, 0x3E, 1, 1),
        (0x50F7C, 0x0C, 4, bank),
    ] {
        store(
            &mut access,
            pc,
            free.wrapping_add(offset),
            width,
            value,
            observe,
        )?;
    }
    let group_count = read(&access, 0x50F80, bank.wrapping_add(0x3D), 1)?;
    for (pc, offset, width, value) in [
        (0x50F84, 0x38, 2, slot_count),
        (0x50F8C, 0x24, 4, 0xAC44),
        (0x50F94, 0x20, 4, 0x1000),
        (0x50F9C, 0x2C, 4, 0x80),
        (0x50FA0, 0x28, 4, 0x80),
        (0x50FA4, 0x3B, 1, 0x80),
        (0x50FAC, 0x34, 4, 0x7F),
        (0x50FB0, 0x30, 4, 0x7F),
        (0x50FB8, 0x1C, 4, 0),
        (0x50FBC, 0x3A, 1, 0),
        (0x50FC0, 0x40, 2, 1),
        (0x50FC4, 0x3D, 1, group_count),
    ] {
        store(
            &mut access,
            pc,
            free.wrapping_add(offset),
            width,
            value,
            observe,
        )?;
    }

    current = bank;
    let mut updated = 0u32;
    let mut steps = 0usize;
    loop {
        if steps >= record_count {
            return Err(Error::ListCycle(0x51000));
        }
        steps += 1;
        if read(&access, 0x50FD4, current.wrapping_add(0x0C), 4)? == bank {
            let old = read(&access, 0x50FE4, current.wrapping_add(0x3D), 1)?;
            updated = updated.wrapping_add(1);
            let next = old.wrapping_add(1) & 0xFF;
            store(
                &mut access,
                0x50FF0,
                current.wrapping_add(0x3D),
                1,
                next,
                observe,
            )?;
            if updated == next {
                return Ok(updated.wrapping_sub(1));
            }
        }
        current = read(&access, 0x51000, current.wrapping_add(4), 4)?;
        if current == 0 {
            return Ok(updated.wrapping_sub(1));
        }
    }
}

fn unlink_4d2a8(
    access: &mut PayloadAccess<'_>,
    current: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error> {
    let next = read(access, 0x4D2A8, current, 4)?;
    if next != 0 {
        let previous = read(access, 0x4D2B8, current.wrapping_add(4), 4)?;
        store(access, 0x4D2C0, next.wrapping_add(4), 4, previous, observe)?;
    }
    let previous = read(access, 0x4D2C4, current.wrapping_add(4), 4)?;
    if previous != 0 {
        let next = read(access, 0x4D2D4, current, 4)?;
        store(access, 0x4D2DC, previous, 4, next, observe)?;
    }
    Ok(())
}

fn insert_4d280(
    access: &mut PayloadAccess<'_>,
    current: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error> {
    let link_owner = access.address().wrapping_add(0x18);
    insert_4d280_at(access, current, link_owner, observe)
}

fn insert_4d280_at(
    access: &mut PayloadAccess<'_>,
    current: u32,
    link_owner: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error> {
    let old = read(access, 0x4D280, link_owner, 4)?;
    store(
        access,
        0x4D284,
        current.wrapping_add(4),
        4,
        link_owner,
        observe,
    )?;
    store(access, 0x4D288, current, 4, old, observe)?;
    let reloaded = read(access, 0x4D28C, link_owner, 4)?;
    if reloaded != 0 {
        store(
            access,
            0x4D29C,
            reloaded.wrapping_add(4),
            4,
            current,
            observe,
        )?;
    }
    store(access, 0x4D2A4, link_owner, 4, current, observe)
}

fn read(access: &PayloadAccess<'_>, pc: u32, address: u32, width: u8) -> Result<u32, Error> {
    access.read(pc, address, width).map_err(Error::Storage)
}

fn store(
    access: &mut PayloadAccess<'_>,
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error> {
    let store = access
        .store(pc, address, width, value)
        .map_err(Error::Storage)?;
    observe(store);
    Ok(())
}
