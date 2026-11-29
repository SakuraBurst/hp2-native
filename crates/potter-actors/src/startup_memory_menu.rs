//! Source memory-card screens in mode five and the in-game pause-two frame.
pub(crate) mod card;
use crate::{
    ActorError,
    startup_main_menu::{self as menu, Call, Owner},
};
pub use card::header as initialize_card_header;
fn unsupported(what: impl Into<String>) -> ActorError {
    ActorError::Unsupported {
        what: what.into(),
        site: None,
    }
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
fn choice(
    o: &mut impl Owner,
    table_pc: u32,
    pointer_pc: u32,
    offset: u32,
    args: [u32; 4],
) -> Result<(), ActorError> {
    let [y, selector, style, x] = args;
    let current = o.read(table_pc - 8, 0x7DB84, 4)?;
    let table = o.read(table_pc, 0x8034C, 4)?;
    let pointer = o.read(pointer_pc, table.wrapping_add(offset), 4)?;
    o.call(Call::RawChoice([pointer, y, selector, current, style, x]))?;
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
// 24D84, including the six ordered table-byte loads and the successful JR delay slot.
fn query_24d84(o: &mut impl Owner) -> Result<bool, ActorError> {
    if o.read(0x24D98, 0x844C0, 4)? & 0xFFFF00 != 0x30100 {
        return Ok(false);
    }
    let map = o.read(0x24DB4, 0x844C4, 2)?;
    for i in 0..6 {
        if o.read(0x24DBC, 0x7CE4C + i, 1)? == map {
            return Ok(true);
        }
    }
    Ok(false)
}
/// Source281B8..281F4, immediately before280AC's ordinary level entry.
pub fn before_level(o: &mut impl Owner) -> Result<(), ActorError> {
    menu::select_world(o)?;
    o.call(Call::PauseSound)?;
    for (pc, a, v) in [
        (0x281D4, 0x7CECC, 1),
        (0x281DC, 0x7DB90, 0),
        (0x281E4, 0x7DB8C, 0),
        (0x281EC, 0x7DB94, 0),
        (0x280B8, 0x7E160, 0),
    ] {
        o.write(pc, a, 4, v)?;
    }
    Ok(())
}
/// Source34EC4 on the current progress and retained card owners.
pub fn initialize(o: &mut impl Owner) -> Result<(), ActorError> {
    let new_game = o.read(0x34EC8, 0x7DBA0, 4)?;
    o.write(0x34ED8, 0x7DBA4, 4, 0)?;
    if new_game != 0 {
        o.call(Call::ResetCurrent(0x100))?;
    } else if query_24d84(o)? {
        o.write(0x34F08, 0x7DBA4, 4, 1)?;
    }
    o.call(Call::CardSync(0))?;
    let mode = o.read(0x34F20, 0x7DBB8, 4)?;
    for (pc, a) in [
        (0x34F2C, 0x7DBE4),
        (0x34F34, 0x7DBE8),
        (0x34F3C, 0x7DC04),
        (0x34F44, 0x7DBE0),
    ] {
        o.write(pc, a, 4, 0)?;
    }
    if mode == 5 && o.read(0x34F54, 0x8020C, 1)? != 0 {
        let selected = o.read(0x34F68, 0x80210, 1)?;
        o.write(0x34F70, 0x7F454, 4, 0x23)?;
        o.write(0x34F78, 0x80220, 1, 0)?;
        o.write(0x34F80, 0x80218, 1, 0)?;
        o.write(0x34F88, 0x7DB84, 4, selected)?;
    } else {
        o.write(0x34F98, 0x7F454, 4, 0)?;
        o.write(0x34FA0, 0x7DB84, 4, 0)?;
    }
    for (pc, a, w, v) in [
        (0x34FB0, 0x7DB80, 4, 0),
        (0x34FB4, 0x7D680, 4, 0),
        (0x34FBC, 0x7DB88, 1, 0),
        (0x34FC4, 0x7DB98, 4, 1),
    ] {
        o.write(pc, a, w, v)?;
    }
    Ok(())
}
///281F8..2821C after the original world loader has returned.
pub fn after_level(o: &mut impl Owner) -> Result<(), ActorError> {
    initialize(o)?;
    menu::prepare_images(o)?;
    o.call(Call::LoaderFade)?;
    Ok(())
}
/// Complete reached29500. Neither a level tick nor frame-tail RNG runs in mode five.
pub fn frame(o: &mut impl Owner) -> Result<(), ActorError> {
    o.call(Call::InputEdges)?;
    o.call(Call::Background)?;
    draw(o)
}
/// Source35EC8 without the frontend29500 input/background wrapper.
pub fn draw(o: &mut impl Owner) -> Result<(), ActorError> {
    if o.read(0x35ECC, 0x7DB58, 4)? != 0 && o.read(0x35F08, 0x7DBD0, 4)? != 2 {
        o.write(0x35F1C, 0x7DF8C, 4, 0)?;
        o.write(0x35F24, 0x7DFBC, 4, 0)?;
    }
    for (pc, a) in [(0x35F30, 0x7DF90), (0x35F38, 0x7DF80), (0x35F40, 0x7DF7C)] {
        o.write(pc, a, 4, 0)?;
    }
    if o.call(Call::CardGate)? != 0 {
        return Ok(());
    }
    let state = o.read(0x35F58, 0x7F454, 4)?;
    if state >= 0x24 {
        return Ok(());
    }
    if state != 0x23 {
        return card::frame(o, state);
    }
    if o.read(0x36004, 0x8020C, 1)? != 0 && o.read(0x36018, 0x80218, 1)? == 0 {
        let right = o.read(0x3602C, 0x7DFBC, 4)? & 0x20 != 0;
        if right && o.read(0x36044, 0x7DB84, 4)? != 0 {
            sound(o, [0x36068, 0x36074, 0x36080], 0)?;
            o.write(0x3609C, 0x7DB84, 4, 0)?;
        } else if o.read(0x360AC, 0x7DFBC, 4)? & 0x80 != 0 && o.read(0x360C4, 0x7DB84, 4)? == 0 {
            sound(o, [0x360E8, 0x360F4, 0x36100], 0)?;
            o.write(0x36120, 0x7DB84, 4, 1)?;
        }
    }
    if o.read(0x36128, 0x80220, 1)? != 0 {
        text(o, 0x36140, 0x3614C, 0x314, 224)?;
        text(o, 0x36160, 0x3616C, 0x24, 80)?;
        text(o, 0x36180, 0x3618C, 0x28, 120)?;
        choice(o, 0x361A8, 0x361BC, 0x530, [145, 1, 5, 224])?;
        choice(o, 0x366E0, 0x366F4, 0x230, [145, 0, 4, 288])?;
    } else {
        if o.read(0x361D4, 0x80218, 1)? != 0 {
            text(o, 0x361E8, 0x361F0, 0x6C, 224)?;
            o.call(Call::CardIcon([1, 208, 24, 128]))?;
            for (pc, offset, y) in [
                (0x3621C, 0x1C4, 110),
                (0x36234, 0x1C8, 127),
                (0x3624C, 0x1CC, 144),
                (0x36264, 0x1D0, 161),
                (0x3627C, 0x1D4, 178),
            ] {
                text(o, pc - 8, pc, offset, y)?;
            }
            return Ok(());
        }
        text(o, 0x36294, 0x362A0, 0x314, 224)?;
        text(o, 0x362B4, 0x362C0, 0x18, 80)?;
        choice(o, 0x362DC, 0x362F0, 0x530, [105, 1, 5, 224])?;
        choice(o, 0x3630C, 0x36320, 0x230, [105, 0, 4, 288])?;
        text(o, 0x36334, 0x36340, 0x20, 130)?;
    }
    Ok(())
}
fn confirm(o: &mut impl Owner) -> Result<u32, ActorError> {
    let state = o.read(0x356B4, 0x7F454, 4)?;
    if state != 0x23 {
        return card::confirm(o, state);
    }
    sound(o, [0x35818, 0x35824, 0x35830], 1)?;
    if o.read(0x3584C, 0x80220, 1)? != 0 {
        if o.read(0x35860, 0x7DB84, 4)? == 0 {
            o.write(0x358DC, 0x80220, 1, 0)?;
            o.write(0x358E4, 0x7DB84, 4, 0)?;
            return Ok(0);
        }
        let new = o.read(0x35874, 0x7DBA0, 4)?;
        o.write(0x3587C, 0x80210, 1, 0)?;
        o.write(0x35884, 0x8020C, 1, 0)?;
        if new == 0 {
            o.write(0x35930, 0x7F454, 4, 0)?;
            return Ok(0);
        }
        if o.read(0x35894, 0x7E124, 1)? != 0 {
            return Ok(4);
        }
        let index = o.read(0x358A8, 0x802B0, 4)?;
        o.call(Call::ResetCurrent(index))?;
        if o.read(0x358B8, 0x7DBA4, 4)? == 0 {
            o.call(Call::ProgressReset)?;
        }
        return Ok(3);
    }
    if o.read(0x358F4, 0x80218, 1)? != 0 {
        let selected = o.read(0x35908, 0x7DB84, 1)?;
        let new = o.read(0x35910, 0x7DBA0, 4)?;
        o.write(0x35918, 0x8020C, 1, 0)?;
        o.write(0x35920, 0x80210, 1, selected)?;
        if new != 0 {
            return Ok(4);
        }
        o.write(0x35930, 0x7F454, 4, 0)?;
        return Ok(0);
    }
    if o.read(0x35940, 0x7DB84, 4)? == 0 {
        o.write(0x35954, 0x80220, 1, 1)?;
        o.write(0x3595C, 0x7DB84, 4, 0)?;
    } else {
        o.write(0x3596C, 0x80218, 1, 1)?;
        o.write(0x35974, 0x80220, 1, 0)?;
    }
    Ok(0)
}
fn select_next(o: &mut impl Owner, argument: u32) -> Result<(), ActorError> {
    if o.read(0x26B3C, 0x7DBA0, 4)? == 0 {
        o.write(0x26BD4, 0x7DBD0, 4, 0)?;
        o.call(Call::ResumeSound)?;
        if o.read(0x26BE4, 0x7DB54, 1)? != 0 {
            o.write(0x26BF8, 0x7DB54, 1, 0)?;
        }
        return Ok(());
    }
    let (pc, next) = match argument {
        1 => (0x26B8C, 1),
        4 => (0x26B7C, 5),
        0 => {
            if o.read(0x26B9C, 0x803F0, 2)? as u16 as i16 == -1 {
                (0x26BB4, 2)
            } else {
                (0x26BC4, 10)
            }
        }
        _ => return Ok(()),
    };
    o.write(pc, 0x7DBC0, 4, next)
}
/// Source26C0C input and automatic completion, preserving the confirmation result and source fade/next-state stores.
pub fn input_post(o: &mut impl Owner) -> Result<(), ActorError> {
    if o.read(0x26C10, 0x7DB88, 1)? != 0 {
        if o.read(0x26F88, 0x7F454, 4)? == 0x24 {
            o.write(0x26F9C, 0x7DBC0, 4, 1)?;
            o.call(Call::Fade)?;
            return Ok(());
        }
        if o.read(0x26FB4, 0x7DBA0, 4)? != 0 {
            o.call(Call::Fade)?;
        }
        select_next(o, 0)?;
        return Ok(());
    }
    if o.read(0x26C28, 0x7DC74, 4)? == 0 {
        let state = o.read(0x26C3C, 0x7F454, 4)?;
        if state == 0x13 || state == 0x19 {
            o.write(0x26C5C, 0x7DB88, 1, 1)?;
            return Ok(());
        }
    }
    if o.read(0x26C6C, 0x7DFBC, 4)? & 0x1000 != 0 {
        return Err(unsupported("38178 card dialog back branch is not ported"));
    }
    if o.read(0x26CFC, 0x80210, 1)? != 0
        && o.read(0x26D10, 0x7DBA0, 4)? == 0
        && o.read(0x26D24, 0x802B0, 4)? != u32::MAX
        && o.read(0x26D38, 0x7F1CC, 1)? != 0
        && o.read(0x26D4C, 0x7F454, 4)? == 5
    {
        let edges = o.read(0x26D60, 0x7DFBC, 4)?;
        o.write(0x26D70, 0x7DFBC, 4, edges | 0x4000)?;
    }
    if o.read(0x26D78, 0x7DFBC, 4)? & 0x4000 == 0 {
        return Ok(());
    }
    let result = confirm(o)?;
    match result {
        0 => Ok(()),
        1 => {
            sound(o, [0x26DEC, 0x26DF8, 0x26E0C], 1)?;
            o.write(0x26E04, 0x7DB88, 1, result)
        }
        2..=4 => {
            sound(
                o,
                match result {
                    2 => [0x26E44, 0x26E50, 0x26E5C],
                    3 => [0x26EB8, 0x26EC4, 0x26ED0],
                    _ => [0x26F28, 0x26F34, 0x26F40],
                },
                1,
            )?;
            let pc = match result {
                2 => 0x26E78,
                3 => 0x26EEC,
                _ => 0x26F5C,
            };
            if o.read(pc, 0x7DBA0, 4)? != 0 {
                o.call(Call::Fade)?;
            }
            select_next(
                o,
                match result {
                    2 => 1,
                    3 => 0,
                    _ => 4,
                },
            )
        }
        _ => Ok(()),
    }
}
/// Complete27000;11220 restores the view offsets before the next entry.
pub fn post(o: &mut impl Owner) -> Result<u32, ActorError> {
    if o.read(0x27004, 0x7DB58, 4)? != 0 {
        if o.call(Call::FadeActive)? != 0 {
            let next = o.read(0x27028, 0x7DBC0, 4)?;
            o.write(0x27030, 0x7DBB8, 4, next)?;
            o.call(Call::ViewReset)?;
            return Ok(1);
        }
    } else {
        input_post(o)?;
    }
    Ok(0)
}

/// Source38FD0/3917C reached slot labels and book sprites.
pub fn slots(o: &mut impl Owner) -> Result<(), ActorError> {
    let selected = o.read(0x39020, 0x802B0, 4)?;
    let tick = o.read(0x39034, 0x7FBF4, 4)?;
    let wave = o.read(0x39048, 0x718F8 + ((tick << 7) & 0x1F80), 2)? as u16 as i16 as i32;
    for i in 0..3 {
        let color = if i == selected {
            (128 + (wave >> 7)) as u32
        } else {
            64
        };
        if o.read(0x3905C, 0x83140 + i * 0x680, 1)? != 0 {
            let progress = o.read(0x3906C, 0x834DC + i * 0x680, 4)?;
            let ticks = o.read(0x390EC, 0x83708 + i * 0x680, 4)?;
            o.call(Call::CardSlotText([progress, ticks, color, 120 + i * 120]))?;
        } else {
            let table = o.read(0x39108, 0x8034C, 4)?;
            let pointer = o.read(0x39120, table + 0xB0, 4)?;
            o.call(Call::CardText([pointer, 175, color, 110 + i * 120]))?;
        }
    }
    for i in 0..3 {
        let color = if i == selected {
            (191 + (wave >> 7)) as u32
        } else {
            64
        };
        if o.read(0x391E4, 0x7DBA0, 4)? != 0 {
            let sprite = o.read(0x391F8, 0x7D26C, 4)?;
            o.call(Call::CardBook([100 + i * 120, 100, sprite, color]))?;
        } else {
            o.call(Call::CardIcon([0, 100 + i * 120, 120, color]))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use std::collections::BTreeMap;
    struct Memory {
        words: BTreeMap<u32, u32>,
        calls: Vec<Call>,
        stores: Vec<(u32, u32, u32)>,
    }
    impl Memory {
        fn new() -> Self {
            Self {
                words: [
                    (0x7DB58, 0),
                    (0x7DBB8, 5),
                    (0x7DBA0, 1),
                    (0x7DB88, 0),
                    (0x7DC74, 0),
                    (0x7F454, 0x23),
                    (0x7DFBC, 0x4000),
                    (0x80210, 0),
                    (0x80218, 0),
                    (0x80220, 0),
                    (0x7DB84, 0),
                    (0x7E124, 0),
                    (0x802B0, u32::MAX),
                    (0x7DBA4, 0),
                    (0x803F0, 0xFFFF),
                ]
                .into(),
                calls: vec![],
                stores: vec![],
            }
        }
    }
    impl Owner for Memory {
        fn read(&mut self, _: u32, a: u32, _: u8) -> Result<u32, ActorError> {
            self.words
                .get(&a)
                .copied()
                .ok_or_else(|| ActorError::Range(format!("unknown {a:x}")))
        }
        fn write(&mut self, p: u32, a: u32, _: u8, v: u32) -> Result<(), ActorError> {
            self.stores.push((p, a, v));
            self.words.insert(a, v);
            Ok(())
        }
        fn call(&mut self, c: Call) -> Result<u32, ActorError> {
            self.calls.push(c);
            Ok(0)
        }
    }
    #[test]
    fn table_scene_query_preserves_unknown_bytes_and_short_circuits() {
        let mut o = Memory::new();
        o.words.insert(0x844C0, 0x30100);
        o.words.insert(0x844C4, 3);
        for (i, value) in [5, 6, 7, 8, 9, 0].into_iter().enumerate() {
            o.words.insert(0x7CE4C + i as u32, value);
        }
        assert!(!query_24d84(&mut o).unwrap());
        o.words.insert(0x844C4, 7);
        o.words.remove(&0x7CE4F);
        assert!(query_24d84(&mut o).unwrap());
        o.words.insert(0x844C4, 3);
        assert!(matches!(query_24d84(&mut o), Err(ActorError::Range(_))));
        assert!(!o.words.contains_key(&0x7CE4F));
        o.words.insert(0x844C0, 0x40100);
        o.words.remove(&0x844C4);
        assert!(!query_24d84(&mut o).unwrap());
        assert!(o.calls.is_empty());
        assert!(o.stores.is_empty());
    }
    #[test]
    fn no_autosave_then_yes_warning_resets_before_selecting_the_book() {
        let mut o = Memory::new();
        assert_eq!(post(&mut o).unwrap(), 0);
        assert_eq!(o.words[&0x80220], 1);
        assert!(!o.calls.iter().any(|c| matches!(c, Call::ResetCurrent(_))));
        o.words.insert(0x7DB84, 1);
        o.calls.clear();
        assert_eq!(post(&mut o).unwrap(), 0);
        assert_eq!(o.words[&0x7DBC0], 2);
        let reset = o
            .calls
            .iter()
            .position(|c| *c == Call::ResetCurrent(u32::MAX))
            .unwrap();
        let progress = o
            .calls
            .iter()
            .position(|c| *c == Call::ProgressReset)
            .unwrap();
        let fade = o.calls.iter().position(|c| *c == Call::Fade).unwrap();
        assert!(reset < progress && progress < fade);
        assert_eq!(o.words[&0x8020C], 0);
        assert_eq!(o.words[&0x80210], 0);
    }
    #[test]
    fn declining_warning_keeps_progress_and_returns_to_first_dialog() {
        let mut o = Memory::new();
        o.words.insert(0x80220, 1);
        post(&mut o).unwrap();
        assert_eq!(o.words[&0x80220], 0);
        assert!(
            !o.calls
                .iter()
                .any(|c| matches!(c, Call::ResetCurrent(_) | Call::ProgressReset | Call::Fade))
        );
    }
    #[test]
    fn unknown_state_stops_at_confirm_without_resetting_current() {
        let mut o = Memory::new();
        o.words.insert(0x7F454, 0x25);
        assert!(
            matches!(post(&mut o),Err(ActorError::Unsupported{what,..})if what.contains("356B0"))
        );
        assert!(o.calls.is_empty());
        assert!(o.stores.is_empty());
    }
    #[test]
    fn missing_branch_byte_keeps_the_completed_confirmation_sound() {
        let mut o = Memory::new();
        o.words.remove(&0x80220);
        assert!(matches!(post(&mut o), Err(ActorError::Range(_))));
        assert_eq!(o.calls, [Call::SoundSelect(1), Call::SoundPlay]);
        assert!(!o.calls.iter().any(|c| matches!(c, Call::ResetCurrent(_))));
    }
}
