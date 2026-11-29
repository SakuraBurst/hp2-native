//! Generic main-archive open `10B10..10CC0` and close `10CC4..10CF0`.
//!
//! The caller owns live archive globals and every nested service. Search and command retry limits
//! are explicit host execution budgets, not original game limits. No source hardware service is
//! implemented here and no guest stack address is invented for the command's local byte.

use crate::ActorError;

/// GP value used by this source window.
pub const GP: u32 = 0x0007_C918;

const GAME_COUNTER: u32 = 0x0007_FBF4;
const TABLE: u32 = GP.wrapping_add(0x1468);
const SAVED_UNKNOWN: u32 = GP.wrapping_add(0x146C);
const INTERLEAVE_ENABLED: u32 = GP.wrapping_add(0x1458);
const INTERLEAVE_SELECTOR: u32 = GP.wrapping_add(0x145C);
const REMAINING: u32 = GP.wrapping_add(0x1448);
const SAVED_REMAINING: u32 = GP.wrapping_add(0x144C);
const SECTOR: u32 = GP.wrapping_add(0x1450);
const RESTART: u32 = GP.wrapping_add(0x1474);
const COUNT: u32 = GP.wrapping_add(0x147C);
const FILE_POSITION: u32 = 0x0007_DD40;
const COMMAND_RESPONSE: u32 = 0x0007_DD58;
const DIAGNOSTIC: u32 = 0x0007_CB48;

/// Typed local parameter passed to `6292C`, without representing it as a guest pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalParameter {
    /// One byte in the caller's original stack frame.
    Byte(u8),
}

/// Typed nested calls made by the generic source functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Source `619CC(filename, 0x5C)`.
    Call619Cc {
        /// Explicit filename pointer supplied by the caller.
        filename: u32,
        /// Original second argument.
        flags: u32,
    },
    /// Source `6194C(name, record, 12)`.
    Call6194C {
        /// Non-null `619CC` result plus one, or the original filename pointer for null.
        name: u32,
        /// Live table base plus the source offset register.
        record: u32,
        /// Original record size argument.
        size: u32,
    },
    /// Source `6252C(7DD40)`.
    Call6252C {
        /// Fixed BCD position address of the archive data file.
        parameters: u32,
    },
    /// Source `6292C(14, local byte 0x80, 7DD58)`.
    Call6292C {
        /// Original command number.
        command: u32,
        /// Typed caller-local command parameter.
        parameters: LocalParameter,
        /// Fixed response address.
        response: u32,
    },
    /// Source `60EBC(4)`.
    Call60Ebc {
        /// Original callback argument.
        callback: u32,
    },
    /// Source `60DDC(callback)`.
    Call60Ddc {
        /// Original callback argument.
        callback: u32,
    },
    /// Source `61A1C(callback)`, whose actual result is returned by this module.
    Call61A1C {
        /// Original callback argument.
        callback: u32,
    },
    /// Source diagnostic `60D9C(7CB48, name)`.
    Call60D9C {
        /// Fixed diagnostic string address.
        message: u32,
        /// Non-null `619CC` result plus one, or the original filename pointer for null.
        name: u32,
    },
    /// Source fatal call `110A4()`; a returned service does not imply an early return here.
    Call110A4,
}

/// Actual live storage and external services used by the source window.
pub trait Owner {
    /// Executes a little-endian word load at its source PC.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a little-endian store of the declared width at its source PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes one typed nested call and returns its actual source `v0`.
    fn call(&mut self, pc: u32, call: Call) -> Result<u32, ActorError>;
}

fn exhausted(what: &str, budget: u32) -> ActorError {
    ActorError::Unsupported {
        what: format!("startup archive open {what} host retry budget {budget} exhausted"),
        site: None,
    }
}

