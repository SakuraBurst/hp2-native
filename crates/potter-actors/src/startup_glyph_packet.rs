//! Physical SPRT/DR_MODE emission of `US.GAM` `197BC..19A4C` (`usgam.o` bias `F800`).
//!
//! Font globals, mutable glyphs, packet cursors and ordering-table storage belong to one
//! [`GenericOwner`]. Stores retain source coordinates and instruction PCs rather than passing
//! through normalized frontend rectangles or semantic GP0 encoding.

use crate::ActorError;

const FONT: u32 = 0x0007_DB6C;
const GLYPHS: u32 = 0x0007_DB70;
const CURSOR_INDEX: u32 = 0x0007_DB50;
const CURSORS: u32 = 0x0007_F77C;
const TEXTURE_X: u32 = 0x0007_DCD8;
const TEXTURE_Y: u32 = 0x0007_DCDC;
const OT: u32 = 0x0007_FC00;
const LOW_24: u32 = 0x00FF_FFFF;
const HIGH_8: u32 = 0xFF00_0000;

/// The actual nested `5B1B0` glyph-cache touch made by `19838`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Touch5B1B0 {
    /// Source call instruction PC.
    pub pc: u32,
    /// Low-16-bit normalized character code in source `a0`.
    pub code: u32,
}

/// Actual owner of guest scalar storage, packet writes and the mutable glyph cache.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Reads only tag bits consumed by the source; discarded bytes may remain unknown.
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.read32(pc, address).map(|value| value & mask)
    }
    /// Executes the real cache touch on this same owner, retaining its mutations on error.
    fn call(&mut self, call: Touch5B1B0) -> Result<(), ActorError>;
}

fn glyph(code: u32, base: u32) -> u32 {
    base.wrapping_add(code.wrapping_shl(3))
}

fn get_clut(x: u32, y: u32) -> u32 {
    (y.wrapping_shl(6) | (((x as i32) >> 4) as u32 & 0x3F)) & 0xFFFF
}

fn get_tpage(tp: u32, abr: u32, x: u32, y: u32) -> u32 {
    (((tp & 3) << 7)
        | ((abr & 3) << 5)
        | ((y & 0x100) >> 4)
        | ((x & 0x3FF) >> 6)
        | ((y & 0x200) << 2))
        & 0xFFFF
}

