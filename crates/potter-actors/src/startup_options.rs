//! Source mode4 options entry280D4, UI30E04 and post269D8 on the existing frontend owners.
use crate::{
    ActorError,
    startup_main_menu::{self as menu, Call, Owner},
};
mod audio;
mod center;
mod main_page;
mod pause;
mod select;
const ROW: u32 = 0x7F1C0;
const EDGES: u32 = 0x7DFBC;
fn r(o: &mut impl Owner, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
    o.read(pc, a, w)
}
fn w(o: &mut impl Owner, pc: u32, a: u32, n: u8, v: u32) -> Result<(), ActorError> {
    o.write(pc, a, n, v)
}
fn stores(o: &mut impl Owner, values: &[(u32, u32, u8, u32)]) -> Result<(), ActorError> {
    for &(p, a, n, v) in values {
        w(o, p, a, n, v)?;
    }
    Ok(())
}
fn pointer(o: &mut impl Owner, tp: u32, rp: u32, offset: u32) -> Result<u32, ActorError> {
    let table = o.resource(tp, 0x8034C, 4)?;
    o.resource(rp, table.wrapping_add(offset), 4)
}
fn text(o: &mut impl Owner, pcs: [u32; 2], offset: u32, y: u32) -> Result<(), ActorError> {
    let p = pointer(o, pcs[0], pcs[1], offset)?;
    o.call(Call::Centered { pointer: p, y }).map(|_| ())
}
fn choice(
    o: &mut impl Owner,
    pcs: [u32; 2],
    offset: u32,
    args: [u32; 5],
) -> Result<(), ActorError> {
    let p = pointer(o, pcs[0], pcs[1], offset)?;
    let [y, selector, current, style, x] = args;
    o.call(Call::RawChoice([p, y, selector, current, style, x]))
        .map(|_| ())
}
fn centered_choice(
    o: &mut impl Owner,
    pcs: [u32; 2],
    offset: u32,
    y: u32,
    selector: u32,
    current: u32,
) -> Result<(), ActorError> {
    let p = pointer(o, pcs[0], pcs[1], offset)?;
    o.call(Call::CardText([
        p,
        y,
        if selector == current { 0x8C } else { 0x50 },
        256,
    ]))
    .map(|_| ())
}
fn feedback(o: &mut impl Owner, pcs: [u32; 3], argument: u32) -> Result<(), ActorError> {
    stores(
        o,
        &[
            (pcs[0], 0x7E484, 4, 9),
            (pcs[1], 0x7E492, 2, u32::MAX),
            (pcs[2], 0x7E494, 4, 127),
        ],
    )?;
    o.call(Call::SoundSelect(argument))?;
    o.call(Call::SoundPlay).map(|_| ())
}
fn clear_input(o: &mut impl Owner) -> Result<(), ActorError> {
    for (pc, a) in [
        (0x12D54, 0x7DF94),
        (0x12D58, 0x7DF98),
        (0x12D5C, 0x7DF8C),
        (0x12D60, 0x7DF88),
        (0x12D64, 0x7DF14),
        (0x12D68, 0x7DFB0),
        (0x12D6C, 0x7DFBC),
        (0x12D70, 0x7DFB8),
    ] {
        w(o, pc, a, 4, 0)?;
    }
    Ok(())
}
fn query_audio(o: &mut impl Owner) -> Result<(), ActorError> {
    let mode = o.call(Call::OutputQuery)?;
    stores(
        o,
        &[
            (0x30800, 0x844D8, 1, mode),
            (0x30804, 0x84B58, 1, mode),
            (0x30818, 0x802D4, 4, i32::from(mode as i8) as u32),
            (0x30820, 0x7E550, 4, i32::from(mode as i8) as u32),
        ],
    )?;
    let volume = o.call(Call::VolumeQuery([0, 128]))?;
    let signed = i32::from(volume as i8) as u32;
    stores(
        o,
        &[
            (0x30830, 0x844D6, 1, volume),
            (0x30834, 0x84B56, 1, volume),
            (0x30848, 0x7E478, 2, signed),
            (0x30850, 0x7E47C, 2, signed),
        ],
    )
}
/// Source280EC..28100, after the same27E88 level entry used by demo mode.
pub fn after_level(o: &mut impl Owner) -> Result<(), ActorError> {
    initialize(o)?;
    menu::prepare_images(o)?;
    o.call(Call::LoaderFade).map(|_| ())
}
/// Executes source30B60 on either the menu or the paused world.
pub fn initialize(o: &mut impl Owner) -> Result<(), ActorError> {
    stores(o, &[(0x30B6C, ROW, 1, 1), (0x30B80, 0x7F708, 1, 0)])?;
    let vibration = r(o, 0x30B84, 0x844DB, 1)?;
    let flight = r(o, 0x30B88, 0x84A8C, 4)?;
    let view = r(o, 0x30B8C, 0x84A90, 1)?;
    let auto = r(o, 0x30B94, 0x80210, 1)?;
    let x = i32::from(r(o, 0x30B98, 0x844D9, 1)? as i8) as u32;
    let y = i32::from(r(o, 0x30B9C, 0x844DA, 1)? as i8) as u32;
    stores(
        o,
        &[
            (0x30BA8, 0x7F1C4, 1, 7),
            (0x30BB0, 0x802C0, 4, vibration),
            (0x30BB8, 0x802C4, 4, vibration),
            (0x30BC0, 0x802A8, 4, flight),
            (0x30BC8, 0x802AC, 4, flight),
            (0x30BD0, 0x7F3D4, 4, view),
            (0x30BD8, 0x7F3D8, 4, view),
            (0x30BE0, 0x80214, 4, auto),
            (0x30BE8, 0x8021C, 4, auto),
            (0x30BF0, 0x7E4FC, 4, x),
            (0x30BF8, 0x7CB8C, 4, x),
            (0x30C00, 0x7E504, 4, y),
            (0x30C08, 0x7CB90, 4, y),
        ],
    )?;
    query_audio(o)?;
    let flags = r(o, 0x30C18, 0x7DC6C, 4)?;
    stores(
        o,
        &[
            (0x30C24, 0x7DF90, 4, 0),
            (0x30C2C, 0x7DF7C, 4, 0),
            (0x30C34, 0x7DF80, 4, 0),
            (0x30C40, 0x7DC6C, 4, flags | 0x100),
        ],
    )?;
    Ok(())
}
fn repeat(o: &mut impl Owner) -> Result<(), ActorError> {
    for (rpc, mask, cell, wpc, zpc) in [
        (0x30A78, 0x80, 0x7D5D4, 0x30A98, 0x30AA4),
        (0x30AAC, 0x20, 0x7D5D8, 0x30ACC, 0x30AD8),
    ] {
        if r(o, rpc, 0x7DF14, 4)? & mask != 0 {
            let v = r(o, wpc - 12, cell, 4)?;
            w(o, wpc, cell, 4, v.wrapping_add(1))?;
        } else {
            w(o, zpc, cell, 4, 0)?;
        }
    }
    for (cell, a) in [(0x7D5D4, 0x7D5D0), (0x7D5D8, 0x7D5D1)] {
        let v = r(o, 0x30AF0, cell, 4)?;
        w(
            o,
            if (v as i32) >= 6 && v & 1 != 0 {
                0x30B10
            } else {
                0x30B14
            },
            a,
            1,
            u32::from((v as i32) >= 6 && v & 1 != 0),
        )?;
    }
    let edges = r(o, 0x30B30, EDGES, 4)?;
    if edges & 0x80 != 0 {
        w(o, 0x30B44, 0x7D5D0, 1, 1)?;
    }
    if edges & 0x20 != 0 {
        w(o, 0x30B54, 0x7D5D1, 1, 1)?;
    }
    Ok(())
}
/// Mode4 294D0 suffix:30E04 followed by12654, after292C0 has completed.
pub fn frame(o: &mut impl Owner) -> Result<(), ActorError> {
    ui(o)?;
    o.call(Call::Background).map(|_| ())
}
/// Executes source30E04 for either the menu or a paused world.
pub fn ui(o: &mut impl Owner) -> Result<(), ActorError> {
    let p = pointer(o, 0x30E08, 0x30E38, 0x250)?;
    let back_width = o.call(Call::TextWidth(p))?;
    let p = pointer(o, 0x30E48, 0x30E50, 0x2BC)?;
    let reverse_width = o.call(Call::TextWidth(p))?;
    let p = pointer(o, 0x30E60, 0x30E68, 0x220)?;
    let mono_width = o.call(Call::TextWidth(p))?;
    let p = pointer(o, 0x30E78, 0x30E80, 0x368)?;
    let stereo_width = o.call(Call::TextWidth(p))?;
    let capability = r(o, 0x30E90, 0x7DED9, 1)?;
    let lower = if capability != 0 || r(o, 0x30EA4, 0x802B4, 4)? != 0 {
        1
    } else {
        2
    };
    if (r(o, 0x30EBC, ROW, 1)? as i8) < lower {
        w(o, 0x30ED4, ROW, 1, lower as u32)?;
    }
    let menu_mode = r(o, 0x30EDC, 0x7DBB8, 4)? == 4;
    if menu_mode && r(o, 0x30EF0, 0x7DB58, 4)? != 0 {
        clear_input(o)?;
    }
    repeat(o)?;
    if o.call(Call::GateAt([160, 180]))? != 0 {
        let now = r(o, 0x30F3C, 0x7FBF4, 4)?;
        stores(o, &[(0x30F44, 0x7DED9, 1, 0), (0x30F4C, 0x7E544, 4, now)])?;
        return Ok(());
    }
    if r(o, 0x30F5C, ROW, 1)? != 1 {
        stores(
            o,
            &[
                (0x30F70, 0x7DF90, 4, 0),
                (0x30F78, 0x7DF80, 4, 0),
                (0x30F80, 0x7DF7C, 4, 0),
            ],
        )?;
    }
    if r(o, 0x30F88, 0x7DBB8, 4)? != 4 && r(o, 0x30F9C, 0x7F708, 1)? == 0 {
        pause::page(o)?;
        return Ok(());
    }
    let row = r(o, 0x314F4, ROW, 1)? as i8;
    if row < lower + 10 {
        main_page::frame(o, lower as u32, back_width, reverse_width)?;
    } else if row == 14 {
        pause::auto_notice(o)?;
    } else if row == 17 && !menu_mode {
        feedback(o, [0x32A24, 0x32A30, 0x32A3C], 1)?;
        let flags = r(o, 0x32A58, 0x7DC6C, 4)?;
        stores(
            o,
            &[
                (0x32A60, 0x7F708, 1, 0),
                (0x32A68, ROW, 1, lower as u32),
                (0x32A74, 0x7DC6C, 4, flags | 0x100),
            ],
        )?;
    } else if row == 16 {
        center::frame(o)?;
    } else if row == 15 {
        audio::frame(o, mono_width, stereo_width, if menu_mode { 30 } else { 20 })?;
    } else {
        return Err(ActorError::Unsupported {
            what: format!("options30E04 row {row}"),
            site: None,
        });
    }
    if r(o, 0x32A7C, EDGES, 4)? & 0x1000 != 0 {
        if r(o, 0x32A94, ROW, 1)? == 15 {
            audio::cancel(o)?;
        }
        if r(o, 0x32B18, ROW, 1)? == 16 {
            center::cancel(o)?;
        }
    }
    tail(o)
}
fn tail(o: &mut impl Owner) -> Result<(), ActorError> {
    let opacity = r(o, 0x32BC4, 0x7DF7C, 4)?;
    if opacity != 0 {
        let delta = r(o, 0x32BD8, 0x7DF80, 4)?;
        if (delta as i32) > 0 {
            w(o, 0x32BEC, 0x7DF80, 4, (-255i32) as u32)?;
        }
        let delta = r(o, 0x32BF4, 0x7DF80, 4)?;
        let n = opacity.wrapping_add(delta);
        w(o, 0x32C04, 0x7DF7C, 4, n)?;
        if (n as i32) < 0 {
            w(o, 0x32C14, 0x7DF7C, 4, 0)?;
        }
    }
    let cap = r(o, 0x32C1C, 0x7DED9, 1)?;
    let previous = r(o, 0x32C30, 0x802B4, 4)?;
    if cap != 0 || cap != previous {
        let now = r(o, 0x32C78, 0x7FBF4, 4)?;
        stores(o, &[(0x32C84, 0x7E544, 4, now), (0x32C8C, 0x802B4, 4, cap)])?;
    } else {
        let old = r(o, 0x32C44, 0x7E544, 4)?;
        let now = r(o, 0x32C4C, 0x7FBF4, 4)?;
        if old.wrapping_add(10) < now {
            w(o, 0x32C64, 0x802B4, 4, cap)?;
        }
    }
    if r(o, 0x32C94, 0x7DBB8, 4)? != 4 {
        text(o, [0x32CD4, 0x32CDC], 0x268, 54)?;
    } else if r(o, 0x32CA8, ROW, 1)? != 15 {
        text(o, [0x32CBC, 0x32CC4], 0x254, 48)?;
    }
    Ok(())
}
fn restore_main(o: &mut impl Owner) -> Result<(), ActorError> {
    let vibration = r(o, 0x30C54, 0x802C0, 4)?;
    let flight = r(o, 0x30C5C, 0x802A8, 4)?;
    let view = r(o, 0x30C64, 0x7F3D4, 4)?;
    let auto = r(o, 0x30C6C, 0x80214, 4)?;
    stores(
        o,
        &[
            (0x30C78, 0x7DF80, 4, 0),
            (0x30C80, 0x7DF7C, 4, 0),
            (0x30C88, 0x802C4, 4, vibration),
            (0x30C8C, 0x844DB, 1, vibration),
            (0x30C90, 0x84B5B, 1, vibration),
            (0x30C98, 0x802AC, 4, flight),
            (0x30C9C, 0x84A8C, 4, flight),
            (0x30CA0, 0x8510C, 4, flight),
            (0x30CA8, 0x7F3D8, 4, view),
            (0x30CAC, 0x84A90, 1, view),
            (0x30CB0, 0x85110, 1, view),
            (0x30CB8, 0x8021C, 4, auto),
            (0x30CC0, 0x80210, 1, auto),
        ],
    )
}
/// Complete269D8: main-page triangle restores its entry values; row7 CROSS commits and fades.
pub fn post(o: &mut impl Owner) -> Result<u32, ActorError> {
    if r(o, 0x269DC, 0x7DB58, 4)? != 0 {
        if o.call(Call::FadeActive)? != 0 {
            stores(o, &[(0x26B10, 0x7DBB8, 4, 1), (0x26B18, 0x7DBC0, 4, 1)])?;
            return Ok(1);
        }
        return Ok(0);
    }
    if r(o, 0x269F4, EDGES, 4)? & 0x1000 != 0 && (r(o, 0x26A0C, ROW, 1)? as i8) < 11 {
        feedback(o, [0x26A34, 0x26A40, 0x26A4C], 2)?;
        restore_main(o)?;
        o.call(Call::Fade)?;
    }
    if r(o, 0x26A78, EDGES, 4)? & 0x4000 != 0 && r(o, 0x26A90, ROW, 1)? == 7 {
        feedback(o, [0x26AB8, 0x26AC4, 0x26AD0], 1)?;
        o.call(Call::Fade)?;
    }
    Ok(0)
}
/// Source3397C: select the current pause tip from ordinary progress flags.
pub fn pause_tip(o: &mut impl Owner) -> Result<(), ActorError> {
    pause::tip(o)
}
/// Source28674: poll the held pad and clear action histories after release.
pub fn release_input(o: &mut impl Owner, mask: u32) -> Result<bool, ActorError> {
    pause::release(o, mask)
}
/// Source30CCC: select the cards or status page with SQUARE, then modulate the frozen world.
pub fn select(o: &mut impl Owner) -> Result<bool, ActorError> {
    match r(o, 0x30CD0, 0x7E480, 1)? {
        1 => select::status(o)?,
        2 => {
            let p = pointer(o, 0x33720, 0x33738, 0x2A4)?;
            let count = r(o, 0x33740, 0x84500, 1)? as i8 as i32 as u32;
            let width = o.call(Call::TextWidth(p))?;
            let q = pointer(o, 0x33750, 0x33758, 0x2C)?;
            let total = width
                .wrapping_add(o.call(Call::TextWidth(q))?)
                .wrapping_add(32);
            let x = 256u32.wrapping_sub((total as i32 >> 1) as u32);
            let p = pointer(o, 0x33778, 0x33780, 0x448)?.wrapping_add(4);
            o.call(Call::Centered { pointer: p, y: 32 })?;
            o.call(Call::HudPair([count, 24, 50, 50]))?;
            let p = pointer(o, 0x337A8, 0x337B0, 0x2A4)?;
            o.call(Call::PlainText([p, x, 216]))?;
            let p = pointer(o, 0x337C0, 0x337C8, 0x2A4)?;
            let width = o.call(Call::TextWidth(p))?;
            let p = pointer(o, 0x337D8, 0x337E0, 0x2C)?;
            o.call(Call::PlainText([
                p,
                x.wrapping_add(32).wrapping_add(width),
                216,
            ]))?;
            if r(o, 0x335E0, 0x7F724, 1)? as i8 == 0 {
                if o.call(Call::TinyImage)? == 0 {
                    return Ok(true);
                }
                select_after_images(o)?;
            } else {
                select_cards(o)?;
            }
            return Ok(false);
        }
        _ => {}
    }
    o.call(Call::PauseModulation([255, 255, 255]))?;
    Ok(false)
}

