//! Reached card-present35EC8/35610 callbacks; all state transitions retain source writers.
use super::*;
use crate::memcard::Request as R;
mod unformatted;
fn card(o: &mut impl Owner, r: R) -> Result<u32, ActorError> {
    o.call(Call::Card(r))
}
fn state(o: &mut impl Owner, pc: u32, v: u32) -> Result<(), ActorError> {
    o.write(pc, 0x7F454, 4, v)
}
pub(crate) fn reset_slot(o: &mut impl Owner) -> Result<(), ActorError> {
    o.write(0x34CDC, 0x802B0, 4, u32::MAX)?;
    o.write(0x34CE4, 0x7F1CC, 1, 0)
}
pub(crate) fn slot_select(o: &mut impl Owner, enabled: bool) -> Result<(), ActorError> {
    if o.read(0x37FE8, 0x802B0, 4)? == u32::MAX {
        o.write(0x38000, 0x802B0, 4, 0)?;
    }
    let edges = o.read(0x38008, 0x7DFBC, 4)?;
    if edges & 0x4000 != 0 || !enabled {
        return Ok(());
    }
    let slot = o.read(0x38030, 0x802B0, 4)?;
    if edges & 0x80 != 0 && slot != 0 {
        o.write(0x38058, 0x802B0, 4, slot.wrapping_sub(1))?;
        sound(o, [0x38064, 0x3806C, 0x380E4], 0)?;
    } else if edges & 0x20 != 0 && slot < 2 {
        o.write(0x380C0, 0x802B0, 4, slot + 1)?;
        sound(o, [0x380CC, 0x380D8, 0x380E4], 0)?;
    }
    Ok(())
}
fn checksum(o: &mut impl Owner, slot: u32) -> Result<u32, ActorError> {
    let base = 0x83140 + slot * 0x680;
    let mut sum = 0u32;
    for i in 0..0x67C {
        sum = sum.wrapping_add(o.read(0x34C74, base + i, 1)?);
    }
    Ok(sum)
}
fn total_checksum(o: &mut impl Owner) -> Result<u32, ActorError> {
    let mut sum = 0u32;
    for i in 0..3 {
        sum = sum.wrapping_add(checksum(o, i)?);
    }
    Ok(sum)
}
fn to_slots(o: &mut impl Owner, new: u32) -> Result<(), ActorError> {
    o.write(0x34CFC, 0x7DB9C, 1, new)?;
    state(o, 0x34D08, 5)?;
    slot_select(o, false)
}
fn analyze_result(o: &mut impl Owner, result: u32) -> Result<(), ActorError> {
    if o.read(0x34FD4, 0x7DB8C, 4)? != 0 || o.read(0x35004, 0x7DB90, 4)? != 0 {
        return Ok(());
    }
    if result == 4 {
        let s = o.read(0x35490, 0x7F454, 4)?;
        if s != 14 && s != 7 {
            o.write(0x354AC, 0x7DC04, 4, 0)?;
            o.write(0x354B4, 0x7DBE0, 4, 0)?;
            state(o, 0x354BC, 7)?;
        }
        return Ok(());
    }
    if !matches!(result, 0 | 3) {
        return Err(unsupported(format!("34FD0 card result {result:#x}")));
    }
    card(
        o,
        R::Directory {
            destination: 0x7F484,
            count: 0x7DBF8,
        },
    )?;
    let count = o.read(0x350C0, 0x7DBF8, 4)?;
    let mut size = 0u32;
    o.write(0x350C8, 0x7DBF4, 4, 0)?;
    for i in 0..count {
        let base = 0x7F484 + i * 40;
        size = size.wrapping_add(o.read(0x350EC, base + 24, 4)?);
        let mut equal = true;
        for j in 0..12 {
            equal &= o.read(0x350F4, base + j, 1)? == o.read(0x350F4, 0x7D6B0 + j, 1)?;
        }
        o.write(
            if equal { 0x3510C } else { 0x35118 },
            base + 20,
            4,
            if equal { 1 } else { 2 },
        )?;
        if equal {
            o.write(0x35108, 0x7DBF4, 4, 1)?;
            o.write(0x35114, 0x7E08C, 4, i)?;
        }
    }
    if o.read(0x35138, 0x80208, 4)? == 15 {
        o.write(0x35154, 0x7DB94, 4, 0)?;
        if o.read(0x3514C, 0x7DBF4, 4)? == 0 {
            create_delay(o)?;
            return Ok(());
        }
    }
    let found = o.read(0x35174, 0x7DBF4, 4)?;
    if found != 0 && (o.read(0x35188, 0x7DB98, 4)? != 0 || result == 3) {
        let i = o.read(0x351B0, 0x7E08C, 4)?;
        o.write(0x351CC, 0x7F484 + i * 40 + 20, 4, 0)?;
        o.write(0x351E0, 0x7DB98, 4, 0)?;
        card(
            o,
            R::Open {
                name: 0x7F484 + i * 40,
                mode: 1,
            },
        )?;
        for slot in 0..3 {
            let offset = o.read(0x35210, 0x7DBEC, 4)? + slot * 0x680;
            card(
                o,
                R::Transfer {
                    buffer: 0x83140 + slot * 0x680,
                    offset,
                    len: 0x680,
                    write: false,
                },
            )?;
            o.call(Call::CardSync(0))?;
        }
        card(o, R::Close)?;
    }
    for i in count..15 {
        o.write(0x35270, 0x7F484 + i * 40 + 20, 4, 0)?;
    }
    if found != 0 {
        if o.read(0x3529C, 0x7F454, 4)? == 0 {
            for i in 0..3 {
                if checksum(o, i)? != o.read(0x352C0, 0x837BC + i * 0x680, 4)? {
                    return Err(unsupported("34FD0 corrupt save slot"));
                }
            }
            if o.read(0x35318, 0x7DBA0, 4)? == 0 {
                let old = o.read(0x3532C, 0x851C0, 4)?;
                if old != 0 && total_checksum(o)? != old {
                    o.write(0x35358, 0x7DBE4, 4, 0)?;
                    state(o, 0x354B8, 33)?;
                    return Ok(());
                }
            }
            if o.read(0x35368, 0x7DBA0, 4)? == 0 {
                o.write(0x353A0, 0x7DBE4, 4, 0)?;
                to_slots(o, 0)?;
            } else if o.read(0x3537C, 0x7DBB8, 4)? == 5 {
                let slot = o.read(0x34D2C, 0x802B0, 4)?;
                if slot == u32::MAX || o.read(0x34D40, 0x7F1CC, 1)? == 0 {
                    to_slots(o, 0)?;
                } else if o.read(0x34D64, 0x7E124, 1)? != 0 {
                    if o.read(0x34E0C, 0x83140 + slot * 0x680, 1)? != 0 {
                        state(o, 0x34E20, 22)?;
                        o.write(0x34E2C, 0x7DC74, 4, 40)?;
                    } else {
                        return Err(unsupported("34E38 empty load slot"));
                    }
                } else if o.read(0x34D90, 0x83140 + slot * 0x680, 1)? != 0 {
                    state(o, 0x34DAC, 4)?;
                } else {
                    o.call(Call::ResetCurrent(slot))?;
                    if o.read(0x34DC4, 0x7DBA4, 4)? == 0 {
                        o.call(Call::ProgressReset)?;
                    }
                    state(o, 0x34DE4, 15)?;
                }
            } else {
                to_slots(o, 0)?;
            }
        }
    } else {
        o.write(0x353C0, 0x7DB98, 4, 1)?;
        let current = o.read(0x353B8, 0x7F454, 4)?;
        if !matches!(current, 12 | 14) {
            if current != 6 {
                o.write(0x353E4, 0x7DBE8, 4, 0)?;
            }
            state(o, 0x353EC, 6)?;
        }
    }
    o.write(0x353F8, 0x7DBF0, 4, size >> 13)?;
    if size >> 13 >= 15 && found == 0 {
        return Err(unsupported("34FD0 full card"));
    }
    Ok(())
}
fn exist_result(o: &mut impl Owner, result: u32) -> Result<(), ActorError> {
    if o.read(0x354E8, 0x7DB8C, 4)? != 0 || o.read(0x354FC, 0x7DB90, 4)? != 0 {
        return Ok(());
    }
    if o.read(0x35510, 0x7DB94, 4)? != 0 && result != 0 {
        return Err(unsupported("354E4 card removed while busy"));
    }
    if result == 0 && o.read(0x3555C, 0x7DB80, 4)? != 0 {
        return Ok(());
    }
    if result == 1 {
        o.write(0x35580, 0x7DBF8, 4, 0)?;
        if o.read(0x35578, 0x7F454, 4)? != 1 {
            state(o, 0x35590, 1)?;
            o.write(0x35598, 0x7DBE0, 4, 0)?;
        }
        return Ok(());
    }
    if result == 2 {
        return Err(unsupported("354E4 invalid card"));
    }
    if result != 0 {
        o.write(0x355E0, 0x7DBF8, 4, 0)?;
        state(o, 0x355E8, 0)?;
    }
    card(o, R::Accept)?;
    o.write(0x355FC, 0x7D680, 4, 0x34FD0)
}
pub(crate) fn poll(o: &mut impl Owner) -> Result<(), ActorError> {
    if o.read(0x35614, 0x7DB58, 4)? != 0 && o.read(0x35628, 0x7DBD0, 4)? != 2 {
        return Ok(());
    }
    if matches!(
        o.read(0x38F80, 0x7F454, 4)?,
        1 | 2 | 6 | 7 | 8 | 10 | 11 | 12 | 14 | 24 | 27 | 28 | 29 | 30 | 33 | 35 | 36
    ) {
        reset_slot(o)?;
    }
    match o.call(Call::CardSync(1))? as i32 {
        1 => {
            let callback = o.read(0x35660, 0x7D680, 4)?;
            if callback != 0 {
                let result = card(o, R::Result)?;
                match callback {
                    0x354E4 => exist_result(o, result)?,
                    0x34FD0 => analyze_result(o, result)?,
                    _ => return Err(unsupported(format!("35610 callback {callback:#x}"))),
                }
            }
        }
        -1 => {
            card(o, R::Exist)?;
            o.write(0x3569C, 0x7D680, 4, 0x354E4)?;
        }
        _ => {}
    }
    Ok(())
}
fn create_delay(o: &mut impl Owner) -> Result<(), ActorError> {
    state(o, 0x38AFC, 29)?;
    o.write(0x38B08, 0x7DC74, 4, 20)
}
pub(super) fn confirm(o: &mut impl Owner, state_value: u32) -> Result<u32, ActorError> {
    match state_value {
        0 | 7 | 8 | 10 | 11 | 13 | 15..=19 | 22 | 23 | 25 | 29 | 30 => Ok(0),
        1 | 2 | 12 | 14 => {
            if state_value == 2 {
                o.write(0x3570C, 0x7DC74, 4, 0)?;
            }
            reset_slot(o)?;
            sound(o, [0x35730, 0x3573C, 0x35748], 1)?;
            if o.read(0x35764, 0x7DBE0, 4)? == 0 {
                Ok(2)
            } else if o.read(0x35778, 0x7DBA0, 4)? == 0 {
                Ok(3)
            } else {
                menu::reset_arguments_27904(o)?;
                Ok(3)
            }
        }
        4 => {
            if o.read(0x35B60, 0x7DBE4, 4)? != 0 {
                sound(o, [0x35B84, 0x35B90, 0x35B9C], 1)?;
                if o.read(0x35BB8, 0x7DBA0, 4)? != 0 {
                    let slot = o.read(0x35BCC, 0x802B0, 4)?;
                    o.call(Call::ResetCurrent(slot))?;
                    if o.read(0x35BDC, 0x7DBA4, 4)? == 0 {
                        o.call(Call::ProgressReset)?;
                    }
                }
                slot_select(o, false)?;
                if o.read(0x35C00, 0x7DBA4, 4)? != 0 {
                    return Err(unsupported("35C10 T1L3 overwrite"));
                }
                state(o, 0x35AC0, 15)?;
                Ok(0)
            } else {
                sound(o, [0x35C60, 0x35C6C, 0x35C78], 1)?;
                o.write(0x35C98, 0x802B0, 4, u32::MAX)?;
                o.write(0x35CA0, 0x7F1CC, 1, 0)?;
                Ok(2)
            }
        }
        6 => {
            sound(o, [0x35E38, 0x35E44, 0x35E50], 1)?;
            if o.read(0x35E6C, 0x7DBE8, 4)? != 0 {
                create_delay(o)?;
            } else {
                // 35E8C..35EB0: declining the new save returns to the unformatted/no-save dialog 14;
                // the choice cursor is reset only when entering it from another state.
                if o.read(0x35E90, 0x7F454, 4)? != 14 {
                    o.write(0x35EA4, 0x7DBE0, 4, 0)?;
                }
                state(o, 0x35EAC, 14)?;
            }
            Ok(0)
        }
        5 => {
            o.write(0x35CC8, 0x7E484, 4, 9)?;
            o.write(0x35CD4, 0x7E492, 2, u32::MAX)?;
            o.write(0x35CE0, 0x7F1CC, 1, 1)?;
            o.write(0x35CE8, 0x7E494, 4, 127)?;
            o.call(Call::SoundSelect(1))?;
            o.call(Call::SoundPlay)?;
            let new = o.read(0x35D04, 0x7DBA0, 4)?;
            o.write(0x35D0C, 0x7F1D8, 1, 1)?;
            if new == 0 {
                let slot = o.read(0x35D48, 0x802B0, 4)?;
                let occupied = o.read(0x35D68, 0x83140 + slot * 0x680, 1)? != 0;
                if occupied && o.read(0x35D7C, 0x80210, 1)? == 0 {
                    o.write(0x35DD8, 0x7DBE4, 4, 0)?;
                    state(o, 0x35DE0, 4)?;
                } else {
                    o.write(0x35D98, 0x7DBE4, 4, 0)?;
                    if occupied && o.read(0x35D90, 0x7DBA4, 4)? != 0 {
                        return Err(unsupported("35DAC in-game T1L3 load"));
                    }
                    state(o, 0x35AC0, 15)?;
                }
                return Ok(0);
            }
            o.call(Call::ProgressReset)?;
            let slot = o.read(0x3925C, 0x802B0, 4)?;
            if slot != u32::MAX && o.read(0x3928C, 0x83140 + slot * 0x680, 1)? != 0 {
                occupied_progress(o, slot)?;
            }
            Ok(if o.read(0x35D2C, 0x7DB9C, 1)? != 0 {
                3
            } else {
                2
            })
        }
        _ => Err(unsupported(format!("356B0 state {state_value:#x}"))),
    }
}
/// Execute38694 on the live card header and source glyph tables.
pub fn header(o: &mut impl Owner) -> Result<(), ActorError> {
    for (pc, a, w, v) in [
        (0x386AC, 0x82F40, 1, 0x53),
        (0x386BC, 0x82F41, 1, 0x43),
        (0x386C4, 0x82F43, 1, 1),
        (0x386CC, 0x82F42, 1, 0x11),
    ] {
        o.write(pc, a, w, v)?;
    }
    for i in 0..32 {
        o.write(0x386D0, 0x82F44 + i * 2, 2, 0)?;
    }
    for i in 0..28 {
        o.write(0x386F4, 0x82F84 + i, 1, 0)?;
    }
    let language = o.read(0x387AC, 0x802D0, 4)?;
    let suffix = match language {
        0 => "CoS",
        1 => "CDS",
        2 => "CS",
        _ => "",
    };
    for (i, c) in format!("HARRY POTTER {suffix}").bytes().enumerate() {
        let (group, adjust) = match c {
            b' '..=b'/' => (0, 1),
            b'0'..=b'9' => (0, 0),
            b':'..=b'@' => (0, 11),
            b'A'..=b'Z' => (1, 0),
            b'['..=b'`' => (0, 37),
            b'a'..=b'z' => (2, 0),
            _ => (0, 63),
        };
        let sjis = if adjust != 0 {
            o.read(
                0x16B58,
                0x6FDC4 + u32::from(c).wrapping_sub(adjust + 31) * 2,
                2,
            )?
        } else {
            let base = 0x7CCBC + group * 4;
            o.read(0x16B78, base, 2)?
                .wrapping_add(u32::from(c))
                .wrapping_sub(o.read(0x16B7C, base + 2, 2)?)
        };
        let swapped = ((sjis & 255) << 8) | (sjis >> 8);
        o.write(0x38720, 0x82F44 + i as u32 * 2, 2, swapped)?;
    }
    for i in 0..16 {
        let v = o.read(0x3883C, 0x6FFDC + i * 2, 2)?;
        o.write(0x38848, 0x82FA0 + i * 2, 2, v)?;
    }
    for i in 0..384 {
        let v = o.read(0x38874, 0x6FFFC + i, 1)?;
        o.write(0x3887C, 0x82FC0 + i, 1, v)?;
    }
    Ok(())
}