/// Executes complete physical glyph emission `197BC..19A4C` in source operation order.
///
/// `args` contains source `a0..a3`: code, x, y and color. Only code is normalized to low 16 bits;
/// position arithmetic wraps at 32 bits and stores retain low 16 bits. The return value is the
/// final `LBU` glyph width, or zero for an out-of-range code. Space returns its width without
/// touching the cache or emitting packets. Every error is returned unchanged after the completed
/// prefix, including a failed cache call; no success or zero result is fabricated.
pub fn execute_197bc(owner: &mut impl GenericOwner, args: [u32; 4]) -> Result<u32, ActorError> {
    let font = owner.read32(0x0001_97C0, FONT)?;
    let code = args[0] & 0xFFFF;
    let count = u32::from(owner.read16(0x0001_97F0, font.wrapping_add(4))?);
    if code >= count {
        return Ok(0);
    }
    if code != 0x20 {
        let glyph_base = owner.read32(0x0001_981C, GLYPHS)?;
        let kind = owner.read8(0x0001_9828, glyph(code, glyph_base).wrapping_add(7))?;
        let mut y = args[2];
        if kind == 0x41 {
            owner.call(Touch5B1B0 {
                pc: 0x0001_9838,
                code,
            })?;
        } else if code == 0x40 {
            y = y.wrapping_sub(5);
        } else {
            y = y.wrapping_add(1);
        }

        let index = owner.read32(0x0001_9868, CURSOR_INDEX)?;
        let packet = owner.read32(0x0001_9878, CURSORS.wrapping_add(index.wrapping_shl(2)))?;
        owner.write(0x0001_9880, packet.wrapping_add(3), 1, 4)?;
        owner.write(0x0001_9888, packet.wrapping_add(4), 4, args[3])?;
        owner.write(0x0001_988C, packet.wrapping_add(7), 1, 0x64)?;

        let font = owner.read32(0x0001_9894, FONT)?;
        let glyph_base = owner.read32(0x0001_989C, GLYPHS)?;
        let texture_x = owner.read32(0x0001_98A4, TEXTURE_X)?;
        let current_glyph = glyph(code, glyph_base);
        owner.write(0x0001_98AC, packet.wrapping_add(8), 2, args[1])?;
        let baseline = u32::from(owner.read8(0x0001_98B0, font.wrapping_add(1))?);
        owner.write(
            0x0001_98BC,
            packet.wrapping_add(0x0A),
            2,
            y.wrapping_sub(baseline),
        )?;
        let width = u32::from(owner.read8(0x0001_98C0, current_glyph)?);
        owner.write(0x0001_98C8, packet.wrapping_add(0x10), 2, width)?;
        let height = u32::from(owner.read8(0x0001_98CC, current_glyph.wrapping_add(6))?);
        owner.write(0x0001_98D4, packet.wrapping_add(0x12), 2, height)?;
        let texture_u = texture_x
            .wrapping_sub((((texture_x as i32) >> 6) as u32).wrapping_shl(6))
            .wrapping_shl(2);
        let glyph_u = u32::from(owner.read8(0x0001_98E4, current_glyph.wrapping_add(2))?);
        owner.write(
            0x0001_98F0,
            packet.wrapping_add(0x0C),
            1,
            glyph_u.wrapping_add(texture_u),
        )?;

        let glyph_base = owner.read32(0x0001_98F8, GLYPHS)?;
        let texture_v = u32::from(owner.read8(0x0001_9900, TEXTURE_Y)?);
        let glyph_v = u32::from(owner.read8(0x0001_9908, glyph(code, glyph_base).wrapping_add(3))?);
        owner.write(
            0x0001_9914,
            packet.wrapping_add(0x0D),
            1,
            texture_v.wrapping_add(glyph_v),
        )?;

        let glyph_base = owner.read32(0x0001_991C, GLYPHS)?;
        let clut_x = owner.read32(0x0001_9924, TEXTURE_X)?;
        let glyph_clut =
            u32::from(owner.read8(0x0001_992C, glyph(code, glyph_base).wrapping_add(7))?);
        let clut_y = owner.read32(0x0001_9934, TEXTURE_Y)?;
        let clut = get_clut(clut_x.wrapping_sub(0x10), clut_y.wrapping_add(glyph_clut));

        let old_packet = owner.read_masked_word(0x0001_994C, packet, HIGH_8)?;
        let tpage_x = owner.read32(0x0001_9954, TEXTURE_X)?;
        let ot = owner.read32(0x0001_995C, OT)?;
        let tpage_y = owner.read32(0x0001_9964, TEXTURE_Y)?;
        owner.write(0x0001_996C, packet.wrapping_add(0x0E), 2, clut)?;
        let old_ot = owner.read_masked_word(0x0001_9980, ot, LOW_24)?;
        owner.write(
            0x0001_9990,
            packet,
            4,
            (old_packet & HIGH_8) | (old_ot & LOW_24),
        )?;
        let current_ot = owner.read_masked_word(0x0001_9994, ot, HIGH_8)?;
        owner.write(
            0x0001_99A8,
            ot,
            4,
            (current_ot & HIGH_8) | (packet & LOW_24),
        )?;

        let aligned_x = (((tpage_x as i32) >> 6) as u32).wrapping_shl(6);
        let aligned_y = (((tpage_y as i32) >> 8) as u32).wrapping_shl(8);
        let tpage = get_tpage(0, 0, aligned_x, aligned_y);
        let draw_mode = packet.wrapping_add(0x14);
        owner.write(0x0006_2AB0, draw_mode.wrapping_add(3), 1, 2)?;
        owner.write(
            0x0006_2ACC,
            draw_mode.wrapping_add(4),
            4,
            0xE100_0200 | (tpage & 0x9FF),
        )?;
        owner.write(0x0006_2B24, draw_mode.wrapping_add(8), 4, 0)?;

        let ot = owner.read32(0x0001_99CC, OT)?;
        let old_mode = owner.read_masked_word(0x0001_99D0, draw_mode, HIGH_8)?;
        let old_ot = owner.read_masked_word(0x0001_99D4, ot, LOW_24)?;
        owner.write(
            0x0001_99E4,
            draw_mode,
            4,
            (old_mode & HIGH_8) | (old_ot & LOW_24),
        )?;
        let current_ot = owner.read_masked_word(0x0001_99E8, ot, HIGH_8)?;
        owner.write(
            0x0001_99F8,
            ot,
            4,
            (current_ot & HIGH_8) | (draw_mode & LOW_24),
        )?;
        let index = owner.read32(0x0001_9A00, CURSOR_INDEX)?;
        owner.write(
            0x0001_9A10,
            CURSORS.wrapping_add(index.wrapping_shl(2)),
            4,
            packet.wrapping_add(0x20),
        )?;
    }

    let glyph_base = owner.read32(0x0001_9A1C, GLYPHS)?;
    Ok(u32::from(
        owner.read8(0x0001_9A28, glyph(code, glyph_base))?,
    ))
}