/// Source335FC..3370C after the two physical image reads have completed.
pub fn select_after_images(o: &mut impl Owner) -> Result<(), ActorError> {
    stores(o, &[(0x33604, 0x7F724, 1, 1), (0x3360C, 0x7E374, 1, 0)])?;
    select_cards(o)
}
fn select_cards(o: &mut impl Owner) -> Result<(), ActorError> {
    if r(o, 0x33614, 0x7F728, 1)? as i8 == -1 {
        for i in 0..24u32 {
            let flag = i + 171;
            if r(o, 0x33638, 0x84710 + (flag >> 3), 1)? >> (flag & 7) & 1 != 0 {
                w(o, 0x33680, 0x7F728, 1, i)?;
                w(o, 0x3368C, 0x7E374, 1, 0)?;
                let card = o.resource(0x33690, 0x7D604 + i, 1)?;
                o.call(Call::OwnedCardImage(card))?;
                w(o, 0x336BC, 0x7F3B4, 1, 1)?;
                select::voice(o, card.wrapping_sub(1))?;
                break;
            }
        }
    } else {
        if r(o, 0x336CC, 0x7F3B4, 1)? == 0 {
            let index = r(o, 0x33614, 0x7F728, 1)? as i8 as i32 as u32;
            let card = o.resource(0x336F0, 0x7D604u32.wrapping_add(index), 1)?;
            w(o, 0x336FC, 0x7F3B4, 1, 1)?;
            select::voice(o, card.wrapping_sub(1))?;
        }
    }
    o.call(Call::CardGrid)?;
    select::owned_page(o)?;
    o.call(Call::SelectBorder)?;
    if r(o, 0x30D70, EDGES, 4)? & 0x8000 != 0 {
        o.call(Call::StatusImage)?;
        select::switch(o, false)?;
    }
    o.call(Call::PauseModulation([255, 255, 255]))?;
    Ok(())
}

/// Source585AC..58608 after both dialogue contexts have stopped.
pub fn close_select(o: &mut impl Owner) -> Result<(), ActorError> {
    select::close(o)
}
