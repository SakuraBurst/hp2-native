//! Scalar fade rectangles and ordering-table links from `29768..299A4`.
//!
//! The actual counter, packet cursors, tags and nested packet builder belong to [`Owner`]. This
//! component does not interpret the packets or substitute an implementation for `62A9C`.

use crate::ActorError;

const COUNTER: u32 = 0x0007_D14C;
const TEMP_CURSOR: u32 = 0x0007_D154;
const CURSOR_INDEX: u32 = 0x0007_DB50;
const CURSORS: u32 = 0x0007_F77C;
const OT: u32 = 0x0007_FC00;
const LOW_24: u32 = 0x00FF_FFFF;
const HIGH_8: u32 = 0xFF00_0000;

/// Nested operations outside this scalar component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Actual `62A9C` packet builder invoked at `2992C`.
    Call62A9C {
        /// Source `jal` PC.
        pc: u32,
        /// `a0..a3`, followed by the caller stack word at `sp+0x10`.
        args: [u32; 5],
    },
}

/// Owner of source reads, completed stores and the nested packet-builder boundary.
pub trait Owner {
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Reads only tag bits consumed by the immediately following source operation.
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.read32(pc, address).map(|value| value & mask)
    }

    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    /// `value` is the source register; the owner applies the store width.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;

    /// Executes one required nested call on this same owner. Its return register is not consumed.
    fn call(&mut self, call: Call) -> Result<(), ActorError>;
}

fn initial_cursor(
    owner: &mut impl Owner,
    index_pc: u32,
    cursor_pc: u32,
) -> Result<u32, ActorError> {
    let index = owner.read32(index_pc, CURSOR_INDEX)?;
    let address = CURSORS.wrapping_add(index.wrapping_shl(2));
    owner.read32(cursor_pc, address)
}

fn temp_cursor(owner: &mut impl Owner, pc: u32) -> Result<u32, ActorError> {
    owner.read32(pc, TEMP_CURSOR)
}

#[allow(clippy::too_many_arguments)]
fn link(
    owner: &mut impl Owner,
    packet: u32,
    ot: u32,
    packet_read_pc: u32,
    ot_read_pc: u32,
    packet_write_pc: u32,
    ot_reread_pc: u32,
    temp_read_pc: u32,
    ot_write_pc: u32,
) -> Result<(), ActorError> {
    let old_packet = owner.read_masked_word(packet_read_pc, packet, HIGH_8)?;
    let old_ot = owner.read_masked_word(ot_read_pc, ot, LOW_24)?;
    owner.write(
        packet_write_pc,
        packet,
        4,
        (old_packet & HIGH_8) | (old_ot & LOW_24),
    )?;
    let current_ot = owner.read_masked_word(ot_reread_pc, ot, HIGH_8)?;
    let packet = temp_cursor(owner, temp_read_pc)?;
    owner.write(
        ot_write_pc,
        ot,
        4,
        (current_ot & HIGH_8) | (packet & LOW_24),
    )
}

fn finish(
    owner: &mut impl Owner,
    temp_read_pc: u32,
    index_pc: u32,
    advance: u32,
) -> Result<(), ActorError> {
    let next = temp_cursor(owner, temp_read_pc)?.wrapping_add(advance);
    let index = owner.read32(index_pc, CURSOR_INDEX)?;
    let cursor = CURSORS.wrapping_add(index.wrapping_shl(2));
    owner.write(0x0002_9988, TEMP_CURSOR, 4, next)?;
    owner.write(0x0002_998C, cursor, 4, next)
}

fn write_at_temp(
    owner: &mut impl Owner,
    read_pc: u32,
    write_pc: u32,
    offset: u32,
    width: u8,
    value: u32,
) -> Result<(), ActorError> {
    let packet = temp_cursor(owner, read_pc)?;
    owner.write(write_pc, packet.wrapping_add(offset), width, value)
}

