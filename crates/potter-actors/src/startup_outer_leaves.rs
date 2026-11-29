//! Bounded source helpers `13AF4`, `29334`, `28CFC` and `59684`.
//!
//! All guest storage and nested calls belong to the same [`Engine`] implementation. The nested
//! operations are typed service boundaries, not implementations of their callees. In particular,
//! this module does not port `59060`, `35EC8` or the UI helpers reached by `28CFC`.

use crate::ActorError;
use crate::effect_nodes::Store;

const TABLE_29334: u32 = 0x0007_D0B0;
const CURRENT_29334: u32 = 0x0008_03F0;
const SAVED_29334: u32 = 0x0008_4AFC;
const PROGRESS_29334: u32 = 0x0008_4A98;
const FLAGS_29334: u32 = 0x0008_4710;
const RESET_FLAG_29334: u32 = 0x0008_4720;

/// A nested source call required by `28CFC` or `59684`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Unconditional `28D28 -> 35EC8`; argument registers are not established by this helper.
    Call35EC8,
    /// Conditional `28D4C -> 34A48` with its four source arguments.
    Call34A48 {
        /// First argument, `a0 = 1`.
        a0: u32,
        /// Second argument, `a1 = 0xD0`.
        a1: u32,
        /// Third argument, `a2 = 0x58`.
        a2: u32,
        /// Fourth argument, `a3 = 0x80`.
        a3: u32,
    },
    /// Unconditional `28D54 -> 26C0C` after the optional UI call.
    Call26C0C,
    /// Unconditional `28D64 -> 295FC` with three source color arguments.
    Call295FC {
        /// First argument, `a0 = 0xFF`.
        red: u8,
        /// Second argument, `a1 = 0xFF`.
        green: u8,
        /// Third argument, `a2 = 0xFF`.
        blue: u8,
    },
    /// One of the two `59684 -> 59060` calls with its exact object base.
    Call59060 {
        /// The `jal` instruction PC, either `59694` or `596A4`.
        pc: u32,
        /// The `a0` base, respectively `7E558` or `7EBCC`.
        base: u32,
    },
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Call35EC8 => 0x0002_8D28,
            Self::Call34A48 { .. } => 0x0002_8D4C,
            Self::Call26C0C => 0x0002_8D54,
            Self::Call295FC { .. } => 0x0002_8D64,
            Self::Call59060 { pc, .. } => pc,
        }
    }
}

/// Actual owner of guest reads, writes and nested helper services.
///
/// Reads and writes use their source instruction PC. Implementations must preserve the actual
/// failure from the owner; the helpers do not replace missing bytes or failed services with
/// success. A successful write is completed before the store observer is called.
pub trait Engine {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;

    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    /// The `29334` helper explicitly applies its source `LH` sign extension.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;

    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;

    /// Executes one explicit nested-call boundary on this same owner.
    fn call(&mut self, call: Call) -> Result<(), ActorError>;
}

fn write(
    engine: &mut impl Engine,
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
    observe: &mut impl FnMut(Store),
) -> Result<(), ActorError> {
    engine.write(pc, address, width, value)?;
    observe(Store {
        pc,
        address,
        width,
        value,
    });
    Ok(())
}

/// Executes the complete `13AF4..13B1C` edge-history helper.
///
/// Both word reads precede all three stores. The confirmed `gp` base is `7C918`, so the addresses
/// are `7DFB0`, `7DF14`, `7DFBC`, `7DFB8` and `7DFB0`. A failed store retains earlier writes.
pub fn execute_13af4(
    engine: &mut impl Engine,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    let previous = engine.read32(0x0001_3AF4, 0x0007_DFB0)?;
    let current = engine.read32(0x0001_3AF8, 0x0007_DF14)?;
    write(
        engine,
        0x0001_3B04,
        0x0007_DFBC,
        4,
        !previous & current,
        &mut observe,
    )?;
    write(
        engine,
        0x0001_3B10,
        0x0007_DFB8,
        4,
        previous & !current,
        &mut observe,
    )?;
    write(engine, 0x0001_3B14, 0x0007_DFB0, 4, current, &mut observe)
}

