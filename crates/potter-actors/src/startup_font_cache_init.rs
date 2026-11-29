//! Physical font-cache initialization from `5B054` through the branch delay slot at `5B158`.
//!
//! The caller owns all guest-addressed scalar storage. The palette is a typed local value because
//! this bounded component has no guest stack allocation. The GPU palette suffix beginning at
//! `5B15C` remains a separate graphics-device operation.

use crate::ActorError;

const FONT: u32 = 0x0007_DB6C;
const GLYPHS: u32 = 0x0007_DB70;
const SLOTS: u32 = 0x0007_DB7C;

/// Live scalar storage consumed and mutated by the original instruction prefix.
pub trait Owner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    /// `value` is the source register; the owner applies the store width.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
}

/// Executes the cache-init prefix, stopping immediately before the palette suffix at `5B15C`.
///
/// This clears slot byte 2 ninety-six times, then stores x/ch/used/y for eight columns in each of
/// twelve rows. It then marks each live glyph byte 2 as `FF`. Slot byte 3, texture storage and dirty
/// global `7DCE0` are not touched. Every global pointer, height and count load remains at its original
/// instruction site so aliases and mutations made by an owner store have their original effects.
pub fn execute(owner: &mut impl Owner) -> Result<(), ActorError> {
    let mut local_palette = [0_u16; 16];
    if let Some(last) = local_palette.last_mut() {
        *last = 0xFFFF;
    }

    for slot in 0..96_u32 {
        let slots = owner.read32(0x0005_B080, SLOTS)?;
        let address = slots.wrapping_add(slot.wrapping_shl(3)).wrapping_add(2);
        owner.write(0x0005_B08C, address, 1, 0)?;
    }

    let mut slot = 0_u32;
    for row in 0..12_u32 {
        for column in 0..8_u32 {
            let x = column.wrapping_mul(0x18);
            let slots = owner.read32(0x0005_B0B4, SLOTS)?;
            let font = owner.read32(0x0005_B0BC, FONT)?;
            let address = slots.wrapping_add(slot.wrapping_shl(3));
            owner.write(0x0005_B0C4, address.wrapping_add(4), 2, x)?;
            let height = u32::from(owner.read8(0x0005_B0C8, font)?);
            let y = row.wrapping_mul(height);
            owner.write(0x0005_B0E0, address, 2, 0)?;
            owner.write(0x0005_B0E4, address.wrapping_add(2), 1, 0)?;
            owner.write(0x0005_B0F4, address.wrapping_add(6), 2, y)?;
            slot = slot.wrapping_add(1);
        }
    }

    let font = owner.read32(0x0005_B10C, FONT)?;
    let initial_count = owner.read16(0x0005_B114, font.wrapping_add(4))?;
    if initial_count != 0 {
        let mut glyph = 0_u32;
        loop {
            let glyphs = owner.read32(0x0005_B12C, GLYPHS)?;
            let address = glyphs.wrapping_add(glyph.wrapping_shl(3)).wrapping_add(2);
            owner.write(0x0005_B138, address, 1, 0xFF)?;
            let font = owner.read32(0x0005_B140, FONT)?;
            let count = owner.read16(0x0005_B148, font.wrapping_add(4))?;
            glyph = glyph.wrapping_add(1);
            if (glyph as i32) >= (i32::from(count)) {
                break;
            }
        }
    }

    let _ = local_palette;
    Ok(())
}
