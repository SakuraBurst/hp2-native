//! Source-ordered frame packet helpers `141B8..142D8`, `11598..11664` and `11474..11594`.
//!
//! Scalar guest storage and every nested operation belong to one [`GenericOwner`]. This component
//! does not replace the SDK, font, GPU or clock callees with successful no-ops. Their return values
//! are not consumed by these source functions, so [`GenericOwner::call`] explicitly returns unit.

use crate::ActorError;

const TOGGLE: u32 = 0x0007_DB50;
const DISPLAY_TOGGLE: u32 = 0x0007_CB94;
const CLEAR_OT_BASE: u32 = 0x0008_51C4;
const DRAW_OT_BASE: u32 = 0x0008_61C4;
const CURSOR_CELLS: u32 = 0x0007_F77C;
const CURSOR_INDICES: u32 = 0x0008_0330;
const CURRENT_OT: u32 = 0x0007_FC00;
const CLEAR_GATE: u32 = 0x0007_F3C4;
const CLEAR_FLAGS: u32 = 0x0007_DFC4;
const CLEAR_SPECIAL: u32 = 0x0007_F428;
const DISPLAY_ENVIRONMENTS: u32 = 0x0007_DDB0;
const DISPLAY_RECORDS: u32 = 0x0007_DDF0;
const FIRST_OT_HEADS: u32 = 0x0007_DD98;
const SECOND_OT_HEADS: u32 = 0x0007_DDD8;
const LOW_24: u32 = 0x00FF_FFFF;
const HIGH_8: u32 = 0xFF00_0000;

/// Nested operations required by the three source windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `5EA00(ot, 0x400)`, called at `141E8`.
    ClearOt5EA00 {
        /// Ordering-table base after the toggle shift and base addition.
        ot: u32,
        /// Source `a1`, always `0x400`.
        length: u32,
    },
    /// `5EC38(display)`, called at `114A8` or `115C0`.
    DisplayEnv5EC38 {
        /// Source `jal` PC.
        pc: u32,
        /// Selected display-environment pointer.
        display: u32,
    },
    /// `5E760(record, red, green, blue)`, conditionally called at `114F0`.
    Call5E760 {
        /// Selected 92-byte display record.
        record: u32,
        /// Source `a1` byte at record offset `0x19`.
        red: u8,
        /// Source `a2` byte at record offset `0x1A`.
        green: u8,
        /// Source `a3` byte at record offset `0x1B`.
        blue: u8,
    },
    /// `60EBC(0)`, called at `11488` only by ordinary present.
    VSync60EBC {
        /// Source `a0`, always zero.
        mode: u32,
    },
    /// `5B354()`, called at `142A4`; its `v0` is overwritten and never read.
    FontEnd5B354,
    /// `5EB08(ot)`, called at `142C4`; its `v0` is not read.
    DrawOt5EB08 {
        /// Source `a0`: selected draw table base minus four.
        ot: u32,
    },
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::ClearOt5EA00 { .. } => 0x0001_41E8,
            Self::DisplayEnv5EC38 { pc, .. } => pc,
            Self::Call5E760 { .. } => 0x0001_14F0,
            Self::VSync60EBC { .. } => 0x0001_1488,
            Self::FontEnd5B354 => 0x0001_42A4,
            Self::DrawOt5EB08 { .. } => 0x0001_42C4,
        }
    }
}

/// Actual owner of scalar guest storage and required nested frame operations.
///
/// A failed operation is returned unchanged. A failed write is not a completed store; operations
/// completed before the error remain on this same owner. No call result is fabricated or consumed.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;

    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;

    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Reads only tag bits consumed by the source; discarded bytes need not be initialized.
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.read32(pc, address).map(|value| value & mask)
    }

    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;

    /// Executes one required nested call on this same owner.
    fn call(&mut self, call: Call) -> Result<(), ActorError>;
}