fn execute_opaque(owner: &mut impl Owner) -> Result<(), ActorError> {
    let packet = initial_cursor(owner, 0x0002_9794, 0x0002_97A8)?;
    owner.write(0x0002_97B0, TEMP_CURSOR, 4, packet)?;
    owner.write(0x0002_97B4, packet.wrapping_add(3), 1, 3)?;
    write_at_temp(owner, 0x0002_97B8, 0x0002_97C0, 7, 1, 0x60)?;
    write_at_temp(owner, 0x0002_97C4, 0x0002_97CC, 8, 2, 0)?;
    write_at_temp(owner, 0x0002_97D0, 0x0002_97D8, 0x0A, 2, 0)?;
    write_at_temp(owner, 0x0002_97DC, 0x0002_97E4, 0x0C, 2, 0x200)?;
    write_at_temp(owner, 0x0002_97E8, 0x0002_97F0, 0x0E, 2, 0x100)?;
    let packet = temp_cursor(owner, 0x0002_97F4)?;
    owner.write(0x0002_97FC, packet.wrapping_add(6), 1, 0)?;
    owner.write(0x0002_9800, packet.wrapping_add(5), 1, 0)?;
    owner.write(0x0002_9804, packet.wrapping_add(4), 1, 0)?;

    let packet = temp_cursor(owner, 0x0002_9808)?;
    let ot = owner.read32(0x0002_9810, OT)?;
    link(
        owner,
        packet,
        ot,
        0x0002_9814,
        0x0002_9818,
        0x0002_9828,
        0x0002_982C,
        0x0002_9830,
        0x0002_9840,
    )?;
    finish(owner, 0x0002_9844, 0x0002_984C, 0x10)
}

fn execute_semi_transparent(owner: &mut impl Owner, counter: u32) -> Result<(), ActorError> {
    let packet = initial_cursor(owner, 0x0002_986C, 0x0002_987C)?;
    owner.write(0x0002_9884, TEMP_CURSOR, 4, packet)?;
    owner.write(0x0002_9888, packet.wrapping_add(3), 1, 3)?;
    write_at_temp(owner, 0x0002_988C, 0x0002_9894, 7, 1, 0x62)?;
    write_at_temp(owner, 0x0002_9898, 0x0002_98A0, 8, 2, 0)?;
    write_at_temp(owner, 0x0002_98A4, 0x0002_98AC, 0x0A, 2, 0)?;
    write_at_temp(owner, 0x0002_98B0, 0x0002_98B8, 0x0C, 2, 0x200)?;
    write_at_temp(owner, 0x0002_98BC, 0x0002_98C4, 0x0E, 2, 0x100)?;
    let color_packet = temp_cursor(owner, 0x0002_98C8)?;
    owner.write(0x0002_98D0, color_packet.wrapping_add(6), 1, counter)?;
    owner.write(0x0002_98D4, color_packet.wrapping_add(5), 1, counter)?;
    owner.write(0x0002_98D8, color_packet.wrapping_add(4), 1, counter)?;

    let packet = temp_cursor(owner, 0x0002_98DC)?;
    let ot = owner.read32(0x0002_98E4, OT)?;
    link(
        owner,
        packet,
        ot,
        0x0002_98E8,
        0x0002_98EC,
        0x0002_98FC,
        0x0002_9900,
        0x0002_9904,
        0x0002_9914,
    )?;
    let next = temp_cursor(owner, 0x0002_9918)?.wrapping_add(0x10);
    owner.write(0x0002_9928, TEMP_CURSOR, 4, next)?;
    owner.call(Call::Call62A9C {
        pc: 0x0002_992C,
        args: [next, 0, 1, 0x148, 0],
    })?;

    let packet = temp_cursor(owner, 0x0002_9934)?;
    let ot = owner.read32(0x0002_993C, OT)?;
    link(
        owner,
        packet,
        ot,
        0x0002_9940,
        0x0002_9944,
        0x0002_9954,
        0x0002_9958,
        0x0002_995C,
        0x0002_996C,
    )?;
    finish(owner, 0x0002_9970, 0x0002_9978, 0x0C)
}

/// Executes complete `29768` through its return delay slot at `299A4`.
///
/// A signed-negative `7D14C` returns after its sole load. Values `0..=255` emit the semi-transparent
/// `0x62` rectangle and invoke `62A9C(next, 0, 1, 0x148, 0)`; values at least 256 emit the opaque
/// `0x60` rectangle without that call. The parent `2B440` does not consume `v0`, so this returns unit.
/// Every repeated cursor load and both post-call OT links occur in source order, and an error leaves
/// only the already completed owner effects in place.
pub fn execute_29768(owner: &mut impl Owner) -> Result<(), ActorError> {
    let counter = owner.read32(0x0002_9768, COUNTER)?;
    if (counter as i32) < 0 {
        return Ok(());
    }
    if counter < 0x100 {
        execute_semi_transparent(owner, counter)
    } else {
        execute_opaque(owner)
    }
}
