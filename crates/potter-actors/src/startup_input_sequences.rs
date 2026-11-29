//! Source10198: eight button sequences, their7CA38 cursors and7DBD8 toggle bits.
use crate::{
    ActorError,
    startup_main_menu::{Call, Owner},
};
/// Scan from the original unsigned a0 through sequence7. Reads do not poll the pad again.
/// Completed cursor/toggle/sound stores remain visible when a later source operation fails.
pub fn execute(o: &mut impl Owner, first: u32) -> Result<(), ActorError> {
    for index in first..8 {
        let cursor = 0x7CA38u32.wrapping_add(index.wrapping_mul(4));
        let table = 0x7C918u32.wrapping_add(index.wrapping_mul(36));
        let position = o.read(0x10208, cursor, 4)?;
        let edges = o.read(0x10210, 0x7DFBC, 4)? & 0xFFF0_FFFF;
        let expected = o.resource(0x10220, table.wrapping_add(position.wrapping_mul(4)), 4)?;
        if expected == edges {
            let next = position.wrapping_add(1);
            o.write(0x10230, cursor, 4, next)?;
            if o.resource(0x10240, table.wrapping_add(next.wrapping_mul(4)), 4)? != 0 {
                continue;
            }
            let bit = 1u32.wrapping_shl(index);
            let flags = o.read(0x10254, 0x7DBD8, 4)?;
            let flags = if flags & bit == 0 {
                flags | bit
            } else {
                flags & !bit
            };
            o.write(0x1028C, 0x7DBD8, 4, flags)?;
            o.write(0x10298, 0x7E484, 4, 9)?;
            o.write(0x102A4, 0x7E492, 2, u32::MAX)?;
            o.write(0x102B0, 0x7E494, 4, 127)?;
            o.call(Call::SoundSelect(2))?;
            o.call(Call::SoundPlay)?;
            o.write(0x102CC, cursor, 4, 0)?;
        } else {
            o.write(0x102D0, cursor, 4, 0)?;
            if o.resource(0x102D4, table, 4)? == edges {
                o.write(0x102E4, cursor, 4, 1)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct Memory {
        words: BTreeMap<u32, u32>,
        table: BTreeMap<u32, u32>,
        stores: Vec<(u32, u32, u8, u32)>,
        calls: Vec<Call>,
        fail_play: bool,
    }
    impl Memory {
        fn source() -> Self {
            let mut m = Self::default();
            for i in 0..8 {
                m.words.insert(0x7CA38 + i * 4, 0);
                m.table.insert(0x7C918 + i * 36, 0x8000);
            }
            m.words.insert(0x7DFBC, 0x10);
            m.words.insert(0x7DBD8, 0);
            m
        }
    }
    impl Owner for Memory {
        fn read(&mut self, _: u32, a: u32, _: u8) -> Result<u32, ActorError> {
            self.words
                .get(&a)
                .copied()
                .ok_or_else(|| ActorError::Range("missing sequence state".into()))
        }
        fn resource(&mut self, _: u32, a: u32, _: u8) -> Result<u32, ActorError> {
            self.table
                .get(&a)
                .copied()
                .ok_or_else(|| ActorError::Range("truncated sequence table".into()))
        }
        fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
            self.words.insert(a, v);
            self.stores.push((p, a, w, v));
            Ok(())
        }
        fn call(&mut self, c: Call) -> Result<u32, ActorError> {
            self.calls.push(c);
            if self.fail_play && c == Call::SoundPlay {
                Err(ActorError::Range("sound failure".into()))
            } else {
                Ok(0)
            }
        }
    }
    #[test]
    fn unsigned_outside_scan_performs_no_reads() {
        assert!(execute(&mut Memory::default(), u32::MAX).is_ok());
    }
    #[test]
    fn mismatch_restarts_at_matching_first_button() {
        let mut m = Memory::source();
        m.words.insert(0x7CA38, 2);
        m.table.insert(0x7C918, 0x10);
        m.table.insert(0x7C920, 0x40);
        execute(&mut m, 0).unwrap();
        assert_eq!(m.words.get(&0x7CA38), Some(&1));
        assert_eq!(m.stores.first(), Some(&(0x102D0, 0x7CA38, 4, 0)));
        assert_eq!(m.stores.get(1), Some(&(0x102E4, 0x7CA38, 4, 1)));
    }
    #[test]
    fn terminator_toggles_both_ways_and_plays_original_selection_two() {
        let mut m = Memory::source();
        m.table.insert(0x7C918, 0x10);
        m.table.insert(0x7C91C, 0);
        execute(&mut m, 0).unwrap();
        assert_eq!(m.words.get(&0x7DBD8), Some(&1));
        assert_eq!(m.calls, vec![Call::SoundSelect(2), Call::SoundPlay]);
        execute(&mut m, 0).unwrap();
        assert_eq!(m.words.get(&0x7DBD8), Some(&0));
        assert_eq!(m.words.get(&0x7CA38), Some(&0));
    }
    #[test]
    fn truncated_next_word_retains_increment_before_error() {
        let mut m = Memory::source();
        m.table.insert(0x7C918, 0x10);
        assert!(execute(&mut m, 0).is_err());
        assert_eq!(m.words.get(&0x7CA38), Some(&1));
        assert_eq!(m.words.get(&0x7DBD8), Some(&0));
        assert!(m.calls.is_empty());
    }
    #[test]
    fn failed_sound_keeps_toggle_and_does_not_reset_cursor() {
        let mut m = Memory::source();
        m.table.insert(0x7C918, 0x10);
        m.table.insert(0x7C91C, 0);
        m.fail_play = true;
        assert!(execute(&mut m, 0).is_err());
        assert_eq!(m.words.get(&0x7DBD8), Some(&1));
        assert_eq!(m.words.get(&0x7CA38), Some(&1));
    }
}