/// Executes complete clear-OT wrapper `141B8..14298`.
///
/// The cursor-cell store at `14234` is the branch delay slot and therefore occurs for both gate
/// outcomes. The special `7F428` path retains wrapping addition, logical shifts and unsigned
/// comparison. Toggle, gate and cursor inputs are loaded after the real `5EA00` boundary.
pub fn execute_141b8(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    let toggle = owner.read32(0x0001_41CC, TOGGLE)? ^ 1;
    owner.write(0x0001_41E0, TOGGLE, 4, toggle)?;
    owner.call(Call::ClearOt5EA00 {
        ot: CLEAR_OT_BASE.wrapping_add(toggle.wrapping_shl(12)),
        length: 0x400,
    })?;

    let toggle = owner.read32(0x0001_41FC, TOGGLE)?;
    let gate = owner.read32(0x0001_4204, CLEAR_GATE)?;
    let current_ot = CLEAR_OT_BASE.wrapping_add(toggle.wrapping_shl(12));
    let cursor_index = owner.read32(
        0x0001_4220,
        CURSOR_INDICES.wrapping_add(toggle.wrapping_shl(2)),
    )?;
    owner.write(0x0001_422C, CURRENT_OT, 4, current_ot)?;
    owner.write(
        0x0001_4234,
        CURSOR_CELLS.wrapping_add(toggle.wrapping_shl(2)),
        4,
        cursor_index,
    )?;
    if gate == 0 {
        return Ok(());
    }
    if owner.read32(0x0001_423C, CLEAR_FLAGS)? & 0x800 != 0 {
        return Ok(());
    }

    let special = owner.read32(0x0001_4254, CLEAR_SPECIAL)?;
    let slot = special.wrapping_add(0xC00) >> 5;
    let word_offset = if slot < 0x101 {
        slot.wrapping_shl(2)
    } else {
        (slot >> 3).wrapping_add(0xE0).wrapping_shl(2)
    };
    let value = owner.read32(0x0001_4280, current_ot.wrapping_add(word_offset))?;
    owner.write(0x0001_4288, current_ot.wrapping_add(0xFF8), 4, value)
}

/// Executes complete font-end/draw-OT wrapper `1429C..142D8`.
///
/// `5B354` runs before the actual toggle reload. Its `v0` is not a cursor or pointer result used by
/// this wrapper; `142AC` overwrites that register, and only the selected draw-table argument reaches
/// `5EB08`.
pub fn execute_1429c(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    owner.call(Call::FontEnd5B354)?;
    let toggle = owner.read32(0x0001_42B4, TOGGLE)?;
    owner.call(Call::DrawOt5EB08 {
        ot: DRAW_OT_BASE
            .wrapping_add(toggle.wrapping_shl(12))
            .wrapping_sub(4),
    })
}

/// Executable-specific addresses consumed by the shared ordinary present leaf.
#[derive(Clone, Copy)]
pub struct PresentLayout {
    /// Current display index, display environments, draw environments, current OT,
    /// first packet heads and second packet heads, in that order.
    pub addresses: [u32; 6],
}
/// US.GAM ordinary present scalar layout.
pub const GAME_PRESENT: PresentLayout = PresentLayout {
    addresses: [
        DISPLAY_TOGGLE,
        DISPLAY_ENVIRONMENTS,
        DISPLAY_RECORDS,
        CURRENT_OT,
        FIRST_OT_HEADS,
        SECOND_OT_HEADS,
    ],
};
/// SLUS ordinary present scalar layout.
pub const SLUS_PRESENT: PresentLayout = PresentLayout {
    addresses: [0x1110A8, 0x1111E0, 0x111220, 0x1111BC, 0x1111C8, 0x111208],
};

#[allow(clippy::too_many_arguments)]
fn present_tail(
    owner: &mut impl GenericOwner,
    layout: PresentLayout,
    toggle_pc: u32,
    current_ot_pc: u32,
    first_read_pc: u32,
    tail_read_pc: u32,
    first_write_pc: u32,
    second_tail_read_pc: u32,
    tail_write_pc: u32,
    second_read_pc: u32,
    second_write_pc: u32,
    final_tail_read_pc: u32,
    final_tail_write_pc: u32,
) -> Result<(), ActorError> {
    let [display_toggle, _, _, current_ot, first_heads, second_heads] = layout.addresses;
    let toggle = owner.read32(toggle_pc, display_toggle)?;
    let ot_base = owner.read32(current_ot_pc, current_ot)?;
    let offset = toggle.wrapping_mul(3).wrapping_shl(2);
    let first = first_heads.wrapping_add(offset);
    let second = second_heads.wrapping_add(offset);
    let tail = ot_base.wrapping_add(0xFFC);

    let old_first = owner.read_masked_word(first_read_pc, first, HIGH_8)?;
    let old_tail = owner.read_masked_word(tail_read_pc, tail, LOW_24)?;
    owner.write(
        first_write_pc,
        first,
        4,
        (old_first & HIGH_8) | (old_tail & LOW_24),
    )?;
    let linked_tail = owner.read_masked_word(second_tail_read_pc, tail, HIGH_8)?;
    owner.write(
        tail_write_pc,
        tail,
        4,
        (linked_tail & HIGH_8) | (first & LOW_24),
    )?;
    let old_second = owner.read_masked_word(second_read_pc, second, HIGH_8)?;
    owner.write(
        second_write_pc,
        second,
        4,
        (old_second & HIGH_8) | (first & LOW_24),
    )?;
    let final_tail = owner.read_masked_word(final_tail_read_pc, tail, HIGH_8)?;
    owner.write(
        final_tail_write_pc,
        tail,
        4,
        (final_tail & HIGH_8) | (second & LOW_24),
    )
}

