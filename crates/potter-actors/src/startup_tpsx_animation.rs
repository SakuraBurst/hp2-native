//! TPSX texture-animation table: initialization `23D5C` and frame update `23FDC` (task 038).
//!
//! The table follows the TPSX texture records (`[0x0007CE30]`, `[0x0007CE2C]` entries). Only the
//! reached types 1/2 (V scrolling, `243F8..244D0`) and 8 (attic: a frame sequence copied into
//! texture records, `23ED0..23F98`/`246D0..249D0`) are ported. Every other type is a typed boundary at its dispatch, never a
//! skipped entry. Reads and writes go through the caller's actual owners: the loading physical span
//! during main initialization, then the World's materials/animation owners every frame.
use crate::ActorError;

/// `[gp+0x514]`: number of table entries.
pub const COUNT_ADDRESS: u32 = 0x0007_CE2C;
/// `[gp+0x518]`: first entry.
pub const TABLE_ADDRESS: u32 = 0x0007_CE30;
/// `[gp+0x51C]`: initialization request, set by the loader at `19020` and cleared at `23FD0`.
pub const INIT_FLAG_ADDRESS: u32 = 0x0007_CE34;
/// `[0x00080358]`: texture record table.
pub const TEXTURES_ADDRESS: u32 = 0x0008_0358;

/// Guest memory owner for one pass. Widths are 1, 2 or 4 bytes, little-endian.
pub trait Owner {
    /// Completed source load.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Completed source store; a failure keeps every earlier store.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
}

fn unsupported_type(pc: u32, kind: u32) -> ActorError {
    ActorError::Unsupported {
        what: format!("TPSX animation type {kind} at {pc:#x} (only types 1, 2 and 8 are ported)"),
        site: None,
    }
}

fn record(table: u32, index: u32) -> u32 {
    table.wrapping_add(index.wrapping_mul(12))
}

/// Entry stride after the type-8 handlers (`23F78..23F98`, `249B0..249D0`) and the loop's `+4`.
fn type8_next(owner: &mut impl Owner, entry: u32, pcs: [u32; 2]) -> Result<u32, ActorError> {
    let frames = owner.read(pcs[0], entry.wrapping_add(5), 1)?;
    let parity = owner.read(pcs[1], entry.wrapping_add(5), 1)?;
    let mut next = entry.wrapping_add(frames.wrapping_mul(2).wrapping_add(0x18));
    if parity & 1 != 0 {
        next = next.wrapping_add(2);
    }
    Ok(next.wrapping_add(4))
}

