//! Native HUD sprite primitive `2BC68..2C354` from `US.GAM` (`usgam.o` bias `F800`).
//!
//! The descriptor, globals, packet and ordering table belong to one [`GenericOwner`]. This is the
//! complete scalar/packet body used by parent `2C358`, not a MIPS interpreter or a packet fixture.

use crate::ActorError;

const GP: u32 = 0x0007_C918;
const PAGE_INDEX: u32 = 0x0007_E000;
const RECORD_TABLE: u32 = 0x0008_0358;
const OT: u32 = 0x0007_FC00;
const LOW_24: u32 = 0x00FF_FFFF;
const HIGH_8: u32 = 0xFF00_0000;

const fn gp(offset: u32) -> u32 {
    GP.wrapping_add(offset)
}

/// Actual owner of every guest read, completed write and masked packet-tag load.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes a little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Reads only bits consumed by the source; partial owners may preserve unknown other bytes.
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.read32(pc, address).map(|value| value & mask)
    }
}

fn lh(owner: &mut impl GenericOwner, pc: u32, address: u32) -> Result<u32, ActorError> {
    Ok(i32::from(owner.read16(pc, address)? as i16) as u32)
}

fn packet_cursor(owner: &mut impl GenericOwner, pc: u32) -> Result<u32, ActorError> {
    owner.read32(pc, gp(0x904))
}

fn packet_write(
    owner: &mut impl GenericOwner,
    cursor_pc: u32,
    store_pc: u32,
    offset: u32,
    width: u8,
    value: u32,
) -> Result<(), ActorError> {
    let packet = packet_cursor(owner, cursor_pc)?;
    owner.write(store_pc, packet.wrapping_add(offset), width, value)
}

fn shifted_multiply(value: u32, scale: u32) -> u32 {
    (value.wrapping_mul(scale) as i32 >> 12) as u32
}

#[allow(clippy::too_many_arguments)]
fn rotated_coordinate(
    owner: &mut impl GenericOwner,
    first_pc: u32,
    first_address: u32,
    second_pc: u32,
    second_address: u32,
    position_pc: u32,
    position_address: u32,
    cursor_pc: u32,
    store_pc: u32,
    packet_offset: u32,
    half_size: u32,
    operation: fn(u32, u32) -> u32,
) -> Result<(), ActorError> {
    let first = lh(owner, first_pc, first_address)?;
    let second = lh(owner, second_pc, second_address)?;
    let delta = shifted_multiply(operation(first, second), half_size);
    let position = u32::from(owner.read16(position_pc, position_address)?);
    packet_write(
        owner,
        cursor_pc,
        store_pc,
        packet_offset,
        2,
        position.wrapping_add(half_size).wrapping_add(delta),
    )
}

fn sub(first: u32, second: u32) -> u32 {
    first.wrapping_sub(second)
}

fn add(first: u32, second: u32) -> u32 {
    first.wrapping_add(second)
}

fn neg_sub(first: u32, second: u32) -> u32 {
    first.wrapping_neg().wrapping_sub(second)
}

fn rev_sub(first: u32, second: u32) -> u32 {
    second.wrapping_sub(first)
}

#[derive(Clone, Copy)]
struct DecrementSite {
    read_pc: u32,
    write_pc: u32,
    reload_pc: Option<u32>,
}

fn conditional_decrements(
    owner: &mut impl GenericOwner,
    initial_cursor_pc: u32,
    first_offset: u32,
    sites: [DecrementSite; 4],
) -> Result<(), ActorError> {
    let mut packet = packet_cursor(owner, initial_cursor_pc)?;
    for (index, site) in sites.into_iter().enumerate() {
        let address = packet.wrapping_add(first_offset.wrapping_add((index as u32) << 3));
        let value = owner.read8(site.read_pc, address)?;
        if value != 0 {
            owner.write(site.write_pc, address, 1, u32::from(value) - 1)?;
        }
        // The second branch targets the reload itself; the other reloads belong
        // only to their nonzero paths (2C068/2C0A0 and 2C14C/2C184).
        if (value != 0 || index == 1)
            && let Some(pc) = site.reload_pc
        {
            packet = packet_at(owner, pc)?;
        }
    }
    Ok(())
}

fn packet_at(owner: &mut impl GenericOwner, pc: u32) -> Result<u32, ActorError> {
    owner.read32(pc, gp(0x904))
}

