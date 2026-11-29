//! Scalar packet and ordering-table operations of `5A070..5A194` and `2C5C8..2C6C0`.
//!
//! The caller supplies the actual packet and ordering-table storage through [`Owner`]. This module
//! performs only the source loads and stores; it does not interpret or present either primitive.

use crate::ActorError;

const CURSOR_INDEX: u32 = 0x0007_DB50;
const CURSORS: u32 = 0x0007_F77C;
const OT: u32 = 0x0007_FC00;
const LOW_24: u32 = 0x00FF_FFFF;
const HIGH_8: u32 = 0xFF00_0000;

/// Actual owner of the scalar guest reads and completed writes used by both primitives.
pub trait Owner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;

    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Reads the bits consumed from a tag word. Partial owners may preserve unknown discarded bytes.
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.read32(pc, address).map(|value| value & mask)
    }

    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
}

fn cursor(owner: &mut impl Owner, pc: u32) -> Result<u32, ActorError> {
    let index = owner.read32(pc, CURSOR_INDEX)?;
    let address = CURSORS.wrapping_add(index.wrapping_shl(2));
    owner.read32(pc.wrapping_add(0x14), address)
}

#[allow(clippy::too_many_arguments)]
fn link(
    owner: &mut impl Owner,
    packet: u32,
    old_packet: u32,
    ot_read_pc: u32,
    packet_write_pc: u32,
    ot_reread_pc: u32,
    ot_write_pc: u32,
    ot_address: u32,
) -> Result<(), ActorError> {
    let old_ot = owner.read_masked_word(ot_read_pc, ot_address, LOW_24)?;
    owner.write(
        packet_write_pc,
        packet,
        4,
        (old_packet & HIGH_8) | (old_ot & LOW_24),
    )?;
    let current_ot = owner.read_masked_word(ot_reread_pc, ot_address, HIGH_8)?;
    owner.write(
        ot_write_pc,
        ot_address,
        4,
        (current_ot & HIGH_8) | (packet & LOW_24),
    )
}

fn finish(
    owner: &mut impl Owner,
    index_pc: u32,
    next_packet: u32,
    cursor_write_pc: u32,
) -> Result<u32, ActorError> {
    let index = owner.read32(index_pc, CURSOR_INDEX)?;
    let address = CURSORS.wrapping_add(index.wrapping_shl(2));
    owner.write(cursor_write_pc, address, 4, next_packet)?;
    Ok(address)
}

/// Executes the complete textured bar `5A070..5A194` and returns its actual `v0`.
///
/// `args` contains `a0..a3` followed by stack words `sp+10..sp+1C`. The alternate branch reverses
/// the four horizontal endpoint stores. No store targets packet offset `+0x0E`: the only texture-page store
/// is the original halfword `0x011F` at `+0x16`. The final cursor index is reloaded after both OT
/// operations, and `v0` is the resulting cursor-cell address after the source shift/add.
pub fn execute_5a070(owner: &mut impl Owner, args: [u32; 8]) -> Result<u32, ActorError> {
    let packet = cursor(owner, 0x0005_A07C)?;
    let x = args[0];
    let y = args[1];
    let u = args[2];
    let v = args[3];
    let width = args[4];
    let height = args[5];
    let u_width = args[6];

    owner.write(0x0005_A09C, packet.wrapping_add(3), 1, 9)?;
    owner.write(0x0005_A0A8, packet.wrapping_add(7), 1, 0x2C)?;
    let x_end = x.wrapping_add(width);
    let y_end = y.wrapping_add(height);
    if args[7] != 0 {
        owner.write(0x0005_A0B0, packet.wrapping_add(0x18), 2, x_end)?;
        owner.write(0x0005_A0B4, packet.wrapping_add(0x08), 2, x_end)?;
        owner.write(0x0005_A0BC, packet.wrapping_add(0x20), 2, x)?;
        owner.write(0x0005_A0C4, packet.wrapping_add(0x10), 2, x)?;
    } else {
        owner.write(0x0005_A0CC, packet.wrapping_add(0x20), 2, x_end)?;
        owner.write(0x0005_A0D0, packet.wrapping_add(0x10), 2, x_end)?;
        owner.write(0x0005_A0D8, packet.wrapping_add(0x18), 2, x)?;
        owner.write(0x0005_A0DC, packet.wrapping_add(0x08), 2, x)?;
    }
    owner.write(0x0005_A0E0, packet.wrapping_add(0x12), 2, y)?;
    owner.write(0x0005_A0E4, packet.wrapping_add(0x0A), 2, y)?;
    owner.write(0x0005_A0E8, packet.wrapping_add(0x22), 2, y_end)?;
    owner.write(0x0005_A0EC, packet.wrapping_add(0x1A), 2, y_end)?;
    owner.write(0x0005_A0F8, packet.wrapping_add(4), 1, 0x80)?;
    owner.write(0x0005_A0FC, packet.wrapping_add(5), 1, 0x80)?;
    owner.write(0x0005_A100, packet.wrapping_add(6), 1, 0x80)?;
    owner.write(0x0005_A108, packet.wrapping_add(0x16), 2, 0x011F)?;
    owner.write(0x0005_A10C, packet.wrapping_add(0x1C), 1, u)?;
    owner.write(0x0005_A110, packet.wrapping_add(0x0C), 1, u)?;
    let old_packet = owner.read_masked_word(0x0005_A118, packet, HIGH_8)?;
    owner.write(0x0005_A120, packet.wrapping_add(0x15), 1, v)?;
    owner.write(0x0005_A124, packet.wrapping_add(0x0D), 1, v)?;
    let u_end = u.wrapping_add(u_width);
    owner.write(0x0005_A12C, packet.wrapping_add(0x24), 1, u_end)?;
    owner.write(0x0005_A130, packet.wrapping_add(0x14), 1, u_end)?;
    let v_end = v.wrapping_add(height);
    owner.write(0x0005_A138, packet.wrapping_add(0x25), 1, v_end)?;
    owner.write(0x0005_A13C, packet.wrapping_add(0x1D), 1, v_end)?;
    let ot = owner.read32(0x0005_A144, OT)?;
    link(
        owner,
        packet,
        old_packet,
        0x0005_A14C,
        0x0005_A160,
        0x0005_A164,
        0x0005_A174,
        ot,
    )?;
    finish(owner, 0x0005_A17C, packet.wrapping_add(0x28), 0x0005_A194)
}

