//! Original mode8 entry27BE4, frame28E44 and post25DF4 on the native World.
use crate::{
    ActorError,
    startup_main_menu::{self as menu, Call, Owner},
};

/// The27BE4 suffix after the complete nested27D54 world entry.
pub fn after_level(o: &mut impl Owner) -> Result<(), ActorError> {
    menu::after_level(o)?;
    o.call(Call::Image {
        name: 0x7D084,
        args: [0x100, 0x80, 0x180, 0x200, 0x100, 0x200, 0x1FE, 3],
    })?;
    o.write(0x27C40, 0x80350, 4, u32::MAX)?;
    for (pc, store, cell, bytes) in [
        (0x15FF4, 0x16000, 0x7F3AC, 0x288),
        (0x16004, 0x16014, 0x7FBFC, 0x3CC),
    ] {
        let base = o.call(Call::Allocate { pc, bytes })?;
        o.write(store, cell, 4, base)?;
    }
    o.write(0x27C54, 0x7E02C, 4, 1)
}
///28E44 before its final292C0 world-frame call.
pub fn frame(o: &mut impl Owner) -> Result<(), ActorError> {
    o.call(Call::Background)?;
    if o.call(Call::LanguageGate)? != 0 {
        return Ok(());
    }
    for (x, y, index) in [(0xFFFFFB00, 0x100, 0), (0, 0x144, 1), (0x500, 0x188, 2)] {
        let selected = o.read(
            [0x28E7C, 0x28EB0, 0x28EE0]
                .get(index as usize)
                .copied()
                .ok_or_else(|| ActorError::Range("language flag index".into()))?,
            0x802D0,
            4,
        )?;
        o.call(Call::Flag([x, 0, 0x800, 0x200, y, index, selected]))?;
    }
    let selected = o.read(0x28EF8, 0x802D0, 4)?;
    let (table_pc, pointer_pc, offset) = match selected {
        0 => (0x28F24, 0x28F2C, 0x2E0),
        1 => (0x28F3C, 0x28F44, 0x2E8),
        2 => (0x28F54, 0x28F5C, 0x2F0),
        _ => return Ok(()),
    };
    let table = o.read(table_pc, 0x8034C, 4)?;
    let pointer = o.read(pointer_pc, table.wrapping_add(offset), 4)?;
    o.call(Call::Centered { pointer, y: 224 })?;
    Ok(())
}
fn sound(o: &mut impl Owner, pcs: [u32; 3], arg: u32) -> Result<(), ActorError> {
    o.write(pcs[0], 0x7E484, 4, 9)?;
    o.write(pcs[1], 0x7E492, 2, u32::MAX)?;
    o.write(pcs[2], 0x7E494, 4, 127)?;
    o.call(Call::SoundSelect(arg))?;
    o.call(Call::SoundPlay)?;
    Ok(())
}
/// Complete25DF4, including automatic idle selection and the completed fade's mode11 stores.
pub fn post(o: &mut impl Owner) -> Result<u32, ActorError> {
    let fading = o.read(0x25DF8, 0x7DB58, 4)?;
    let mut selected = o.read(0x25E08, 0x802D0, 4)? as i32;
    if fading != 0 {
        if o.call(Call::FadeActive)? != 0 {
            o.call(Call::CardHeader)?;
            o.write(0x25FC4, 0x7DBB8, 4, 11)?;
            o.write(0x25FD0, 0x7DBBC, 4, 0)?;
            o.write(0x25FD8, 0x7E510, 1, 2)?;
            return Ok(1);
        }
        return Ok(0);
    }
    let counter = o.read(0x25E1C, 0x802CC, 4)?;
    let pad = o.read(0x25E24, 0x7DF14, 4)?;
    o.write(0x25E30, 0x802CC, 4, counter.wrapping_add(1))?;
    if pad != 0 {
        o.write(0x25E40, 0x802CC, 4, 0)?;
    }
    let idle = o.read(0x25E48, 0x802CC, 4)? as i32 >= 0x1C21;
    if idle || o.read(0x25E60, 0x7DFBC, 4)? & 0x4000 != 0 {
        sound(o, [0x25E88, 0x25E94, 0x25EA0], 1)?;
        o.call(Call::Fade)?;
        return Ok(0);
    }
    if o.read(0x25E60, 0x7DFBC, 4)? & 0x80 != 0 {
        sound(o, [0x25EE4, 0x25EF0, 0x25EFC], 0)?;
        selected = selected.wrapping_sub(1);
        if selected < 0 {
            selected = 2;
        }
    }
    // Source25F24 is a second independent test, including simultaneous left/right.
    if o.read(0x25F28, 0x7DFBC, 4)? & 0x20 != 0 {
        sound(o, [0x25F50, 0x25F5C, 0x25F68], 0)?;
        selected = selected.wrapping_add(1);
        if selected >= 3 {
            selected = 0;
        }
    }
    o.write(0x25F98, 0x802D0, 4, selected as u32)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use std::collections::BTreeMap;
    struct Memory {
        words: BTreeMap<u32, u32>,
        calls: Vec<Call>,
    }
    impl Owner for Memory {
        fn read(&mut self, _: u32, a: u32, _: u8) -> Result<u32, ActorError> {
            self.words
                .get(&a)
                .copied()
                .ok_or_else(|| ActorError::Range(format!("missing {a:x}")))
        }
        fn write(&mut self, _: u32, a: u32, _: u8, v: u32) -> Result<(), ActorError> {
            self.words.insert(a, v);
            Ok(())
        }
        fn call(&mut self, c: Call) -> Result<u32, ActorError> {
            self.calls.push(c);
            Ok(u32::from(c == Call::FadeActive))
        }
    }
    fn memory() -> Memory {
        Memory {
            words: [
                (0x7DB58, 0),
                (0x802D0, 0),
                (0x802CC, 0),
                (0x7DF14, 0),
                (0x7DFBC, 0),
            ]
            .into(),
            calls: vec![],
        }
    }
    #[test]
    fn directions_wrap_and_simultaneous_edges_execute_both_source_tests() {
        let mut m = memory();
        for (edge, want) in [
            (0x80, 2),
            (0x20, 0),
            (0x20, 1),
            (0x20, 2),
            (0x80, 1),
            (0xA0, 1),
        ] {
            m.words.insert(0x7DFBC, edge);
            post(&mut m).unwrap();
            assert_eq!(m.words[&0x802D0], want);
        }
        assert!(!m.calls.contains(&Call::Fade));
    }
    #[test]
    fn idle_selection_fades_then_initializes_card_before_mode_eleven() {
        let mut m = memory();
        m.words.insert(0x802CC, 0x1C20);
        assert_eq!(post(&mut m).unwrap(), 0);
        assert!(m.calls.contains(&Call::Fade));
        assert!(!m.words.contains_key(&0x7DBB8));
        m.words.insert(0x7DB58, 1);
        m.calls.clear();
        assert_eq!(post(&mut m).unwrap(), 1);
        assert_eq!(m.calls, [Call::FadeActive, Call::CardHeader]);
        assert_eq!(
            (m.words[&0x7DBB8], m.words[&0x7DBBC], m.words[&0x7E510]),
            (11, 0, 2)
        );
    }
    #[test]
    fn missing_input_preserves_counter_store_and_never_invents_selection() {
        let mut m = memory();
        m.words.remove(&0x7DFBC);
        assert!(matches!(post(&mut m), Err(ActorError::Range(_))));
        assert_eq!(m.words[&0x802CC], 1);
        assert!(m.calls.is_empty());
    }
}