/// Executes complete loading present `11598..11664`, which has no `VSync` call.
///
/// The new toggle selects `5EC38`; the toggle and `7FC00` are then reloaded. All four linked-list
/// stores retain their original masks, source PCs and read-after-write ordering.
pub fn execute_11598(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    let toggle = owner.read32(0x0001_159C, DISPLAY_TOGGLE)? ^ 1;
    owner.write(0x0001_15BC, DISPLAY_TOGGLE, 4, toggle)?;
    owner.call(Call::DisplayEnv5EC38 {
        pc: 0x0001_15C0,
        display: DISPLAY_ENVIRONMENTS.wrapping_add(toggle.wrapping_mul(20)),
    })?;
    present_tail(
        owner,
        GAME_PRESENT,
        0x0001_15DC,
        0x0001_15E4,
        0x0001_15F8,
        0x0001_15FC,
        0x0001_160C,
        0x0001_161C,
        0x0001_162C,
        0x0001_1630,
        0x0001_1640,
        0x0001_1644,
        0x0001_1654,
    )
}

/// Executes complete ordinary present `11474..11594` in original order.
///
/// `VSync(0)` follows the toggle store. Display selection reloads toggle after that clock boundary;
/// the optional `5E760` uses a freshly selected 92-byte record and its three unsigned color bytes.
/// The linked-list tail then reloads toggle and `7FC00` again, including after caller mutations.
pub fn execute_11474(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    present_before_wait(owner, GAME_PRESENT)?;
    owner.call(Call::VSync60EBC { mode: 0 })?;
    present_after_wait(owner, GAME_PRESENT)
}
/// Runs11474 through the toggle store immediately before its source VSync.
/// A resumable executable yields to its physical clock after this completed prefix.
pub fn present_before_wait(
    owner: &mut impl GenericOwner,
    layout: PresentLayout,
) -> Result<(), ActorError> {
    let toggle = owner.read32(0x11478, layout.addresses[0])? ^ 1;
    owner.write(0x11484, layout.addresses[0], 4, toggle)
}
/// Continues11474 after its physical VSync, reloading the live display index.
pub fn present_after_wait(
    owner: &mut impl GenericOwner,
    layout: PresentLayout,
) -> Result<(), ActorError> {
    let [toggle, environments, records, _, _, _] = layout.addresses;
    let display_toggle = owner.read32(0x0001_1490, toggle)?;
    owner.call(Call::DisplayEnv5EC38 {
        pc: 0x0001_14A8,
        display: environments.wrapping_add(display_toggle.wrapping_mul(20)),
    })?;
    let record_toggle = owner.read32(0x0001_14B0, toggle)?;
    let record = records.wrapping_add(record_toggle.wrapping_mul(92));
    if owner.read8(0x0001_14D4, record.wrapping_add(0x18))? != 0 {
        let red = owner.read8(0x0001_14E4, record.wrapping_add(0x19))?;
        let green = owner.read8(0x0001_14E8, record.wrapping_add(0x1A))?;
        let blue = owner.read8(0x0001_14EC, record.wrapping_add(0x1B))?;
        owner.call(Call::Call5E760 {
            record,
            red,
            green,
            blue,
        })?;
    }
    present_tail(
        owner,
        layout,
        0x0001_150C,
        0x0001_1514,
        0x0001_1528,
        0x0001_152C,
        0x0001_153C,
        0x0001_154C,
        0x0001_155C,
        0x0001_1560,
        0x0001_1570,
        0x0001_1574,
        0x0001_1584,
    )
}