/// Executes the complete rectangle `2C5C8..2C6C0` and returns its actual `v0`.
///
/// `args` contains `a0..a3` followed by stack words `sp+10..sp+1C`. Only the `flags & 2` branch
/// reads the old opcode, ORs it with two and masks the OT selector to `flags & 1`; the other branch
/// writes primitive length five and opcode `0x28`, retaining all flag bits for the OT shift.
pub fn execute_2c5c8(owner: &mut impl Owner, args: [u32; 8]) -> Result<u32, ActorError> {
    let packet = cursor(owner, 0x0002_C5DC)?;
    let x = args[0];
    let y = args[1];
    let flags = args[7];
    let red = args[4] & 0xFF;
    let green = args[5] & 0xFF;
    let blue = args[6] & 0xFF;

    let (opcode, ot_selector) = if flags & 2 != 0 {
        let old_opcode = owner.read8(0x0002_C604, packet.wrapping_add(7))?;
        (u32::from(old_opcode) | 2, flags & 1)
    } else {
        owner.write(0x0002_C618, packet.wrapping_add(3), 1, 5)?;
        (0x28, flags)
    };
    owner.write(0x0002_C620, packet.wrapping_add(7), 1, opcode)?;

    let x_end = x.wrapping_add(args[2]);
    owner.write(0x0002_C630, packet.wrapping_add(0x14), 2, x_end)?;
    owner.write(0x0002_C634, packet.wrapping_add(0x0C), 2, x_end)?;
    let y_end = y.wrapping_sub(args[3]);
    owner.write(0x0002_C640, packet.wrapping_add(0x0E), 2, y_end)?;
    owner.write(0x0002_C644, packet.wrapping_add(0x0A), 2, y_end)?;
    owner.write(0x0002_C648, packet.wrapping_add(4), 1, red)?;
    owner.write(0x0002_C64C, packet.wrapping_add(5), 1, green)?;
    owner.write(0x0002_C650, packet.wrapping_add(6), 1, blue)?;
    let ot = owner.read32(0x0002_C658, OT)?;
    let old_packet = owner.read_masked_word(0x0002_C65C, packet, HIGH_8)?;
    owner.write(0x0002_C664, packet.wrapping_add(0x10), 2, x)?;
    owner.write(0x0002_C668, packet.wrapping_add(0x08), 2, x)?;
    owner.write(0x0002_C66C, packet.wrapping_add(0x16), 2, y)?;
    owner.write(0x0002_C670, packet.wrapping_add(0x12), 2, y)?;
    let ot_address = ot.wrapping_add(ot_selector.wrapping_shl(2));
    link(
        owner,
        packet,
        old_packet,
        0x0002_C678,
        0x0002_C68C,
        0x0002_C690,
        0x0002_C6A0,
        ot_address,
    )?;
    finish(owner, 0x0002_C6A8, packet.wrapping_add(0x18), 0x0002_C6C0)
}
