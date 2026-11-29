//! Source helpers `2FD98..2FEB0` and `2FBB0..2FC78`.
//!
//! Scalar guest storage and nested operations belong to one [`Owner`]. The typed calls preserve
//! their source arguments and return the callee's actual `v0`; this module does not implement the
//! rectangle renderer or the service reached by `2FA08`.

use crate::ActorError;

const COUNTER: u32 = 0x0007_DC68;
const TICKS: u32 = 0x0007_FBF8;
const RECTANGLE_GATE: u32 = 0x0007_E148;
const DELAY: u32 = 0x0008_0224;
const PAUSE: u32 = 0x0007_DBD0;
const CURRENT: u32 = 0x0007_DBB8;
const ENABLED: u32 = 0x0007_E548;
const DB58: u32 = 0x0007_DB58;
const GP_908: u32 = 0x0007_D220;

/// A nested native operation required by these helpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `2C5C8` with all four argument registers and all four stack arguments in source order.
    Call2C5C8 {
        /// Source `jal` PC: `2FE64` or `2FE9C`.
        pc: u32,
        /// `a0..a3`, followed by the words at caller `sp+10..sp+1C`.
        args: [u32; 8],
    },
    /// `2FA08(127)` after the final nonzero `gp+0x908` test.
    Call2FA08 {
        /// Source `jal` PC, `2FC4C`.
        pc: u32,
        /// Source `a0` argument, always 127 on this path.
        value: u32,
    },
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Call2C5C8 { pc, .. } | Self::Call2FA08 { pc, .. } => pc,
        }
    }
}

/// Actual owner of checked scalar reads, scalar writes and nested native services.
pub trait Owner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;

    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Completes a 1- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;

    /// Executes one typed nested call on this same owner and returns its actual source `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

/// Executes the complete `2FD98..2FEB0` counter, clamp and rectangle-call helper.
///
/// The zero-argument signed early exit retains the delay-slot subtraction and therefore returns
/// `counter - 4` without storing it. After a positive-counter store, `2FDC4` skips the zero store
/// when the subtraction is negative. The nonzero path uses unsigned `ticks < 5`, then signed
/// counter comparisons with fresh loads after stores. Both rectangle calls receive eight actual
/// arguments. The second call is gated by a post-call load of `7E148 == FF` and uses a fresh
/// counter load for both its second and fourth arguments. When that gate is not `FF`, `2FE74`
/// overwrites the first callee's result with `FF`.
pub fn execute_2fd98(owner: &mut impl Owner, argument: u32) -> Result<u32, ActorError> {
    if argument == 0 {
        let counter = owner.read32(0x0002_FDAC, COUNTER)?;
        let next = counter.wrapping_sub(4);
        if (counter as i32) <= 0 {
            return Ok(next);
        }
        owner.write(0x0002_FDC0, COUNTER, 4, next)?;
        if (next as i32) >= 0 {
            owner.write(0x0002_FDD0, COUNTER, 4, 0)?;
        }
    } else {
        if owner.read32(0x0002_FDE0, TICKS)? < 5 {
            owner.write(0x0002_FDF8, COUNTER, 4, 32)?;
        }
        let counter = owner.read32(0x0002_FE00, COUNTER)?;
        if (counter as i32) < 32 {
            owner.write(0x0002_FE18, COUNTER, 4, counter.wrapping_add(4))?;
        }
        let counter = owner.read32(0x0002_FE20, COUNTER)?;
        if (counter as i32) >= 33 {
            owner.write(0x0002_FE3C, COUNTER, 4, 32)?;
        }
    }

    let counter = owner.read32(0x0002_FE4C, COUNTER)?;
    owner.call(Call::Call2C5C8 {
        pc: 0x0002_FE64,
        args: [0, 240, 512, counter.wrapping_shl(1), 0, 0, 0, 1],
    })?;
    if owner.read32(0x0002_FE70, RECTANGLE_GATE)? != 0xFF {
        return Ok(0xFF);
    }
    let counter = owner.read32(0x0002_FE84, COUNTER)?;
    owner.call(Call::Call2C5C8 {
        pc: 0x0002_FE9C,
        args: [0, counter, 512, counter, 0, 0, 0, 1],
    })
}

/// Executes the complete `2FBB0..2FC78` delay, pause and conditional-service helper.
///
/// A nonzero delay is decremented before the pause reload; nonzero pause then overwrites that byte
/// with two. Only current state two with nonzero `7E548` reaches `DB58`. Nonzero `DB58` clears
/// `7D220` directly. Otherwise a newly reloaded zero delay permits the `7D220` test: nonzero calls
/// `2FA08(127)`, while zero takes `2FC44` with delay-slot constant one, stores one at `2FC5C`, and
/// returns one. The confirmed `gp` base is `7C918`, hence `gp+0x908 = 7D220`.
pub fn execute_2fbb0(owner: &mut impl Owner) -> Result<u32, ActorError> {
    let delay = owner.read8(0x0002_FBB4, DELAY)?;
    if delay != 0 {
        owner.write(0x0002_FBCC, DELAY, 1, u32::from(delay.wrapping_sub(1)))?;
    }
    let pause = owner.read32(0x0002_FBD4, PAUSE)?;
    if pause != 0 {
        owner.write(0x0002_FBE8, DELAY, 1, 2)?;
    }
    let state = owner.read32(0x0002_FBF0, CURRENT)?;
    if state != 2 {
        return Ok(2);
    }
    let enabled = owner.read32(0x0002_FC04, ENABLED)?;
    if enabled == 0 {
        return Ok(enabled);
    }
    let db58 = owner.read32(0x0002_FC18, DB58)?;
    if db58 != 0 {
        owner.write(0x0002_FC68, GP_908, 4, 0)?;
        return Ok(db58);
    }
    let delay = owner.read8(0x0002_FC2C, DELAY)?;
    if delay != 0 {
        return Ok(u32::from(delay));
    }
    let value = owner.read32(0x0002_FC3C, GP_908)?;
    if value == 0 {
        owner.write(0x0002_FC5C, GP_908, 4, 1)?;
        return Ok(1);
    }
    owner.call(Call::Call2FA08 {
        pc: 0x0002_FC4C,
        value: 127,
    })
}
