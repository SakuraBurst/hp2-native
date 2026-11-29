//! Mode-six entry282B4 and menu27220 over the actual current, graphics and sound owners.
use crate::ActorError;

/// A required source callee. Arguments contain only values established by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Scene reset275A4.
    Reset,
    ///119D0 with the checked executable name and direct16 image arguments.
    Image,
    ///17644(0,0,999,3).
    Wad,
    ///275D0(2).
    LoaderFade,
    ///283BC(100,120).
    Gate,
    ///1A094(pointer, x, r, g; b,0,y,0).
    Text {
        /// Actual language text pointer.
        pointer: u32,
        /// Horizontal coordinate.
        x: u32,
        /// Vertical coordinate.
        y: u32,
        /// One byte copied into all three source RGB arguments.
        color: u32,
    },
    ///11D7C background call at27390.
    Background,
    ///299A8.
    FadeActive,
    ///2B534(1).
    Fade,
    ///52C14(0, argument, 7E484).
    SoundSelect(u32),
    ///52B80(0, 7E484).
    SoundPlay,
}
/// Live mode-six memory and required native services; no successful missing calls.
pub trait Owner {
    /// Exact unsigned scalar load.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Exact completed scalar store.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    ///282D4..282FC: copy saved to current in groups of four words, retaining byte knownness.
    fn restore_saved(&mut self) -> Result<(), ActorError>;
    /// Execute the selected original callee.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}
/// Complete282B4, including its branch-delay store and the loader's actual return pointer.
pub fn entry(o: &mut impl Owner) -> Result<(), ActorError> {
    let retained = o.read(0x282CC, 0x84A88, 4)?;
    o.restore_saved()?;
    let frogs = o.read(0x28308, 0x84A7C, 4)?;
    o.write(0x28318, 0x84A88, 4, retained)?;
    if frogs < 0x6000 {
        o.write(0x28320, 0x84A7C, 4, 0x6000)?;
    }
    o.write(0x28328, 0x7DC96, 1, 0)?;
    o.call(Call::Reset)?;
    o.call(Call::Image)?;
    let world = o.call(Call::Wad)?;
    o.write(0x28380, 0x7E51C, 4, world)?;
    o.call(Call::LoaderFade)?;
    Ok(())
}
fn text(
    o: &mut impl Owner,
    pc: u32,
    pointer_pc: u32,
    offset: u32,
    x: u32,
    y: u32,
    color: u32,
) -> Result<(), ActorError> {
    let table = o.read(pc, 0x8034C, 4)?;
    let pointer = o.read(pointer_pc, table.wrapping_add(offset), 4)?;
    o.call(Call::Text {
        pointer,
        x,
        y,
        color,
    })?;
    Ok(())
}
/// Complete27220; nonzero return selects10160 and the table-selected next entry.
pub fn post(o: &mut impl Owner) -> Result<u32, ActorError> {
    if o.call(Call::Gate)? == 0 {
        let selected = o.read(0x27244, 0x7DC96, 1)? as u8 as i8;
        let (first, second, pc) = if selected == 0 {
            (0xA0, 0x40, 0x2725C)
        } else {
            (0x40, 0xA0, 0x27298)
        };
        text(
            o,
            pc,
            if selected == 0 { 0x27278 } else { 0x272B4 },
            0x2B0,
            120,
            205,
            first,
        )?;
        let table = o.read(0x272CC, 0x8034C, 4)?;
        let pointer = o.read(0x272E8, table.wrapping_add(0x298), 4)?;
        o.call(Call::Text {
            pointer,
            x: 300,
            y: 205,
            color: second,
        })?;
        text(o, 0x27300, 0x27318, 0x2B0, 121, 206, 0)?;
        text(o, 0x27330, 0x27348, 0x298, 301, 206, 0)?;
    }
    o.call(Call::Background)?;
    if o.read(0x2739C, 0x7DB58, 4)? != 0 {
        if o.call(Call::FadeActive)? == 0 {
            return Ok(0);
        }
        let selected = o.read(0x27534, 0x7DC96, 1)? as u8 as i8;
        match selected {
            0 => {
                o.write(0x2755C, 0x7DBB8, 4, 2)?;
                o.write(0x27564, 0x7DBC0, 4, 2)?;
            }
            1 => {
                o.write(0x27574, 0x7DBB8, 4, 1)?;
                o.write(0x2757C, 0x7DBC0, 4, 1)?;
                o.call(Call::Fade)?;
            }
            _ => return Ok(0),
        }
        return Ok(1);
    }
    let edges = o.read(0x273B0, 0x7DFBC, 4)?;
    if edges & 0x4000 != 0 {
        o.call(Call::Fade)?;
        o.write(0x273E4, 0x7E484, 4, 9)?;
        o.write(0x273F0, 0x7E492, 2, u32::MAX)?;
        o.write(0x273FC, 0x7E494, 4, 0x7F)?;
        sound_tail(o, 1)?;
        return Ok(0);
    }
    if edges & 0x80 != 0 && o.read(0x27414, 0x7DC96, 1)? as u8 as i8 != 0 {
        let counter = o.read(0x27438, 0x7FBF4, 4)?;
        o.write(0x27444, 0x7E484, 4, 9)?;
        o.write(0x27450, 0x7E492, 2, u32::MAX)?;
        o.write(0x2745C, 0x7DC96, 1, 0)?;
        o.write(0x27464, 0x7E494, 4, 0x7F)?;
        o.write(0x2746C, 0x7DBC8, 4, counter)?;
        o.call(Call::SoundSelect(0))?;
        o.call(Call::SoundPlay)?;
    }
    if o.read(0x27488, 0x7DFBC, 4)? & 0x20 != 0 && o.read(0x274A0, 0x7DC96, 1)? as u8 as i8 == 0 {
        let counter = o.read(0x274C8, 0x7FBF4, 4)?;
        o.write(0x274D4, 0x7DC96, 1, 1)?;
        o.write(0x274E0, 0x7E484, 4, 9)?;
        o.write(0x274EC, 0x7E492, 2, u32::MAX)?;
        o.write(0x274F8, 0x7E494, 4, 0x7F)?;
        o.write(0x27500, 0x7DBC8, 4, counter)?;
        sound_tail(o, 0)?;
    }
    Ok(0)
}
fn sound_tail(o: &mut impl Owner, argument: u32) -> Result<(), ActorError> {
    o.call(Call::SoundSelect(argument))?;
    o.call(Call::SoundPlay)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use std::collections::BTreeMap;
    struct TestOwner {
        words: BTreeMap<u32, u32>,
        saved: BTreeMap<u32, u32>,
        calls: Vec<Call>,
        stores: Vec<(u32, u32, u32)>,
        fade: u32,
    }
    impl TestOwner {
        fn new() -> Self {
            Self {
                words: [
                    (0x84A88, 77),
                    (0x84A7C, 0),
                    (0x7DC96, 0),
                    (0x7DB58, 0),
                    (0x7DFBC, 0),
                    (0x8034C, 0x90000),
                    (0x902B0, 0x92000),
                    (0x90298, 0x93000),
                    (0x7FBF4, 321),
                ]
                .into(),
                saved: [(0x84A88, 3), (0x84A7C, 0x2000)].into(),
                calls: Vec::new(),
                stores: Vec::new(),
                fade: 1,
            }
        }
    }
    impl Owner for TestOwner {
        fn read(&mut self, _: u32, a: u32, _: u8) -> Result<u32, ActorError> {
            self.words
                .get(&a)
                .copied()
                .ok_or_else(|| ActorError::Range(format!("missing {a:x}")))
        }
        fn write(&mut self, pc: u32, a: u32, _: u8, v: u32) -> Result<(), ActorError> {
            self.words.insert(a, v);
            self.stores.push((pc, a, v));
            Ok(())
        }
        fn restore_saved(&mut self) -> Result<(), ActorError> {
            for (&a, &v) in &self.saved {
                self.words.insert(a, v);
            }
            Ok(())
        }
        fn call(&mut self, c: Call) -> Result<u32, ActorError> {
            self.calls.push(c);
            Ok(match c {
                Call::Wad => 0x123456,
                Call::Gate => 0,
                Call::FadeActive => self.fade,
                _ => 0,
            })
        }
    }
    #[test]
    fn entry_restores_saved_keeps_counter_and_clamps_frogs_before_loading() {
        let mut o = TestOwner::new();
        entry(&mut o).unwrap();
        assert_eq!(o.words[&0x84A88], 77);
        assert_eq!(o.words[&0x84A7C], 0x6000);
        assert_eq!(
            o.stores,
            [
                (0x28318, 0x84A88, 77),
                (0x28320, 0x84A7C, 0x6000),
                (0x28328, 0x7DC96, 0),
                (0x28380, 0x7E51C, 0x123456)
            ]
        );
        assert_eq!(
            o.calls,
            [Call::Reset, Call::Image, Call::Wad, Call::LoaderFade]
        );
        o.saved.insert(0x84A7C, 0x8000);
        o.calls.clear();
        o.stores.clear();
        entry(&mut o).unwrap();
        assert_eq!(o.words[&0x84A7C], 0x8000);
        assert!(!o.stores.iter().any(|&(pc, _, _)| pc == 0x28320));
    }
    #[test]
    fn menu_switches_with_sound_and_retry_waits_for_actual_fade() {
        let mut o = TestOwner::new();
        o.words.insert(0x7DFBC, 0x20);
        assert_eq!(post(&mut o).unwrap(), 0);
        assert_eq!(o.words[&0x7DC96], 1);
        assert!(o.calls.ends_with(&[Call::SoundSelect(0), Call::SoundPlay]));
        o.calls.clear();
        o.words.insert(0x7DFBC, 0x80);
        post(&mut o).unwrap();
        assert_eq!(o.words[&0x7DC96], 0);
        o.calls.clear();
        o.words.insert(0x7DFBC, 0x4000);
        post(&mut o).unwrap();
        assert!(
            o.calls
                .ends_with(&[Call::Fade, Call::SoundSelect(1), Call::SoundPlay])
        );
        o.words.insert(0x7DB58, 1);
        o.fade = 0;
        assert_eq!(post(&mut o).unwrap(), 0);
        o.fade = 1;
        o.calls.clear();
        assert_eq!(post(&mut o).unwrap(), 1);
        assert_eq!(o.words[&0x7DBB8], 2);
        assert_eq!(o.words[&0x7DBC0], 2);
        assert!(!o.calls.contains(&Call::Fade));
        o.words.insert(0x7DC96, 1);
        o.calls.clear();
        assert_eq!(post(&mut o).unwrap(), 1);
        assert_eq!(o.words[&0x7DBB8], 1);
        assert!(o.calls.ends_with(&[Call::Fade]));
    }
    #[test]
    fn absent_text_pointer_is_typed_and_preserves_prior_calls() {
        let mut o = TestOwner::new();
        o.words.remove(&0x90298);
        assert!(matches!(post(&mut o), Err(ActorError::Range(_))));
        assert_eq!(
            o.calls,
            [
                Call::Gate,
                Call::Text {
                    pointer: 0x92000,
                    x: 120,
                    y: 205,
                    color: 0xA0
                }
            ]
        );
    }
}