/// Executes `23D5C`. A zero count skips the walk; the request flag is always cleared at `23FD0`.
pub fn init_23d5c(owner: &mut impl Owner) -> Result<(), ActorError> {
    let count = owner.read(0x23D5C, COUNT_ADDRESS, 4)?;
    let mut entry = owner.read(0x23D68, TABLE_ADDRESS, 4)?;
    let mut index = 0u32;
    while index < count {
        let kind = owner.read(0x23D88, entry.wrapping_add(2), 1)?;
        if matches!(kind, 1 | 2) {
            // 23DD4/23DD8 plus the loop's delay-slot +4 at23FBC.
            entry = entry.wrapping_add(8);
            index = index.wrapping_add(1);
            if index >= owner.read(0x23FAC, COUNT_ADDRESS, 4)? {
                break;
            }
            continue;
        }
        if kind != 8 {
            return Err(unsupported_type(0x23DAC, kind));
        }
        if owner.read(0x23ED0, INIT_FLAG_ADDRESS, 4)? != 0 {
            let base = owner.read(0x23EE0, entry, 2)?;
            let table = owner.read(0x23EE8, TEXTURES_ADDRESS, 4)?;
            owner.write(
                0x23EF0,
                entry.wrapping_add(0x18),
                4,
                entry.wrapping_add(0x1C),
            )?;
            let list = owner.read(0x23EF4, entry.wrapping_add(0x18), 4)?;
            let source = record(table, base);
            let h6 = owner.read(0x23F08, source.wrapping_add(6), 2)?;
            owner.write(0x23F10, list, 2, h6)?;
            // 23F1C/23F30 reload the index and table for +2; the remaining reads use the
            // first table and index (`$5`, `$4`), exactly as the source registers do.
            let base_again = owner.read(0x23F1C, entry, 2)?;
            let table_again = owner.read(0x23F30, TEXTURES_ADDRESS, 4)?;
            let h2 = owner.read(0x23F3C, record(table_again, base_again).wrapping_add(2), 2)?;
            owner.write(0x23F44, entry.wrapping_add(0x0A), 2, h2)?;
            for (read_pc, offset, write_pc, target) in [
                (0x23F48, 0x0A, 0x23F50, 0x0C),
                (0x23F54, 0x08, 0x23F5C, 0x0E),
                (0x23F60, 0x04, 0x23F68, 0x10),
                (0x23F6C, 0x00, 0x23F74, 0x12),
            ] {
                let value = owner.read(read_pc, source.wrapping_add(offset), 2)?;
                owner.write(write_pc, entry.wrapping_add(target), 2, value)?;
            }
        }
        entry = type8_next(owner, entry, [0x23F78, 0x23F7C])?;
        index = index.wrapping_add(1);
        // 23FAC reloads the count before the next comparison.
        if index >= owner.read(0x23FAC, COUNT_ADDRESS, 4)? {
            break;
        }
    }
    owner.write(0x23FD0, INIT_FLAG_ADDRESS, 4, 0)
}

/// Executes `23FDC` for one frame. A zero count reads the table pointer and returns.
pub fn frame_23fdc(owner: &mut impl Owner) -> Result<(), ActorError> {
    let count = owner.read(0x23FDC, COUNT_ADDRESS, 4)?;
    let mut entry = owner.read(0x23FE8, TABLE_ADDRESS, 4)?;
    let mut index = 0u32;
    while index < count {
        let kind = owner.read(0x24030, entry.wrapping_add(2), 1)?;
        if matches!(kind, 1 | 2) {
            scroll_v(owner, entry)?;
            entry = entry.wrapping_add(8);
            index = index.wrapping_add(1);
            if index >= owner.read(0x24BD8, COUNT_ADDRESS, 4)? {
                break;
            }
            continue;
        }
        if kind != 8 {
            return Err(unsupported_type(0x2405C, kind));
        }
        type8_frame(owner, entry)?;
        entry = type8_next(owner, entry, [0x249B0, 0x249B0])?;
        index = index.wrapping_add(1);
        if index >= owner.read(0x24BD8, COUNT_ADDRESS, 4)? {
            break;
        }
    }
    Ok(())
}