fn unconditional_decrement(
    owner: &mut impl GenericOwner,
    cursor_pc: u32,
    read_pc: u32,
    write_pc: u32,
    offset: u32,
) -> Result<(), ActorError> {
    let packet = packet_cursor(owner, cursor_pc)?;
    let address = packet.wrapping_add(offset);
    let value = owner.read8(read_pc, address)?;
    owner.write(write_pc, address, 1, u32::from(value).wrapping_sub(1))
}

/// Executes complete sprite primitive `2BC68..2C354` in original operation order.
///
/// `args` contains source `a0..a3`; original `a1` is unused. The parent `2C358`
/// does not consume a scalar result. Signed table samples and low signed products retain wrapping
/// MIPS arithmetic, variable shifts use the low five bits, and all packet/OT cursor reads are repeated
/// at their actual instruction sites.
pub fn execute_2bc68(owner: &mut impl GenericOwner, args: [u32; 4]) -> Result<(), ActorError> {
    let descriptor = args[0];
    let shift = args[2];
    let alternate = args[3];
    let mut color = lh(owner, 0x0002_BC7C, descriptor)?.wrapping_shl(shift);
    let page = owner.read32(0x0002_BC84, PAGE_INDEX)?;
    let descriptor_record = owner.read32(0x0002_BC88, descriptor.wrapping_add(0x0C))?;
    let table = owner.read32(0x0002_BC9C, RECORD_TABLE)?;
    let mut record = table
        .wrapping_add(page.wrapping_mul(3).wrapping_shl(2))
        .wrapping_add(descriptor_record.wrapping_mul(3).wrapping_shl(2));
    let indexed = owner.read8(0x0002_BCB4, descriptor.wrapping_add(0x34))?;
    let record_index = if indexed != 0 {
        let index = owner.read8(0x0002_BCC4, descriptor.wrapping_add(5))?;
        u32::from(owner.read8(
            0x0002_BCD0,
            descriptor.wrapping_add(u32::from(index)).wrapping_add(0x37),
        )?)
    } else {
        u32::from(owner.read8(0x0002_BCDC, descriptor.wrapping_add(5))?)
    };
    record = record.wrapping_add(record_index.wrapping_mul(3).wrapping_shl(2));

    let mut u1 =
        (u32::from(owner.read8(0x0002_BCF8, record.wrapping_add(0x0A))?) + 1) & 0xFFFF_FFFE;
    let mut v1 =
        (u32::from(owner.read8(0x0002_BCFC, record.wrapping_add(0x0B))?) + 1) & 0xFFFF_FFFE;
    let mut u0 = (u32::from(owner.read8(0x0002_BD10, record)?) + 1) & 0xFFFF_FFFE;
    let mut v0 = (u32::from(owner.read8(0x0002_BD14, record.wrapping_add(1))?) + 1) & 0xFFFF_FFFE;
    if owner.read32(0x0002_BD24, gp(0xB08))? != 0 {
        let x = owner.read32(0x0002_BD34, gp(0xB0C))?;
        let y = owner.read32(0x0002_BD38, gp(0xB10))?;
        let du = owner.read32(0x0002_BD3C, gp(0xB14))?;
        let dv = owner.read32(0x0002_BD40, gp(0xB18))?;
        u1 = u1.wrapping_add(x);
        v1 = v1.wrapping_add(y);
        u0 = u0.wrapping_sub(du);
        v0 = v0.wrapping_sub(dv);
        let old_x = owner.read32(0x0002_BD54, descriptor.wrapping_add(0x14))?;
        let old_y = owner.read32(0x0002_BD58, descriptor.wrapping_add(0x18))?;
        owner.write(
            0x0002_BD64,
            descriptor.wrapping_add(0x14),
            4,
            old_x.wrapping_add(x),
        )?;
        owner.write(
            0x0002_BD68,
            descriptor.wrapping_add(0x18),
            4,
            old_y.wrapping_add(y),
        )?;
    }

    let explicit_size = owner.read32(0x0002_BD6C, gp(0xB1C))? != 0;
    let (width, height) = if explicit_size {
        (
            owner.read32(0x0002_BD84, gp(0xB20))?,
            owner.read32(0x0002_BD88, gp(0xB24))?,
        )
    } else {
        (u0.wrapping_sub(u1), v0.wrapping_sub(v1))
    };
    let rotation = owner.read32(0x0002_BD8C, gp(0xB28))?;
    if rotation == 0 {
        let packet = packet_cursor(owner, 0x0002_BD9C)?;
        let x = u32::from(owner.read16(0x0002_BDA0, descriptor.wrapping_add(0x14))?);
        owner.write(0x0002_BDA8, packet.wrapping_add(0x18), 2, x)?;
        owner.write(0x0002_BDAC, packet.wrapping_add(0x08), 2, x)?;
        let packet = packet_cursor(owner, 0x0002_BDB0)?;
        let y = u32::from(owner.read16(0x0002_BDB4, descriptor.wrapping_add(0x18))?);
        owner.write(0x0002_BDBC, packet.wrapping_add(0x12), 2, y)?;
        owner.write(0x0002_BDC0, packet.wrapping_add(0x0A), 2, y)?;
        let x = u32::from(owner.read16(0x0002_BDC4, descriptor.wrapping_add(0x14))?);
        let packet = packet_cursor(owner, 0x0002_BDC8)?;
        let end = x.wrapping_add(width);
        owner.write(0x0002_BDD0, packet.wrapping_add(0x20), 2, end)?;
        owner.write(0x0002_BDD4, packet.wrapping_add(0x10), 2, end)?;
        let y = u32::from(owner.read16(0x0002_BDD8, descriptor.wrapping_add(0x18))?);
        let packet = packet_cursor(owner, 0x0002_BDDC)?;
        let end = y.wrapping_add(height);
        owner.write(0x0002_BDE4, packet.wrapping_add(0x22), 2, end)?;
        owner.write(0x0002_BDEC, packet.wrapping_add(0x1A), 2, end)?;
    } else {
        let angle = owner.read32(0x0002_BDF0, gp(0xB2C))?;
        let table: u32 = 0x0007_18F8;
        let sine = table.wrapping_add((angle & 0x0FFF) << 1);
        let cosine = table.wrapping_add((angle.wrapping_add(0x400) & 0x0FFF) << 1);
        let half_width = width >> 1;
        let half_height = height >> 1;
        rotated_coordinate(
            owner,
            0x2BE14,
            sine,
            0x2BE18,
            cosine,
            0x2BE28,
            descriptor.wrapping_add(0x14),
            0x2BE2C,
            0x2BE40,
            0x08,
            half_width,
            sub,
        )?;
        rotated_coordinate(
            owner,
            0x2BE44,
            sine,
            0x2BE48,
            cosine,
            0x2BE58,
            descriptor.wrapping_add(0x18),
            0x2BE5C,
            0x2BE70,
            0x0A,
            half_height,
            add,
        )?;
        rotated_coordinate(
            owner,
            0x2BE74,
            cosine,
            0x2BE78,
            sine,
            0x2BE88,
            descriptor.wrapping_add(0x14),
            0x2BE8C,
            0x2BEA0,
            0x10,
            half_width,
            add,
        )?;
        rotated_coordinate(
            owner,
            0x2BEA4,
            cosine,
            0x2BEA8,
            sine,
            0x2BEB8,
            descriptor.wrapping_add(0x18),
            0x2BEBC,
            0x2BED0,
            0x12,
            half_height,
            sub,
        )?;
        rotated_coordinate(
            owner,
            0x2BED4,
            cosine,
            0x2BED8,
            sine,
            0x2BEE8,
            descriptor.wrapping_add(0x14),
            0x2BEEC,
            0x2BF00,
            0x18,
            half_width,
            neg_sub,
        )?;
        rotated_coordinate(
            owner,
            0x2BF04,
            cosine,
            0x2BF08,
            sine,
            0x2BF18,
            descriptor.wrapping_add(0x18),
            0x2BF1C,
            0x2BF30,
            0x1A,
            half_height,
            rev_sub,
        )?;
        rotated_coordinate(
            owner,
            0x2BF34,
            sine,
            0x2BF38,
            cosine,
            0x2BF48,
            descriptor.wrapping_add(0x14),
            0x2BF4C,
            0x2BF60,
            0x20,
            half_width,
            rev_sub,
        )?;
        rotated_coordinate(
            owner,
            0x2BF64,
            sine,
            0x2BF68,
            cosine,
            0x2BF78,
            descriptor.wrapping_add(0x18),
            0x2BF7C,
            0x2BF90,
            0x22,
            half_height,
            neg_sub,
        )?;
    }

    if owner.read8(0x0002_BF94, descriptor.wrapping_add(0x1D))? != 0 {
        for (load_pc, cursor_pc, store_pc, descriptor_offset, packet_offset) in [
            (0x2BFA4, 0x2BFA8, 0x2BFB0, 0x20, 4),
            (0x2BFB4, 0x2BFB8, 0x2BFC0, 0x24, 5),
            (0x2BFC4, 0x2BFC8, 0x2BFD4, 0x28, 6),
        ] {
            let value = owner.read32(load_pc, descriptor.wrapping_add(descriptor_offset))?;
            packet_write(
                owner,
                cursor_pc,
                store_pc,
                packet_offset,
                1,
                value.wrapping_shl(shift),
            )?;
        }
    } else {
        if shift != 0 && lh(owner, 0x0002_BFE0, descriptor)? as i32 >= 0x80 {
            color = 0xFF;
        }
        let packet = packet_cursor(owner, 0x0002_BFF8)?;
        owner.write(0x0002_C000, packet.wrapping_add(6), 1, color)?;
        owner.write(0x0002_C004, packet.wrapping_add(5), 1, color)?;
        owner.write(0x0002_C008, packet.wrapping_add(4), 1, color)?;
    }

    if owner.read8(0x0002_C00C, descriptor.wrapping_add(0x2E))? != 0 {
        packet_write(owner, 0x0002_C01C, 0x0002_C024, 0x0C, 1, u0)?;
        packet_write(owner, 0x0002_C028, 0x0002_C030, 0x14, 1, u1)?;
        packet_write(owner, 0x0002_C034, 0x0002_C03C, 0x1C, 1, u0)?;
        packet_write(owner, 0x0002_C040, 0x0002_C048, 0x24, 1, u1)?;
        conditional_decrements(
            owner,
            0x2C04C,
            0x0C,
            [
                DecrementSite {
                    read_pc: 0x2C054,
                    write_pc: 0x2C064,
                    reload_pc: Some(0x2C068),
                },
                DecrementSite {
                    read_pc: 0x2C070,
                    write_pc: 0x2C080,
                    reload_pc: Some(0x2C084),
                },
                DecrementSite {
                    read_pc: 0x2C08C,
                    write_pc: 0x2C09C,
                    reload_pc: Some(0x2C0A0),
                },
                DecrementSite {
                    read_pc: 0x2C0A8,
                    write_pc: 0x2C0BC,
                    reload_pc: None,
                },
            ],
        )?;
    } else {
        packet_write(owner, 0x0002_C0C0, 0x0002_C0C8, 0x0C, 1, u1)?;
        packet_write(owner, 0x0002_C0CC, 0x0002_C0D4, 0x14, 1, u0)?;
        packet_write(owner, 0x0002_C0D8, 0x0002_C0E0, 0x1C, 1, u1)?;
        packet_write(owner, 0x0002_C0E4, 0x0002_C0EC, 0x24, 1, u0)?;
    }

    if owner.read8(0x0002_C0F0, descriptor.wrapping_add(0x2F))? != 0 {
        packet_write(owner, 0x0002_C100, 0x0002_C108, 0x0D, 1, v0)?;
        packet_write(owner, 0x0002_C10C, 0x0002_C114, 0x15, 1, v0)?;
        packet_write(owner, 0x0002_C118, 0x0002_C120, 0x1D, 1, v1)?;
        packet_write(owner, 0x0002_C124, 0x0002_C12C, 0x25, 1, v1)?;
        conditional_decrements(
            owner,
            0x2C130,
            0x0D,
            [
                DecrementSite {
                    read_pc: 0x2C138,
                    write_pc: 0x2C148,
                    reload_pc: Some(0x2C14C),
                },
                DecrementSite {
                    read_pc: 0x2C154,
                    write_pc: 0x2C164,
                    reload_pc: Some(0x2C168),
                },
                DecrementSite {
                    read_pc: 0x2C170,
                    write_pc: 0x2C180,
                    reload_pc: Some(0x2C184),
                },
                DecrementSite {
                    read_pc: 0x2C18C,
                    write_pc: 0x2C1A0,
                    reload_pc: None,
                },
            ],
        )?;
    } else {
        packet_write(owner, 0x0002_C1A4, 0x0002_C1AC, 0x0D, 1, v1)?;
        packet_write(owner, 0x0002_C1B0, 0x0002_C1B8, 0x15, 1, v1)?;
        packet_write(owner, 0x0002_C1BC, 0x0002_C1C4, 0x1D, 1, v0)?;
        packet_write(owner, 0x0002_C1C8, 0x0002_C1D0, 0x25, 1, v0)?;
    }

    if owner.read32(0x0002_C1D4, gp(0xB1C))? != 0 {
        unconditional_decrement(owner, 0x2C1E4, 0x2C1EC, 0x2C1F8, 0x14)?;
        unconditional_decrement(owner, 0x2C1FC, 0x2C204, 0x2C210, 0x24)?;
    }
    if owner.read32(0x0002_C214, gp(0xB28))? != 0 {
        unconditional_decrement(owner, 0x2C224, 0x2C22C, 0x2C238, 0x1D)?;
        unconditional_decrement(owner, 0x2C23C, 0x2C244, 0x2C250, 0x25)?;
    }

    let (packet, texture) = if shift != 0 {
        packet_write(owner, 0x0002_C25C, 0x0002_C264, 0x0E, 2, 0x3FE0)?;
        let clut = owner.read16(0x0002_C268, record.wrapping_add(6))?;
        let packet = packet_cursor(owner, 0x0002_C26C)?;
        (packet, (u32::from(clut) & 0xFF9F) | 0x40)
    } else {
        let packet = packet_cursor(owner, 0x0002_C27C)?;
        let texture = owner.read16(0x0002_C280, record.wrapping_add(2))?;
        owner.write(
            0x0002_C288,
            packet.wrapping_add(0x0E),
            2,
            u32::from(texture),
        )?;
        let packet = packet_cursor(owner, 0x0002_C28C)?;
        let clut = owner.read16(0x0002_C290, record.wrapping_add(6))?;
        (packet, u32::from(clut))
    };
    owner.write(0x0002_C298, packet.wrapping_add(0x16), 2, texture)?;
    if alternate != 0 {
        packet_write(owner, 0x0002_C29C, 0x0002_C2A4, 3, 1, 9)?;
        packet_write(owner, 0x0002_C2A8, 0x0002_C2C8, 7, 1, 0x2E)?;
    } else {
        packet_write(owner, 0x0002_C2B4, 0x0002_C2BC, 3, 1, 9)?;
        packet_write(owner, 0x0002_C2C0, 0x0002_C2C8, 7, 1, 0x2C)?;
    }

    let packet = packet_cursor(owner, 0x0002_C2D8)?;
    let ot = owner.read32(0x0002_C2E0, OT)?;
    let old_packet = owner.read_masked_word(0x0002_C2E4, packet, HIGH_8)?;
    let old_ot = owner.read_masked_word(0x0002_C2E8, ot, LOW_24)?;
    owner.write(0x0002_C2F8, packet, 4, old_packet | old_ot)?;
    let current_ot = owner.read_masked_word(0x0002_C2FC, ot, HIGH_8)?;
    let packet = packet_cursor(owner, 0x0002_C300)?;
    owner.write(0x0002_C310, ot, 4, current_ot | (packet & LOW_24))?;
    let next = packet_cursor(owner, 0x0002_C314)?.wrapping_add(0x28);
    let crop = owner.read32(0x0002_C318, gp(0xB08))?;
    owner.write(0x0002_C320, gp(0x904), 4, next)?;
    if crop != 0 {
        let old_x = owner.read32(0x0002_C32C, descriptor.wrapping_add(0x14))?;
        let x = owner.read32(0x0002_C330, gp(0xB0C))?;
        let old_y = owner.read32(0x0002_C334, descriptor.wrapping_add(0x18))?;
        let y = owner.read32(0x0002_C338, gp(0xB10))?;
        owner.write(
            0x0002_C344,
            descriptor.wrapping_add(0x14),
            4,
            old_x.wrapping_add(x),
        )?;
        owner.write(
            0x0002_C348,
            descriptor.wrapping_add(0x18),
            4,
            old_y.wrapping_add(y),
        )?;
    }
    Ok(())
}