/// Executes generic archive open and returns the actual `v0` of final `61A1C(10968)`.
///
/// `search_budget` limits actual `6194C` calls and `command_budget` limits actual `6292C` calls.
/// Exhaustion is an error and retains every earlier completed owner operation. Count, table base
/// and record fields are reloaded at their exact source sites, including after nested calls.
pub fn open(
    owner: &mut impl Owner,
    filename: u32,
    search_budget: u32,
    command_budget: u32,
) -> Result<u32, ActorError> {
    let saved = owner.read32(0x0001_0B24, GAME_COUNTER)?;
    owner.write(0x0001_0B3C, 0x0007_F7B8, 4, 0)?;
    owner.write(0x0001_0B44, 0x0007_F7C0, 4, 0)?;
    owner.write(0x0001_0B4C, 0x0007_F7C6, 2, u32::MAX)?;
    owner.write(0x0001_0B50, SAVED_UNKNOWN, 4, saved)?;
    let opened = owner.call(
        0x0001_0B54,
        Call::Call619Cc {
            filename,
            flags: 0x5C,
        },
    )?;
    let name = if opened == 0 {
        filename
    } else {
        opened.wrapping_add(1)
    };

    let mut index = 0_u32;
    let mut offset = 0_u32;
    let mut count = owner.read32(0x0001_0B6C, COUNT)?;
    if count != 0 {
        let mut search_calls = 0_u32;
        loop {
            if search_calls == search_budget {
                return Err(exhausted("search", search_budget));
            }
            let table = owner.read32(0x0001_0B84, TABLE)?;
            let found = owner.call(
                0x0001_0B8C,
                Call::Call6194C {
                    name,
                    record: table.wrapping_add(offset),
                    size: 12,
                },
            )?;
            search_calls = search_calls.wrapping_add(1);
            if found == 0 {
                break;
            }
            let live_count = owner.read32(0x0001_0B9C, COUNT)?;
            index = index.wrapping_add(1);
            offset = offset.wrapping_add(0x14);
            if index >= live_count {
                break;
            }
        }
        count = owner.read32(0x0001_0BB0, COUNT)?;
    }
    if index == count {
        owner.call(
            0x0001_0BC4,
            Call::Call60D9C {
                message: DIAGNOSTIC,
                name,
            },
        )?;
        owner.call(0x0001_0BCC, Call::Call110A4)?;
    }

    let base_sector = owner.call(
        0x0001_0BDC,
        Call::Call6252C {
            parameters: FILE_POSITION,
        },
    )?;
    let table = owner.read32(0x0001_0BEC, TABLE)?;
    owner.write(0x0001_0BF4, INTERLEAVE_ENABLED, 4, 0)?;
    let record = table.wrapping_add(index.wrapping_mul(0x14));
    let field = owner.read32(0x0001_0BFC, record.wrapping_add(0x10))?;
    let old_sector = owner.read32(0x0001_0C00, SECTOR)?;
    let sector = base_sector.wrapping_add(field >> 11);
    if sector == old_sector {
        let field = owner.read32(0x0001_0C14, record.wrapping_add(0x10))?;
        owner.write(0x0001_0C1C, REMAINING, 4, 0)?;
        owner.write(
            0x0001_0C28,
            SAVED_REMAINING,
            4,
            0x800_u32.wrapping_sub(field & 0x7FF),
        )?;
    } else {
        owner.write(0x0001_0C34, SECTOR, 4, sector)?;
        let field = owner.read32(0x0001_0C38, record.wrapping_add(0x10))?;
        owner.write(0x0001_0C3C, RESTART, 4, 1)?;
        owner.write(0x0001_0C4C, REMAINING, 4, 0)?;
        owner.write(
            0x0001_0C58,
            SAVED_REMAINING,
            4,
            0x800_u32.wrapping_sub(field & 0x7FF),
        )?;
        let mut succeeded = false;
        for _ in 0..command_budget {
            let result = owner.call(
                0x0001_0C68,
                Call::Call6292C {
                    command: 14,
                    parameters: LocalParameter::Byte(0x80),
                    response: COMMAND_RESPONSE,
                },
            )?;
            if result != 0 {
                succeeded = true;
                break;
            }
        }
        if !succeeded {
            return Err(exhausted("command", command_budget));
        }
        if owner.read32(0x0001_0C78, INTERLEAVE_SELECTOR)? != 0 {
            owner.call(0x0001_0C88, Call::Call60Ebc { callback: 4 })?;
            owner.write(0x0001_0C90, INTERLEAVE_SELECTOR, 4, 0)?;
        }
    }

    owner.call(0x0001_0C98, Call::Call60Ddc { callback: 0x108C4 })?;
    owner.call(0x0001_0CA4, Call::Call61A1C { callback: 0x10968 })
}

/// Executes generic archive close and returns the actual `v0` of final `61A1C(0)`.
///
/// The otherwise unused `7FBF4` load is retained before both callback registrations.
pub fn close(owner: &mut impl Owner) -> Result<u32, ActorError> {
    let _unused = owner.read32(0x0001_0CCC, GAME_COUNTER)?;
    owner.call(0x0001_0CD4, Call::Call60Ddc { callback: 0 })?;
    owner.call(0x0001_0CDC, Call::Call61A1C { callback: 0 })
}