/// `243F8..244D0`: update four V bytes per material, then the signed byte phase.
fn scroll_v(owner: &mut impl Owner, entry: u32) -> Result<(), ActorError> {
    let mut remaining = owner.read(0x243FC, entry.wrapping_add(3), 1)?;
    let base = owner.read(0x24400, entry, 2)?;
    let phase = owner.read(0x24404, entry.wrapping_add(6), 1)? as u8 as i8 as i32;
    let table = owner.read(0x24418, TEXTURES_ADDRESS, 4)?;
    let mut target = record(table, base.wrapping_add(remaining)).wrapping_add(1);
    let origin = owner.read(0x24428, entry.wrapping_add(7), 1)?;
    let extent = owner.read(0x2442C, entry.wrapping_add(4), 1)?;
    let low = origin.wrapping_add(phase as u32) & 0xFF;
    let high = origin.wrapping_add(extent).wrapping_add(phase as u32) & 0xFF;
    loop {
        for (pc, offset, value) in [
            (0x24440, 0xA, low),
            (0x24448, 4, high),
            (0x24454, 8, low),
            (0x24458, 0, high),
        ] {
            owner.write(pc, target.wrapping_add(offset), 1, value)?;
        }
        target = target.wrapping_sub(12);
        if remaining == 0 {
            break;
        }
        remaining = remaining.wrapping_sub(1);
    }
    let kind = owner.read(0x24464, entry.wrapping_add(2), 1)?;
    if kind == 1 {
        let phase = owner.read(0x24474, entry.wrapping_add(6), 1)?;
        let speed = owner.read(0x24478, entry.wrapping_add(5), 1)?;
        let next = phase.wrapping_sub(speed) & 0xFF;
        owner.write(0x24484, entry.wrapping_add(6), 1, next)?;
        if next & 0x80 != 0 {
            let extent = owner.read(0x24494, entry.wrapping_add(4), 1)?;
            owner.write(0x2449C, entry.wrapping_add(6), 1, extent)?;
        }
    } else {
        let phase = owner.read(0x244A0, entry.wrapping_add(6), 1)?;
        let speed = owner.read(0x244A4, entry.wrapping_add(5), 1)?;
        let extent = owner.read(0x244A8, entry.wrapping_add(4), 1)?;
        let next = phase.wrapping_add(speed);
        owner.write(0x244C0, entry.wrapping_add(6), 1, next & 0xFF)?;
        if (extent as i32) < next as u8 as i8 as i32 {
            owner.write(
                0x244C8,
                entry.wrapping_add(6),
                1,
                next.wrapping_sub(extent) & 0xFF,
            )?;
        }
    }
    Ok(())
}