/// Executes the complete `29334..293F8` current/progress selection helper.
///
/// `LH` sign-extends the previous index and `SLTI` compares the wrapping next index as signed
/// against 50. Negative next indices therefore perform their wrapping guest reads and are rejected
/// only by an actual [`Engine`] error. No host-side table bounds are invented. Both stores on the
/// reset branch and both stores on a successful advance are source-ordered, including delay slots.
pub fn execute_29334(
    engine: &mut impl Engine,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    let previous = i32::from(engine.read16(0x0002_9340, CURRENT_29334)? as i16);
    let reset = engine.read8(0x0002_9344, RESET_FLAG_29334)?;
    let next = previous.wrapping_add(1);
    if reset & 0x40 != 0 {
        write(
            engine,
            0x0002_9360,
            CURRENT_29334,
            2,
            u32::from(u16::MAX),
            &mut observe,
        )?;
        return write(
            engine,
            0x0002_9368,
            SAVED_29334,
            2,
            u32::from(u16::MAX),
            &mut observe,
        );
    }
    if next >= 50 {
        return Ok(());
    }

    let next_word = next as u32;
    let record = TABLE_29334
        .wrapping_add(next_word.wrapping_shl(1))
        .wrapping_add(next_word);
    let high = u32::from(engine.read8(0x0002_9388, record)?);
    let low = u32::from(engine.read8(0x0002_9398, record.wrapping_add(1))?);
    let progress_index = high.wrapping_mul(10).wrapping_add(low);
    let progress = engine.read8(0x0002_93A8, PROGRESS_29334.wrapping_add(progress_index))?;
    if progress == 0 {
        return Ok(());
    }

    let gate = engine.read8(0x0002_93B8, record.wrapping_add(2))?;
    if gate != 0 {
        let flags = engine.read8(0x0002_93D0, FLAGS_29334.wrapping_add(u32::from(gate >> 3)))?;
        if (flags >> (gate & 7)) & 1 == 0 {
            return Ok(());
        }
    }

    let value = next_word & 0xFFFF;
    write(engine, 0x0002_93EC, CURRENT_29334, 2, value, &mut observe)?;
    write(engine, 0x0002_93F0, SAVED_29334, 2, value, &mut observe)
}

/// Executes `28CFC..28D78`; returns whether both entry words selected the call path.
///
/// The mode word `7DBB8` and pause word `7DBD0` must both equal two. On that path `35EC8` runs
/// before the byte read at `7DC08`; a nonzero byte adds `34A48(1, D0, 58, 80)`. `26C0C` and
/// `295FC(FF, FF, FF)` follow. `Ok(true)` means these boundaries returned successfully, not that
/// their unported callees or the complete UI frame have native implementations here.
pub fn execute_28cfc(engine: &mut impl Engine) -> Result<bool, ActorError> {
    if engine.read32(0x0002_8D04, 0x0007_DBB8)? != 2 {
        return Ok(false);
    }
    if engine.read32(0x0002_8D18, 0x0007_DBD0)? != 2 {
        return Ok(false);
    }

    engine.call(Call::Call35EC8)?;
    if engine.read8(0x0002_8D34, 0x0007_DC08)? != 0 {
        engine.call(Call::Call34A48 {
            a0: 1,
            a1: 0xD0,
            a2: 0x58,
            a3: 0x80,
        })?;
    }
    engine.call(Call::Call26C0C)?;
    engine.call(Call::Call295FC {
        red: 0xFF,
        green: 0xFF,
        blue: 0xFF,
    })?;
    Ok(true)
}

/// Executes both source calls of `59684`: `59060(7E558)`, then `59060(7EBCC)`.
///
/// A first-call failure prevents the second call. Neither callee body is implemented by this
/// component.
pub fn execute_59684(engine: &mut impl Engine) -> Result<(), ActorError> {
    engine.call(Call::Call59060 {
        pc: 0x0005_9694,
        base: 0x0007_E558,
    })?;
    engine.call(Call::Call59060 {
        pc: 0x0005_96A4,
        base: 0x0007_EBCC,
    })
}
