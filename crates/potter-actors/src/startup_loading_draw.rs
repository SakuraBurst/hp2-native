//! Loading-screen callbacks `5A4E8`, `5A3FC` and bar emitter `5A198`.
//!
//! Guest globals and every nested operation belong to one [`Owner`]. The four `5A070` bar
//! primitives and the text/GPU services remain explicit call boundaries; this module does not
//! invent their drawing implementations. Frame-counter and watchdog advancement belong to the
//! caller's actual `5A5D4` machine callback, not to this callee.

use crate::ActorError;

const ALTERNATE_FLAG: u32 = 0x0007_F778;
const CLEAR_FLAG: u32 = 0x0008_03FC;
const DISPLAY: u32 = 0x0007_CB94;
const TOGGLE: u32 = 0x0007_DCD0;
const WATCHDOG: u32 = 0x0007_DFF8;
const BAR_PROGRESS: u32 = 0x0007_DFF4;
const STRINGS: u32 = 0x0008_034C;
const LOADING_TEXT_OFFSET: u32 = 0x16C;

/// Nested operations required by the ported loading-screen helpers.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `141B8`, clearing the current ordering table.
    ClearOt141B8 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `5A070` with its four register and four stack arguments in source order.
    Call5A070 {
        /// Source `jal` PC.
        pc: u32,
        /// `a0..a3`, followed by stack words `+0x10..+0x1C`.
        args: [u32; 8],
    },
    /// `19B94`, with the string pointer resolved from the actual string table.
    DrawCentered19B94 {
        /// Source `jal` PC.
        pc: u32,
        /// Word at string-table offset `0x16C`.
        text: u32,
        /// Source `a1` vertical coordinate.
        y: u32,
        /// Source `a2`, `a3` and stack color bytes.
        rgb: [u8; 3],
        /// Source stack width argument.
        width: u32,
    },
    /// `11598`, presenting the completed loading frame.
    Present11598 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `1429C`, uploading/finishing the current text frame.
    Upload1429C {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `5E5DC(0)`, the draw-sync boundary.
    DrawSync5E5DC {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0` argument.
        mode: u32,
    },
    /// `5E948`, with the caller-owned stack rectangle represented by its four halfwords.
    MoveImage5E948 {
        /// Source `jal` PC.
        pc: u32,
        /// Rectangle `x`, `y`, `width`, `height` at source stack offset `+0x10`.
        rectangle: [u16; 4],
        /// Source `a1` destination horizontal coordinate.
        x: u32,
        /// Source `a2` destination vertical coordinate.
        y: u32,
    },
    /// `5A280`, the alternate loading-progress boundary.
    Progress5A280 {
        /// Source `jal` PC.
        pc: u32,
    },
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::ClearOt141B8 { pc }
            | Self::Call5A070 { pc, .. }
            | Self::DrawCentered19B94 { pc, .. }
            | Self::Present11598 { pc }
            | Self::Upload1429C { pc }
            | Self::DrawSync5E5DC { pc, .. }
            | Self::MoveImage5E948 { pc, .. }
            | Self::Progress5A280 { pc } => pc,
        }
    }
}

/// Actual owner of guest loads, completed stores and nested loading-screen services.
///
/// Each operation carries its original instruction PC. Errors are returned unchanged, and a
/// failed write is not a completed store. In particular, `read32(5A534, 7DFF8)` must borrow the
/// actual loading clock rather than a copied or fabricated counter.
pub trait Owner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;

    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;

    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;

    /// Executes one explicit nested operation on this same owner.
    fn call(&mut self, call: Call) -> Result<(), ActorError>;
}

fn centered(
    owner: &mut impl Owner,
    table_pc: u32,
    text_pc: u32,
    call_pc: u32,
    y: u32,
    rgb: [u8; 3],
    width: u32,
) -> Result<(), ActorError> {
    let table = owner.read32(table_pc, STRINGS)?;
    let text = owner.read32(text_pc, table.wrapping_add(LOADING_TEXT_OFFSET))?;
    owner.call(Call::DrawCentered19B94 {
        pc: call_pc,
        text,
        y,
        rgb,
        width,
    })
}

fn execute_5a198(owner: &mut impl Owner) -> Result<(), ActorError> {
    owner.call(Call::Call5A070 {
        pc: 0x0005_A1CC,
        args: [0x94, 0xCC, 0, 0xCC, 8, 14, 8, 0],
    })?;
    owner.call(Call::Call5A070 {
        pc: 0x0005_A1F4,
        args: [0x164, 0xCC, 0, 0xCC, 8, 14, 8, 1],
    })?;

    let progress = owner.read32(0x0005_A20C, BAR_PROGRESS)?;
    let shifted = progress.wrapping_shl(1);
    owner.call(Call::Call5A070 {
        pc: 0x0005_A22C,
        args: [
            shifted.wrapping_add(0x9C),
            0xCC,
            8,
            0xCC,
            0xC8u32.wrapping_sub(shifted),
            14,
            1,
            0,
        ],
    })?;

    let progress = owner.read32(0x0005_A238, BAR_PROGRESS)?;
    if progress != 0 {
        owner.call(Call::Call5A070 {
            pc: 0x0005_A264,
            args: [0x9C, 0xCC, 10, 0xCC, progress.wrapping_shl(1), 14, 1, 0],
        })?;
    }
    Ok(())
}

fn execute_5a3fc(owner: &mut impl Owner) -> Result<(), ActorError> {
    if owner.read8(0x0005_A400, CLEAR_FLAG)? != 0 {
        let display = owner.read32(0x0005_A414, DISPLAY)?;
        owner.write(0x0005_A41C, CLEAR_FLAG, 1, 0)?;
        let (rectangle, y) = if display != 0 {
            ([0, 0, 512, 256], 256)
        } else {
            ([0, 256, 512, 256], 0)
        };
        owner.call(Call::DrawSync5E5DC {
            pc: if display != 0 {
                0x0005_A43C
            } else {
                0x0005_A468
            },
            mode: 0,
        })?;
        owner.call(Call::MoveImage5E948 {
            pc: 0x0005_A47C,
            rectangle,
            x: 0,
            y,
        })?;
        owner.call(Call::DrawSync5E5DC {
            pc: 0x0005_A484,
            mode: 0,
        })?;
    }

    if owner.read32(0x0005_A490, TOGGLE)? != 0 {
        owner.write(0x0005_A4A4, TOGGLE, 4, 0)?;
        owner.call(Call::ClearOt141B8 { pc: 0x0005_A4A8 })?;
        owner.call(Call::Progress5A280 { pc: 0x0005_A4B0 })?;
        owner.call(Call::Present11598 { pc: 0x0005_A4B8 })?;
        owner.call(Call::Upload1429C { pc: 0x0005_A4C0 })?;
    } else {
        owner.write(0x0005_A4D4, TOGGLE, 4, 1)?;
    }
    Ok(())
}

/// Executes the complete `5A4E8..5A5D0` callback in source order.
///
/// A nonzero initial halfword `7F778` selects only `5A3FC`. Otherwise `7DCD0` alternates between
/// the store-only path and the drawing path. Text and bars are gated by the actual unsigned
/// watchdog value at `7DFF8`; `5A198` rereads `7DFF4` after its third nested call. All completed
/// calls and stores before an error are preserved, with no later source effect attempted.
pub fn execute_5a4e8(owner: &mut impl Owner) -> Result<(), ActorError> {
    if owner.read16(0x0005_A4EC, ALTERNATE_FLAG)? != 0 {
        return execute_5a3fc(owner);
    }

    if owner.read32(0x0005_A510, TOGGLE)? != 0 {
        owner.write(0x0005_A524, TOGGLE, 4, 0)?;
        owner.call(Call::ClearOt141B8 { pc: 0x0005_A528 })?;
        if owner.read32(0x0005_A534, WATCHDOG)? >= 4 {
            execute_5a198(owner)?;
            centered(
                owner,
                0x0005_A55C,
                0x0005_A570,
                0x0005_A574,
                200,
                [128, 128, 128],
                512,
            )?;
            centered(
                owner,
                0x0005_A588,
                0x0005_A598,
                0x0005_A59C,
                201,
                [0, 0, 0],
                514,
            )?;
        }
        owner.call(Call::Present11598 { pc: 0x0005_A5A4 })?;
        owner.call(Call::Upload1429C { pc: 0x0005_A5AC })?;
    } else {
        owner.write(0x0005_A5C0, TOGGLE, 4, 1)?;
    }
    Ok(())
}