/// Executes19A50's TILE and DR_MODE packets, retaining source stores and shared OT head insertion.
/// Coordinates and dimensions retain the source's low-halfword stores; Y subtracts the font baseline.
pub fn execute_19a50(
    owner: &mut impl GenericOwner,
    [x, y, color, width, height]: [u32; 5],
    semi: bool,
) -> Result<(), ActorError> {
    let index = owner.read32(0x19A58, CURSOR_INDEX)?;
    let packet = owner.read32(0x19A7C, CURSORS.wrapping_add(index.wrapping_shl(2)))?;
    owner.write(0x19A88, packet.wrapping_add(3), 1, 3)?;
    owner.write(0x19A90, packet.wrapping_add(4), 4, color)?;
    owner.write(0x19A94, packet.wrapping_add(7), 1, 0x62)?;
    owner.write(
        0x19AA4,
        packet.wrapping_add(7),
        1,
        if semi { 0x62 } else { 0x60 },
    )?;
    let font = owner.read32(0x19AB4, FONT)?;
    owner.write(0x19ABC, packet.wrapping_add(8), 2, x)?;
    let ot = owner.read32(0x19AC4, OT)?;
    let baseline = u32::from(owner.read8(0x19AC8, font.wrapping_add(1))?);
    owner.write(0x19AD0, packet.wrapping_add(12), 2, width)?;
    owner.write(
        0x19AE0,
        packet.wrapping_add(10),
        2,
        y.wrapping_sub(baseline),
    )?;
    let tag = owner.read_masked_word(0x19AE4, packet, HIGH_8)?;
    owner.write(0x19AEC, packet.wrapping_add(14), 2, height)?;
    let old_ot = owner.read_masked_word(0x19AF0, ot, LOW_24)?;
    owner.write(0x19B00, packet, 4, tag | old_ot)?;
    let old_ot = owner.read_masked_word(0x19B08, ot, HIGH_8)?;
    owner.write(0x19B18, ot, 4, old_ot | (packet & LOW_24))?;
    let mode = packet.wrapping_add(16);
    owner.write(0x62AB0, mode.wrapping_add(3), 1, 2)?;
    owner.write(0x62ACC, mode.wrapping_add(4), 4, 0xE1000208)?;
    owner.write(0x62B24, mode.wrapping_add(8), 4, 0)?;
    let ot = owner.read32(0x19B2C, OT)?;
    let tag = owner.read_masked_word(0x19B30, mode, HIGH_8)?;
    let head = owner.read_masked_word(0x19B34, ot, LOW_24)?;
    owner.write(0x19B48, mode, 4, tag | head)?;
    let tag = owner.read_masked_word(0x19B4C, ot, HIGH_8)?;
    owner.write(0x19B5C, ot, 4, tag | (mode & LOW_24))?;
    let index = owner.read32(0x19B64, CURSOR_INDEX)?;
    owner.write(
        0x19B78,
        CURSORS.wrapping_add(index.wrapping_shl(2)),
        4,
        packet.wrapping_add(28),
    )
}