/// `246D0..249AC`: delay, frame step (loop or ping-pong), then copy of the selected record.
fn type8_frame(owner: &mut impl Owner, entry: u32) -> Result<(), ActorError> {
    let at = |offset: u32| entry.wrapping_add(offset);
    let delay = owner.read(0x246D0, at(7), 1)?;
    if delay != 0 {
        return owner.write(0x249AC, at(7), 1, delay.wrapping_sub(1) & 0xFF);
    }
    let reload = owner.read(0x246E0, at(4), 1)?;
    let ping_pong = owner.read(0x246E4, at(8), 1)?;
    owner.write(0x246F0, at(7), 1, reload)?;
    if ping_pong != 0 {
        if owner.read(0x246F4, at(9), 1)? != 0 {
            let frame = owner.read(0x24704, at(6), 1)?;
            if frame != 0 {
                owner.write(0x24718, at(6), 1, frame.wrapping_sub(1) & 0xFF)?;
            } else {
                owner.write(0x2471C, at(6), 1, 1)?;
                owner.write(0x24724, at(9), 1, 0)?;
            }
        } else {
            let frame = owner.read(0x24728, at(6), 1)?;
            let frames = owner.read(0x2472C, at(5), 1)?;
            let next = frame.wrapping_add(1) & 0xFF;
            owner.write(0x24734, at(6), 1, next)?;
            if next == frames {
                owner.write(0x24744, at(6), 1, frame.wrapping_sub(1) & 0xFF)?;
                owner.write(0x2474C, at(9), 1, 1)?;
            }
        }
    } else {
        let frame = owner.read(0x24750, at(6), 1)?;
        let frames = owner.read(0x24754, at(5), 1)?;
        let next = frame.wrapping_add(1) & 0xFF;
        owner.write(0x2475C, at(6), 1, next)?;
        if next == frames {
            owner.write(0x2476C, at(6), 1, 0)?;
        }
    }
    let frame = owner.read(0x24770, at(6), 1)?;
    let mut remaining = owner.read(0x24774, at(3), 1)?;
    if frame != 0 {
        let base = owner.read(0x24780, entry, 2)?;
        let table = owner.read(0x24788, TEXTURES_ADDRESS, 4)?;
        let mut target = record(table, base.wrapping_add(remaining));
        let frame = owner.read(0x247A0, at(6), 1)?;
        let list = owner.read(0x247A4, at(0x18), 4)?;
        let selected = owner.read(0x247B0, list.wrapping_add(frame.wrapping_mul(2)), 2)?;
        let source = record(table, selected);
        loop {
            let value = owner.read(0x247C8, source.wrapping_add(6), 2)?;
            owner.write(0x247D0, target.wrapping_add(6), 2, value)?;
            let value = owner.read(0x247D4, source.wrapping_add(2), 2)?;
            owner.write(0x247DC, target.wrapping_add(2), 2, value)?;
            let threshold = owner.read(0x247E0, at(0x14), 1)?;
            if threshold < remaining {
                for (read_pc, from, write_pc, to) in [
                    (0x24824, 8, 0x2482C, 0x0A),
                    (0x24830, 0x0A, 0x24838, 8),
                    (0x2483C, 0, 0x24844, 4),
                    (0x24848, 4, 0x24850, 0),
                    (0x24854, 0x0B, 0x2485C, 0x0B),
                    (0x24860, 9, 0x24868, 9),
                    (0x2486C, 5, 0x24874, 5),
                    (0x24878, 1, 0x24880, 1),
                ] {
                    let value = owner.read(read_pc, source.wrapping_add(from), 1)?;
                    owner.write(write_pc, target.wrapping_add(to), 1, value)?;
                }
            } else {
                for (read_pc, from, write_pc, to) in [
                    (0x247F4, 0x0A, 0x247FC, 0x0A),
                    (0x24800, 8, 0x24808, 8),
                    (0x2480C, 4, 0x24814, 4),
                    (0x24818, 0, 0x24820, 0),
                ] {
                    let value = owner.read(read_pc, source.wrapping_add(from), 2)?;
                    owner.write(write_pc, target.wrapping_add(to), 2, value)?;
                }
            }
            target = target.wrapping_sub(12);
            if remaining == 0 {
                break;
            }
            remaining = remaining.wrapping_sub(1);
        }
    } else {
        let base = owner.read(0x248A0, entry, 2)?;
        let table = owner.read(0x248B8, TEXTURES_ADDRESS, 4)?;
        let mut target = record(table, base.wrapping_add(remaining));
        loop {
            let list = owner.read(0x248C8, at(0x18), 4)?;
            let value = owner.read(0x248D0, list, 2)?;
            owner.write(0x248D8, target.wrapping_add(6), 2, value)?;
            let value = owner.read(0x248DC, at(0x0A), 2)?;
            owner.write(0x248E4, target.wrapping_add(2), 2, value)?;
            let threshold = owner.read(0x248E8, at(0x14), 1)?;
            if threshold < remaining {
                for (read_pc, from, write_pc, to) in [
                    (0x2492C, 0x0E, 0x24934, 0x0A),
                    (0x24938, 0x0C, 0x24940, 8),
                    (0x24944, 0x12, 0x2494C, 4),
                    (0x24950, 0x10, 0x24958, 0),
                    (0x2495C, 0x0D, 0x24964, 0x0B),
                    (0x24968, 0x0F, 0x24970, 9),
                    (0x24974, 0x11, 0x2497C, 5),
                    (0x24980, 0x13, 0x24988, 1),
                ] {
                    let value = owner.read(read_pc, at(from), 1)?;
                    owner.write(write_pc, target.wrapping_add(to), 1, value)?;
                }
            } else {
                for (read_pc, from, write_pc, to) in [
                    (0x248FC, 0x0C, 0x24904, 0x0A),
                    (0x24908, 0x0E, 0x24910, 8),
                    (0x24914, 0x10, 0x2491C, 4),
                    (0x24920, 0x12, 0x24928, 0),
                ] {
                    let value = owner.read(read_pc, at(from), 2)?;
                    owner.write(write_pc, target.wrapping_add(to), 2, value)?;
                }
            }
            target = target.wrapping_sub(12);
            if remaining == 0 {
                break;
            }
            remaining = remaining.wrapping_sub(1);
        }
    }
    Ok(())
}
