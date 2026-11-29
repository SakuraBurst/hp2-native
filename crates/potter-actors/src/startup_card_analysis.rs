//! Mode11 entry28220, analysis38CD8 and post27060 on the retained native owners.
use crate::{
    ActorError,
    startup_main_menu::{self as menu, Call, Owner},
    startup_memory_menu::{self as memory, card},
};

///28220 before its ordinary280AC level-loader call.
pub fn before_level(o: &mut impl Owner) -> Result<(), ActorError> {
    o.write(0x28234, 0x7DBA0, 4, 1)?;
    menu::select_world(o)?;
    o.call(Call::PauseSound)?;
    o.write(0x28248, 0x7CECC, 4, 1)?;
    clear_slots(o)?;
    card::reset_slot(o)?;
    for (pc, a, w) in [
        (0x28260, 0x7F1D8, 1),
        (0x28268, 0x7DB90, 4),
        (0x28270, 0x7DB8C, 4),
        (0x28278, 0x7DB94, 4),
        (0x280B8, 0x7E160, 4),
    ] {
        o.write(pc, a, w, 0)?;
    }
    Ok(())
}
///3889C clears the three card blocks and their selected/current pair before analysis.
pub fn clear_slots(o: &mut impl Owner) -> Result<(), ActorError> {
    o.write(0x388C4, 0x803F0, 2, u32::MAX)?;
    o.write(0x388C8, 0x84AFC, 2, u32::MAX)?;
    for i in 0..3 * 0x680 {
        o.write(0x657CC, 0x83140 + i, 1, 0)?;
    }
    Ok(())
}
///28284..282A8 after the ordinary frontend world has loaded.
pub fn after_level(o: &mut impl Owner) -> Result<(), ActorError> {
    memory::initialize(o)?;
    menu::prepare_images(o)?;
    o.call(Call::LoaderFade)?;
    o.write(0x282A8, 0x7FBF4, 4, 0)
}
fn text(
    o: &mut impl Owner,
    table_pc: u32,
    pointer_pc: u32,
    offset: u32,
    y: u32,
) -> Result<(), ActorError> {
    let table = o.read(table_pc, 0x8034C, 4)?;
    let pointer = o.read(pointer_pc, table.wrapping_add(offset), 4)?;
    o.call(Call::Centered { pointer, y })?;
    Ok(())
}
///29538's UI-only branch (counter >=8), followed by its common12654 background call.
/// The caller handles the counter<8 branch by executing292C0 and then12654 instead.
pub fn frame(o: &mut impl Owner) -> Result<(), ActorError> {
    o.call(Call::InputEdges)?;
    draw(o)?;
    o.call(Call::Background)?;
    Ok(())
}
///38CD8 analysis and book selection, sharing35610 and34FD0 with mode5.
pub fn draw(o: &mut impl Owner) -> Result<(), ActorError> {
    if o.read(0x38CDC, 0x7DB58, 4)? != 0 && o.read(0x38CFC, 0x7DBD0, 4)? != 2 {
        o.write(0x38D10, 0x7DF8C, 4, 0)?;
        o.write(0x38D18, 0x7DFBC, 4, 0)?;
    }
    for (pc, a) in [(0x38D24, 0x7DF90), (0x38D2C, 0x7DF80), (0x38D34, 0x7DF7C)] {
        o.write(pc, a, 4, 0)?;
    }
    if o.call(Call::CardGate)? != 0 {
        return Ok(());
    }
    match o.read(0x38D4C, 0x7F454, 4)? {
        0 => {
            card::poll(o)?;
            if o.read(0x38D80, 0x7DB94, 4)? == 0
                && (o.read(0x38D94, 0x80208, 4)? != 15 || o.read(0x38DA8, 0x7DBF4, 4)? != 0)
                && o.read(0x38DBC, 0x7DBA0, 4)? != 0
            {
                text(o, 0x38DD0, 0x38DD8, 0x17C, 100)?;
            }
        }
        5 => {
            card::poll(o)?;
            o.call(Call::CardSlots)?;
            for (pc, off, y) in [
                (0x38E08, 0x32C, 30),
                (0x38E20, 0x214, 60),
                (0x38E38, 0x218, 80),
                (0x38E50, 0x324, 224),
            ] {
                text(o, pc - 8, pc, off, y)?;
            }
            card::slot_select(o, true)?;
            o.write(0x38E68, 0x7F1D8, 1, 1)?;
        }
        1 if o.read(0x38E78, 0x7F1D8, 1)? != 0 => {
            card::poll(o)?;
            for (pc, off, y) in [
                (0x38E9C, 0x1E0, 70),
                (0x38EB4, 0x1E4, 90),
                (0x38ECC, 0x1E8, 110),
                (0x38EE4, 0x1EC, 130),
            ] {
                text(o, pc - 8, pc, off, y)?;
            }
            let table = o.read(0x38EFC, 0x8034C, 4)?;
            let pointer = o.read(0x38F08, table.wrapping_add(0x6C), 4)?;
            o.call(Call::CardText([pointer, 224, 128, 256]))?;
        }
        state => {
            o.write(if state == 1 { 0x38F20 } else { 0x38F48 }, 0x7F1D8, 1, 0)?;
            o.write(if state == 1 { 0x38F28 } else { 0x38F50 }, 0x7F454, 4, 0x24)?;
            card::reset_slot(o)?;
            o.write(if state == 1 { 0x38F38 } else { 0x38F64 }, 0x7DB88, 1, 1)?;
        }
    }
    Ok(())
}
fn sound(o: &mut impl Owner, pcs: [u32; 3], argument: u32) -> Result<(), ActorError> {
    o.write(pcs[0], 0x7E484, 4, 9)?;
    o.write(pcs[1], 0x7E492, 2, u32::MAX)?;
    o.write(pcs[2], 0x7E494, 4, 127)?;
    o.call(Call::SoundSelect(argument))?;
    o.call(Call::SoundPlay)?;
    Ok(())
}
/// Complete27060: back to language, a selected book to menu, or automatic no-record completion.
pub fn post(o: &mut impl Owner) -> Result<u32, ActorError> {
    if o.read(0x27064, 0x7DB58, 4)? != 0 {
        if o.call(Call::FadeActive)? != 0 {
            let next = o.read(0x271F8, 0x7DBC0, 4)?;
            o.write(0x27200, 0x7DBB8, 4, next)?;
            return Ok(1);
        }
        return Ok(0);
    }
    if o.read(0x2707C, 0x7DFBC, 4)? & 0x1000 != 0 {
        sound(o, [0x270A4, 0x270B0, 0x270BC], 2)?;
        o.write(0x270DC, 0x7DBC0, 4, 8)?;
        o.call(Call::Fade)?;
    }
    if o.read(0x270EC, 0x7DFBC, 4)? & 0x4000 != 0 {
        let s = o.read(0x27104, 0x7F454, 4)?;
        let confirm = if s == 5 {
            o.write(0x27140, 0x7F1CC, 1, 1)?;
            true
        } else {
            s == 1 && o.read(0x27120, 0x7F1D8, 1)? != 0
        };
        if confirm {
            o.call(Call::ProgressReset)?;
            card::selected_progress(o)?;
            sound(o, [0x2716C, 0x27178, 0x27184], 1)?;
            o.write(0x271A8, 0x7DBC0, 4, 1)?;
            o.call(Call::Fade)?;
        }
    }
    if o.read(0x271B8, 0x7F454, 4)? == 0x24 {
        o.write(0x271D0, 0x7DBC0, 4, 1)?;
        o.call(Call::Fade)?;
    }
    Ok(0)
}