fn game_card_text(o: &mut impl Owner) -> Result<(), ActorError> {
    match o.read(0x17074, 0x80208, 4)? {
        3 => {
            if o.read(0x170C0, 0x7DBA0, 4)? != 0 {
                text(o, 0x170D4, 0x170DC, 0x17C, 80)?;
            }
        }
        7 | 13 => {
            if o.read(0x170EC, 0x7DBA0, 4)? != 0 {
                for (pc, off, y) in [
                    (0x17108, 0x200, 80),
                    (0x17120, 0x214, 120),
                    (0x17138, 0x218, 140),
                ] {
                    text(o, pc - 8, pc, off, y)?;
                }
            }
        }
        9 if o.read(0x17148, 0x7DBA0, 4)? != 0 => {
            text(o, 0x1715C, 0x17164, 0x200, 80)?;
            text(o, 0x17174, 0x1717C, 0x24C, 120)?;
        }
        _ => {}
    }
    Ok(())
}
fn save_to_slot(o: &mut impl Owner) -> Result<(), ActorError> {
    //27948 calls24D84 before deciding whether to retain the previous saved-entry tuple.
    let packed = o.read(0x27960, 0x844C0, 4)? & 0xFFFF00;
    if packed != 0x100 && !super::query_24d84(o)? {
        let t = o.read(0x27988, 0x844C1, 1)?;
        let l = o.read(0x2798C, 0x844C2, 1)?;
        let m = o.read(0x27990, 0x844C4, 1)?;
        let c = o.read(0x27994, 0x844C3, 1)?;
        for (pc, a, v) in [
            (0x27998, 0x844CA, t),
            (0x2799C, 0x844CB, l),
            (0x279A0, 0x844CC, m),
            (0x279A4, 0x844CD, c),
        ] {
            o.write(pc, a, 1, v)?;
        }
    }
    let slot = o.read(0x38604, 0x802B0, 4)?;
    if slot >= 3 {
        return Err(unsupported("385E4 invalid slot"));
    }
    let destination = 0x83140 + slot * 0x680;
    for i in (0..0x680).step_by(16) {
        let mut words = [0; 4];
        for (j, v) in words.iter_mut().enumerate() {
            *v = o.read(0x38628 + j as u32 * 4, 0x844C0 + i + j as u32 * 4, 4)?;
        }
        for (j, v) in words.into_iter().enumerate() {
            o.write(0x38638 + j as u32 * 4, destination + i + j as u32 * 4, 4, v)?;
        }
    }
    o.write(0x38680, destination, 1, 1)
}
fn file_is_ready(o: &mut impl Owner) -> Result<bool, ActorError> {
    poll(o)?;
    o.call(Call::CardSync(0))?;
    if !matches!(o.read(0x171C0, 0x80208, 4)?, 3 | 4) {
        return Ok(false);
    }
    let result = card(
        o,
        R::Open {
            name: 0x7CCC8,
            mode: 1,
        },
    )?;
    card(o, R::Close)?;
    Ok(result == 0)
}
fn write_slot(o: &mut impl Owner) -> Result<u32, ActorError> {
    poll(o)?;
    o.call(Call::CardSync(0))?;
    if !matches!(o.read(0x17274, 0x80208, 4)?, 3 | 4) {
        return Err(unsupported("17250 card is not ready"));
    }
    if o.read(0x17290, 0x7DBF4, 4)? == 0 {
        return Err(unsupported("17250 record missing"));
    }
    o.call(Call::CardSync(0))?;
    card(
        o,
        R::Open {
            name: 0x7CCC8,
            mode: 0,
        },
    )?;
    save_to_slot(o)?;
    let slot = o.read(0x172EC, 0x802B0, 4)?;
    let sum = checksum(o, slot)?;
    let offset = o.read(0x17310, 0x7DBEC, 4)? + slot * 0x680;
    o.write(0x1733C, 0x837BC + slot * 0x680, 4, sum)?;
    card(
        o,
        R::Transfer {
            buffer: 0x83140 + slot * 0x680,
            offset,
            len: 0x680,
            write: true,
        },
    )?;
    o.call(Call::CardSync(0))?;
    let result = card(o, R::Result)?;
    card(o, R::Close)?;
    if result != 0 {
        return Err(unsupported(format!("17250 transfer result {result:#x}")));
    }
    o.write(0x1736C, 0x80208, 4, 9)?;
    o.write(0x17378, 0x7DBFC, 4, 200)?;
    Ok(0)
}
pub(crate) fn selected_progress(o: &mut impl Owner) -> Result<(), ActorError> {
    let slot = o.read(0x3925C, 0x802B0, 4)?;
    if slot != u32::MAX
        && o.read(
            0x3928C,
            0x83140u32.wrapping_add(slot.wrapping_mul(0x680)),
            1,
        )? != 0
    {
        occupied_progress(o, slot)?;
    }
    Ok(())
}
fn occupied_progress(o: &mut impl Owner, slot: u32) -> Result<(), ActorError> {
    let base = 0x83140 + slot * 0x680;
    if o.read(0x392A0, base + 0x256, 1)? & 0x20 == 0 {
        return Ok(());
    }
    for i in 0..6 {
        let source = o.read(0x392EC, base + 0x5D1 + i, 1)?;
        if o.read(0x392F0, 0x7E0A4 + i, 1)? < source {
            o.write(0x39304, 0x7E0A4 + i, 1, source)?;
        }
        let source = o.read(0x39330, base + 0x5A4 + i * 4, 4)?;
        if source != 0 {
            let current = o.read(0x39340, 0x84A64 + i * 4, 4)?;
            if current == 0 || (source as i32) < (current as i32) {
                o.write(0x39358, 0x84A64 + i * 4, 4, source)?;
            }
        }
    }
    o.call(Call::Unlock)?;
    Ok(())
}
fn load_current(o: &mut impl Owner) -> Result<(), ActorError> {
    let slot = o.read(0x384A8, 0x802B0, 4)?;
    if slot >= 3 {
        return Err(unsupported("38498 invalid slot"));
    }
    for (from, to, read, write) in [
        (0x83140 + slot * 0x680, 0x844C0, 0x384D8, 0x384E8),
        (0x844C0, 0x84B40, 0x38518, 0x38528),
    ] {
        for offset in (0..0x680).step_by(16) {
            let mut words = [0; 4];
            for (j, v) in words.iter_mut().enumerate() {
                *v = o.read(read + j as u32 * 4, from + offset + j as u32 * 4, 4)?;
            }
            for (j, v) in words.into_iter().enumerate() {
                o.write(write + j as u32 * 4, to + offset + j as u32 * 4, 4, v)?;
            }
        }
    }
    let team = o.read(0x279C0, 0x844CA, 1)?;
    let level = o.read(0x279C4, 0x844CB, 1)?;
    let map = o.read(0x279C8, 0x844CC, 1)?;
    let character = o.read(0x279CC, 0x844CD, 1)?;
    let old_map = o.read(0x279D0, 0x844CC, 1)?;
    for (pc, a, w, v) in [
        (0x279D4, 0x844C1, 1, team),
        (0x279D8, 0x844C2, 1, level),
        (0x279DC, 0x844C4, 2, map),
        (0x279E0, 0x844C3, 1, character),
        (0x279E4, 0x844C6, 1, team),
        (0x279E8, 0x844C7, 1, level),
        (0x279EC, 0x844C8, 1, old_map),
        (0x279F4, 0x844C9, 1, character),
    ] {
        o.write(pc, a, w, v)?;
    }
    let volume = o.read(0x38554, 0x844D6, 1)? as u8 as i8 as i32 as u32;
    let pair = o.read(0x38558, 0x84AFC, 2)?;
    let a = o.read(0x3855C, 0x844D9, 1)? as u8 as i8 as i32 as u32;
    let b = o.read(0x38560, 0x844DA, 1)? as u8 as i8 as i32 as u32;
    for (pc, a, w, v) in [
        (0x38568, 0x803F0, 2, pair),
        (0x38570, 0x7CB8C, 4, a),
        (0x38578, 0x7CB90, 4, b),
    ] {
        o.write(pc, a, w, v)?;
    }
    o.call(Call::CardVolume([0, volume, 128]))?;
    let volume = o.read(0x38588, 0x844D6, 1)? as u8 as i8 as i32 as u32;
    o.call(Call::CardVolume([1, volume, 128]))?;
    let volume = o.read(0x38598, 0x844D6, 1)? as u8 as i8 as i32 as u32;
    o.call(Call::CardVolume([2, volume, 128]))?;
    let mode = o.read(0x385A4, 0x844D8, 1)? as u8 as i8 as i32 as u32;
    o.call(Call::CardOutput(mode))?;
    if o.read(0x385B4, 0x7DBA0, 4)? == 0 {
        o.call(Call::ProgressReload)?;
    }
    o.call(Call::ProgressReconcile)?;
    Ok(())
}
pub(super) fn frame(o: &mut impl Owner, s: u32) -> Result<(), ActorError> {
    match s {
        7 | 8 | 10 | 14 => unformatted::frame(o, s)?,
        0 => {
            poll(o)?;
            if o.read(0x35F94, 0x7DB94, 4)? == 0
                && (o.read(0x35FA8, 0x80208, 4)? != 15 || o.read(0x35FBC, 0x7DBF4, 4)? != 0)
                && o.read(0x35FD0, 0x7DBA0, 4)? != 0
            {
                text(o, 0x35FE4, 0x35FEC, 0x17C, 100)?;
            }
        }
        1 => {
            //36C34: a pending card retry still draws the source's old-state message.
            poll(o)?;
            for (table_pc, pointer_pc, offset, y) in [
                (0x36C40, 0x36C48, 0x1E0, 70),
                (0x36C58, 0x36C60, 0x1E4, 90),
                (0x36C70, 0x36C78, 0x1E8, 110),
                (0x36C88, 0x36C90, 0x1EC, 130),
            ] {
                text(o, table_pc, pointer_pc, offset, y)?;
            }
            if o.read(0x36CA0, 0x7DBA0, 4)? != 0 {
                //36CC8 supplies the same RGB128 arguments as the1A340 wrapper.
                text(o, 0x36CB8, 0x36CC4, 0x314, 224)?;
                text(o, 0x36CD4, 0x36CDC, 0x21C, 170)?;
                let selected = o.read(0x36CF0, 0x7DBE0, 4)?;
                let table = o.read(0x36CF8, 0x8034C, 4)?;
                let yes = o.read(0x36D0C, table.wrapping_add(0x530), 4)?;
                o.call(Call::RawChoice([yes, 190, 1, selected, 5, 224]))?;
                let selected = o.read(0x36D20, 0x7DBE0, 4)?;
                let table = o.read(0x36D28, 0x8034C, 4)?;
                let no = o.read(0x36D3C, table.wrapping_add(0x230), 4)?;
                o.call(Call::RawChoice([no, 190, 0, selected, 4, 288]))?;
                if o.read(0x36D4C, 0x7DFBC, 4)? & 0x80 != 0 && o.read(0x36D64, 0x7DBE0, 4)? == 0 {
                    o.write(0x36D8C, 0x7DBE0, 4, 1)?;
                    sound(o, [0x36D98, 0x36DA4, 0x37348], 0)?;
                } else if o.read(0x370E4, 0x7DFBC, 4)? & 0x20 != 0
                    && o.read(0x370FC, 0x7DBE0, 4)? != 0
                {
                    sound(o, [0x37120, 0x3712C, 0x37138], 0)?;
                    o.write(0x37154, 0x7DBE0, 4, 0)?;
                }
            } else {
                text(o, 0x36DB4, 0x36DBC, 0x524, 160)?;
            }
        }
        4 => {
            poll(o)?;
            text(o, 0x3671C, 0x36728, 0x2E0, 224)?;
            text(o, 0x36738, 0x36740, 0x1F0, 80)?;
            let table = o.read(0x3675C, 0x8034C, 4)?;
            let yes = o.read(0x36770, table + 0x530, 4)?;
            let selected = o.read(0x36754, 0x7DBE4, 4)?;
            o.call(Call::RawChoice([yes, 120, 1, selected, 5, 224]))?;
            let table = o.read(0x3678C, 0x8034C, 4)?;
            let no = o.read(0x367A0, table + 0x230, 4)?;
            o.call(Call::RawChoice([no, 120, 0, selected, 4, 288]))?;
            if o.read(0x367B0, 0x7DFBC, 4)? & 0x80 != 0 && o.read(0x367C8, 0x7DBE4, 4)? == 0 {
                sound(o, [0x367EC, 0x367F8, 0x36804], 0)?;
                o.write(0x36824, 0x7DBE4, 4, 1)?;
            } else if o.read(0x36834, 0x7DFBC, 4)? & 0x20 != 0 && o.read(0x3684C, 0x7DBE4, 4)? != 0
            {
                sound(o, [0x36870, 0x3687C, 0x36888], 0)?;
                o.write(0x368A4, 0x7DBE4, 4, 0)?;
            }
        }
        6 => {
            poll(o)?;
            let off = if o.read(0x368BC, 0x7DBA0, 4)? != 0 {
                0x314
            } else {
                0x2E0
            };
            text(o, 0x368D4, 0x368E0, off, 224)?;
            text(o, 0x36914, 0x3691C, 0x1DC, 80)?;
            text(o, 0x3692C, 0x36934, 0x184, 120)?;
            let table = o.read(0x36950, 0x8034C, 4)?;
            let yes = o.read(0x36964, table + 0x530, 4)?;
            let no = o.read(0x36994, table + 0x230, 4)?;
            let selection = o.read(0x36948, 0x7DBE8, 4)?;
            o.call(Call::RawChoice([yes, 140, 1, selection, 5, 224]))?;
            o.call(Call::RawChoice([no, 140, 0, selection, 4, 288]))?;
            let edges = o.read(0x369A4, 0x7DFBC, 4)?;
            if edges & 0x80 != 0 && selection == 0 {
                sound(o, [0x369E0, 0x369EC, 0x369F8], 0)?;
                o.write(0x36A18, 0x7DBE8, 4, 1)?;
            } else if edges & 0x20 != 0 && selection != 0 {
                sound(o, [0x36A64, 0x36A70, 0x36A7C], 0)?;
                o.write(0x36A98, 0x7DBE8, 4, 0)?;
            }
        }
        29 => {
            let timer = o.read(0x37600, 0x7DC74, 4)?;
            if timer != 0 {
                o.write(0x37614, 0x7DC74, 4, timer - 1)?;
            } else {
                state(o, 0x37628, 11)?;
            }
            for (pc, off, y) in [
                (0x37638, 0x188, 80),
                (0x37650, 0x214, 120),
                (0x37668, 0x218, 140),
            ] {
                text(o, pc - 8, pc, off, y)?;
            }
        }
        11 => {
            for (pc, off, y) in [
                (0x37688, 0x188, 80),
                (0x376A0, 0x214, 120),
                (0x376B8, 0x218, 140),
            ] {
                text(o, pc - 8, pc, off, y)?;
            }
            o.write(0x388C4, 0x803F0, 2, u32::MAX)?;
            o.write(0x388C8, 0x84AFC, 2, u32::MAX)?;
            for i in 0..3 * 0x680 {
                o.write(0x657CC, 0x83140 + i, 1, 0)?;
            }
            if o.read(0x376D0, 0x7DBA0, 4)? != 0 {
                o.call(Call::ResetCurrent(0x100))?;
            }
            header(o)?;
            let sum = total_checksum(o)?;
            o.write(0x37708, 0x851C0, 4, sum)?;
            o.call(Call::CardSync(0))?;
            card(
                o,
                R::Allocate {
                    name: 0x7D6B0,
                    blocks: 1,
                },
            )?;
            o.call(Call::CardSync(0))?;
            card(
                o,
                R::Create {
                    name: 0x7D6B0,
                    buffer: 0x82F40,
                    len: 0x2000,
                },
            )?;
            o.call(Call::CardSync(0))?;
            let result = card(o, R::Result)?;
            reset_slot(o)?;
            o.write(0x37774, 0x7DB98, 4, 1)?;
            if result != 0 {
                return Err(unsupported(format!("3810C create result {result:#x}")));
            }
            if o.read(0x38114, 0x80208, 4)? == 15 {
                o.write(0x3812C, 0x80208, 4, 4)?;
                o.write(0x38134, 0x7DB94, 4, 0)?;
            }
            state(o, 0x38144, 30)?;
            o.write(0x38150, 0x7DC74, 4, 20)?;
            o.write(0x3816C, 0x7DB80, 4, 0)?;
        }
        30 => {
            let timer = o.read(0x3778C, 0x7DC74, 4)?;
            if timer != 0 {
                o.write(0x377A0, 0x7DC74, 4, timer - 1)?;
            } else {
                to_slots(o, 1)?;
            }
            text(o, 0x377B8, 0x377C0, 0x188, 80)?;
            text(o, 0x377D0, 0x377D8, 0x24C, 120)?;
            poll(o)?;
        }
        5 => {
            poll(o)?;
            o.call(Call::CardSlots)?;
            for (pc, off, y) in [
                (0x36370, 0x32C, 30),
                (0x36388, 0x214, 60),
                (0x363A0, 0x218, 80),
            ] {
                text(o, pc - 8, pc, off, y)?;
            }
            let off = if o.read(0x363B0, 0x7DBA0, 4)? != 0 {
                0x324
            } else {
                0x328
            };
            text(o, 0x363C4, 0x363CC, off, 224)?;
            slot_select(o, true)?;
        }
        22 => {
            let timer = o.read(0x377F8, 0x7DC74, 4)?;
            o.write(0x37804, 0x7DB8C, 4, 1)?;
            if (timer as i32) < 11 {
                state(o, 0x37870, 23)?;
            } else {
                for (pc, off, y) in [
                    (0x37820, 0x170, 80),
                    (0x37838, 0x214, 120),
                    (0x37850, 0x218, 140),
                ] {
                    text(o, pc - 8, pc, off, y)?;
                }
                o.write(0x37F94, 0x7DC74, 4, timer.wrapping_sub(1))?;
            }
        }
        23 => {
            let entry = o.read(0x3788C, 0x7E08C, 4)?;
            o.write(0x378AC, 0x7F484 + entry * 40 + 20, 4, 0)?;
            o.call(Call::CardSync(0))?;
            card(
                o,
                R::Open {
                    name: 0x7F484 + entry * 40,
                    mode: 1,
                },
            )?;
            let slot = o.read(0x378DC, 0x802B0, 4)?;
            if slot >= 3 {
                return Err(unsupported("3787C invalid slot"));
            }
            let offset = o.read(0x378E4, 0x7DBEC, 4)? + slot * 0x680;
            card(
                o,
                R::Transfer {
                    buffer: 0x83140 + slot * 0x680,
                    offset,
                    len: 0x680,
                    write: false,
                },
            )?;
            o.call(Call::CardSync(0))?;
            let result = card(o, R::Result)?;
            card(o, R::Close)?;
            if result != 0 || checksum(o, slot)? != o.read(0x37960, 0x837BC + slot * 0x680, 4)? {
                return Err(unsupported("37990 invalid loaded slot"));
            }
            o.write(0x37978, 0x7DC74, 4, 45)?;
            state(o, 0x37984, 13)?;
        }
        13 => {
            text(o, 0x37A04, 0x37A0C, 0x170, 80)?;
            text(o, 0x37A1C, 0x37A24, 0xA8, 120)?;
            let timer = o.read(0x37A34, 0x7DC74, 4)?;
            if timer != 0 {
                o.write(0x37A48, 0x7DC74, 4, timer - 1)?;
                if timer != 1 {
                    return Ok(());
                }
            }
            if o.read(0x37A58, 0x7DB88, 1)? != 0 {
                return Ok(());
            }
            if o.read(0x37A6C, 0x7DBA4, 4)? != 0 {
                return Err(unsupported("37A7C in-game T1L3 load"));
            }
            load_current(o)?;
            state(o, 0x37BC4, 25)?;
        }
        25 => {
            let sum = total_checksum(o)?;
            o.write(0x37BDC, 0x851C0, 4, sum)?;
            o.write(0x37BE4, 0x7DB8C, 4, 0)?;
        }
        15 => {
            for (pc, a, w, v) in [
                (0x37370, 0x7DC08, 1, 1),
                (0x3737C, 0x7DB90, 4, 1),
                (0x37388, 0x7DC74, 4, 20),
                (0x37394, 0x7F454, 4, 16),
            ] {
                o.write(pc, a, w, v)?;
            }
        }
        16 => {
            if o.call(Call::FadeActive)? == 0 {
                return Ok(());
            }
            poll(o)?;
            game_card_text(o)?;
            if !matches!(o.read(0x373C4, 0x80208, 4)?, 3 | 4) {
                return Err(unsupported("373D0 card is not ready"));
            }
            o.write(0x373EC, 0x80208, 4, 4)?;
            if o.read(0x373E4, 0x7DBA0, 4)? != 0 {
                for (pc, off, y) in [
                    (0x37404, 0x200, 80),
                    (0x3741C, 0x214, 120),
                    (0x37434, 0x218, 140),
                ] {
                    text(o, pc - 8, pc, off, y)?;
                }
            }
            let timer = o.read(0x37444, 0x7DC74, 4)?;
            if timer as i32 >= 2 {
                o.write(0x37460, 0x7DC74, 4, timer.wrapping_sub(1))?;
            } else {
                state(o, 0x37470, 17)?;
            }
        }
        17 => {
            if o.read(0x37480, 0x80208, 4)? != 4 {
                state(o, 0x37494, 16)?;
            }
            if !file_is_ready(o)? {
                return Err(unsupported("37498 card file unavailable"));
            }
            if write_slot(o)? == 0 {
                state(o, 0x374BC, 18)?;
            }
        }
        18 => {
            let sum = total_checksum(o)?;
            o.write(0x374D4, 0x851C0, 4, sum)?;
            if o.call(Call::CardSync(1))? != 0 {
                card(o, R::Accept)?;
            }
            game_card_text(o)?;
            if matches!(o.read(0x37504, 0x80208, 4)?, 1 | 5 | 6) {
                return Err(unsupported("37524 save failed"));
            }
            let counter = o.read(0x37538, 0x7DBFC, 4)?.wrapping_sub(2);
            o.write(0x37548, 0x7DBFC, 4, counter)?;
            if counter < 100 {
                for (pc, a, v) in [
                    (0x3755C, 0x80208, 4),
                    (0x37568, 0x7F454, 19),
                    (0x37570, 0x7DC74, 0),
                    (0x37578, 0x7DB90, 0),
                ] {
                    o.write(pc, a, 4, v)?;
                }
            }
        }
        19 => o.write(0x37588, 0x7DC08, 1, 0)?,
        _ => return Err(unsupported(format!("35EC8 card state {s:#x}"))),
    }
    Ok(())
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    struct Bytes(BTreeMap<u32, u8>);
    impl Owner for Bytes {
        fn read(&mut self, _: u32, a: u32, w: u8) -> Result<u32, ActorError> {
            let mut value = 0;
            for i in 0..u32::from(w) {
                value |= u32::from(
                    *self
                        .0
                        .get(&(a + i))
                        .ok_or_else(|| ActorError::Range(format!("unknown {:#x}", a + i)))?,
                ) << (i * 8);
            }
            Ok(value)
        }
        fn write(&mut self, _: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
            for i in 0..u32::from(w) {
                self.0.insert(a + i, (v >> (i * 8)) as u8);
            }
            Ok(())
        }
        fn call(&mut self, c: Call) -> Result<u32, ActorError> {
            Err(unsupported(format!("unexpected call {c:?}")))
        }
    }
    #[test]
    fn retry_message_keeps_prefix_and_handles_new_game_choices() {
        struct Retry {
            bytes: Bytes,
            rows: Vec<(u32, u32)>,
            calls: Vec<Call>,
        }
        impl Owner for Retry {
            fn read(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
                self.bytes.read(p, a, w)
            }
            fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
                self.bytes.write(p, a, w, v)
            }
            fn call(&mut self, c: Call) -> Result<u32, ActorError> {
                if let Call::Centered { pointer, y } = c {
                    self.rows.push((pointer, y));
                    Ok(0)
                } else {
                    self.calls.push(c);
                    Ok(0)
                }
            }
        }
        let mut o = Retry {
            bytes: Bytes(BTreeMap::new()),
            rows: Vec::new(),
            calls: Vec::new(),
        };
        //35610 returns during an actual fade; no mock card request is completed.
        o.write(0, 0x7DB58, 4, 1).unwrap();
        o.write(0, 0x7DBD0, 4, 0).unwrap();
        o.write(0, 0x8034C, 4, 0x100000).unwrap();
        for off in [0x1E0, 0x1E4, 0x1E8, 0x1EC, 0x524] {
            o.write(0, 0x100000 + off, 4, off).unwrap();
        }
        assert!(frame(&mut o, 1).is_err());
        assert_eq!(
            o.rows,
            vec![(0x1E0, 70), (0x1E4, 90), (0x1E8, 110), (0x1EC, 130)]
        );
        o.rows.clear();
        o.write(0, 0x7DBA0, 4, 1).unwrap();
        assert!(frame(&mut o, 1).is_err());
        assert_eq!(o.rows.len(), 4);
        for off in [0x314, 0x21C, 0x530, 0x230] {
            o.write(0, 0x100000 + off, 4, off).unwrap();
        }
        o.write(0, 0x7DBE0, 4, 0).unwrap();
        o.write(0, 0x7DFBC, 4, 0x80).unwrap();
        o.rows.clear();
        frame(&mut o, 1).unwrap();
        assert_eq!(&o.rows[4..], &[(0x314, 224), (0x21C, 170)]);
        assert_eq!(
            o.calls,
            vec![
                Call::RawChoice([0x530, 190, 1, 0, 5, 224]),
                Call::RawChoice([0x230, 190, 0, 0, 4, 288]),
                Call::SoundSelect(0),
                Call::SoundPlay,
            ]
        );
        assert_eq!(o.read(0, 0x7DBE0, 4).unwrap(), 1);
        o.calls.clear();
        o.write(0, 0x7DFBC, 4, 0x20).unwrap();
        frame(&mut o, 1).unwrap();
        assert_eq!(o.read(0, 0x7DBE0, 4).unwrap(), 0);
        assert_eq!(&o.calls[2..], &[Call::SoundSelect(0), Call::SoundPlay]);
        assert_eq!(o.read(0, 0x7E484, 4).unwrap(), 9);
        assert_eq!(o.read(0, 0x7E492, 2).unwrap(), 0xFFFF);
        assert_eq!(o.read(0, 0x7E494, 4).unwrap(), 127);
        o.rows.clear();
        o.write(0, 0x7DBA0, 4, 0).unwrap();
        frame(&mut o, 1).unwrap();
        assert_eq!(o.rows.last(), Some(&(0x524, 160)));
    }
    #[test]
    fn declining_save_creation_returns_to_dialog_14() {
        struct Decline(Bytes, Vec<Call>);
        impl Owner for Decline {
            fn read(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
                self.0.read(p, a, w)
            }
            fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
                self.0.write(p, a, w, v)
            }
            fn call(&mut self, c: Call) -> Result<u32, ActorError> {
                self.1.push(c);
                Ok(0)
            }
        }
        let mut o = Decline(Bytes(BTreeMap::new()), Vec::new());
        for (a, v) in [(0x7DBE8, 0), (0x7F454, 6), (0x7DBE0, 1)] {
            o.write(0, a, 4, v).unwrap();
        }
        assert_eq!(confirm(&mut o, 6).unwrap(), 0);
        assert_eq!(o.read(0, 0x7F454, 4).unwrap(), 14);
        assert_eq!(o.read(0, 0x7DBE0, 4).unwrap(), 0);
        assert_eq!(o.1, [Call::SoundSelect(1), Call::SoundPlay]);
        // Already in dialog 14: the cursor is kept.
        o.write(0, 0x7DBE0, 4, 1).unwrap();
        confirm(&mut o, 6).unwrap();
        assert_eq!(o.read(0, 0x7DBE0, 4).unwrap(), 1);
    }
    #[test]
    fn malformed_load_preserves_only_completed_copy_chunks() {
        let mut o = Bytes(
            (0x83140..0x837C0)
                .map(|a| (a, 17))
                .chain((0x844C0..0x84B40).map(|a| (a, 42)))
                .collect(),
        );
        o.write(0, 0x802B0, 4, 3).unwrap();
        assert!(load_current(&mut o).is_err());
        assert_eq!(o.0.get(&0x844C0), Some(&42));
        o.write(0, 0x802B0, 4, 0).unwrap();
        o.0.remove(&0x83151);
        assert!(load_current(&mut o).is_err());
        assert_eq!(o.0.get(&0x844CF), Some(&17));
        assert_eq!(o.0.get(&0x844D0), Some(&42));
        assert!(!o.0.contains_key(&0x84B40));
    }
    #[test]
    fn unknown_current_lane_stops_slot_copy_after_completed_chunks() {
        let mut o = Bytes((0x844C0..0x84B40).map(|a| (a, 42)).collect());
        for (a, w, v) in [
            (0x802B0, 4, 0),
            (0x844C1, 1, 1),
            (0x844C2, 1, 1),
            (0x844C3, 1, 0),
            (0x844C4, 2, 7),
        ] {
            o.write(0, a, w, v).unwrap();
        }
        o.0.remove(&0x84A61);
        let e = save_to_slot(&mut o).unwrap_err();
        assert!(e.to_string().contains("84a61"));
        assert_eq!(o.0.get(&(0x83140 + 0x59F)), Some(&42));
        assert!(!o.0.contains_key(&(0x83140 + 0x5A0)));
        assert_eq!(o.0.get(&0x844CA), Some(&1));
    }
}
