//! Reached libmcrd task machine and its external slot-one BIOS device.
//!
//! BIOS `_card_info` requests deliver SwCARD/TIMOUT before the following VBlank callback sweep.
//! Unknown driver counters retain byte validity until the task resets them; no BIOS RAM is imported.
use crate::{ActorError, effect_nodes::Store};
use std::collections::BTreeMap;
const B: u32 = 0x8B944;
mod present;

/// Source-owned libmcrd words and the pending native device request.
#[derive(Default, hp2_checkpoint::Snapshot)]
pub struct Card {
    words: BTreeMap<u32, u32>,
    pending_timeout: bool,
    info_calls: u32,
    external: present::External,
}
impl Card {
    /// Executes the known writers in `16F38`, `63E48`, `6CB30`, `6CCE0`, `65060`.
    /// BIOS event handles are opaque native identities, not guest addresses.
    pub fn start(&mut self, mut emit: impl FnMut(Store)) -> Result<(), ActorError> {
        if !self.words.is_empty() {
            return crate::unsupported("MemCardStart twice");
        }
        for (pc, a, v) in [
            (0x16F48, 0x7DBEC, 0x200),
            (0x63E5C, B + 12, 0),
            (0x63E64, B + 0x44, 0),
            (0x6CB34, 0x79C6C, u32::MAX),
            (0x63E68, B, 0),
            (0x63E6C, B + 4, 0),
            (0x63E70, B + 8, 0),
            (0x63E80, B + 0x14, u32::MAX),
            (0x63E88, B + 0x4C, 1),
            (0x63E8C, B + 0x48, 1),
            (0x6506C, B + 0x44, 0x16E34),
            (0x16F74, 0x80208, 3),
        ] {
            self.put(pc, a, v, &mut emit);
        }
        // The unobserved counters retain unknown validity at the entry boundary.
        // 63FB0 establishes the selected counter when an Exist task starts.
        for (i, pc) in (0..8).zip([
            0x6CD28, 0x6CD4C, 0x6CD70, 0x6CD94, 0x6CDB8, 0x6CDDC, 0x6CE00, 0x6CE1C,
        ]) {
            self.put(pc, 0x8BCC0 + i * 4, i + 1, &mut emit);
        }
        self.clear_events(&mut emit);
        Ok(())
    }
    fn put(&mut self, pc: u32, address: u32, value: u32, emit: &mut impl FnMut(Store)) {
        self.words.insert(address, value);
        if self.external.device.present() && matches!(address, 0x80208 | 0x7DB90 | 0x7DBF0) {
            self.external.stores.push(Store {
                pc,
                address,
                width: 4,
                value,
            });
        }
        emit(Store {
            pc,
            address,
            width: 4,
            value,
        });
    }
    /// Reads only source-established words; unobserved counters and task slots remain unknown.
    pub fn word(&self, address: u32) -> Result<u32, ActorError> {
        self.words
            .get(&address)
            .copied()
            .ok_or_else(|| ActorError::Range(format!("libmcrd unknown word {address:#x}")))
    }
    /// Number of actual `_card_info` requests, for device diagnostics.
    pub const fn info_calls(&self) -> u32 {
        self.info_calls
    }
    fn clear_events(&mut self, emit: &mut impl FnMut(Store)) {
        for (pc, a) in [
            (0x6CF48, 0x8BCEC),
            (0x6CF58, 0x8BCE8),
            (0x6CF68, 0x8BCE4),
            (0x6CF78, 0x8BCE0),
            (0x6CF80, 0x8BCFC),
            (0x6CF90, 0x8BCF8),
            (0x6CFA0, 0x8BCF4),
            (0x6CFB0, 0x8BCF0),
        ] {
            self.put(pc, a, 0, emit);
        }
    }
    /// Executes `63EB8(0)` and the source four-word task-context initialization.
    pub fn exist(&mut self, channel: u32, mut emit: impl FnMut(Store)) -> Result<u32, ActorError> {
        if channel != 0 {
            return crate::unsupported("MemCardExist channel other than zero");
        }
        if (self.word(B)? as i32) > 0 {
            return Ok(0);
        }
        for (pc, a, v) in [
            (0x63EE4, B, 1),
            (0x63EE8, B + 4, 0),
            (0x63EEC, B + 8, 0),
            (0x63EF4, B + 0x10, channel),
            (0x6CB8C, 0x79C6C, 0),
            (0x6CB98, 0x8BCB0, 0x63F20),
        ] {
            self.put(pc, a, v, &mut emit);
        }
        for i in 0..4 {
            self.put(0x6CB9C, 0x8BC7C - i * 4, 0, &mut emit);
        }
        self.external.active = self.external.device.present();
        Ok(1)
    }
    /// Delivers the native BIOS timeout before the VSync-slot sweep; reads do not advance time.
    pub fn deliver_timeout(&mut self, mut emit: impl FnMut(Store)) {
        if std::mem::take(&mut self.pending_timeout) {
            self.put(0x6CC70, 0x8BCE8, 1, &mut emit);
        }
    }
    /// Executes `65354`, its `63F20` task and game callback `16E34`.
    pub fn vblank(&mut self, mut emit: impl FnMut(Store)) -> Result<(), ActorError> {
        if self.words.is_empty() {
            return Ok(());
        }
        if self.external.device.present() {
            return self.vblank_present(&mut emit);
        }
        if self.word(0x79C6C)? != u32::MAX {
            if self.word(0x8BCB0)? != 0x63F20 {
                return crate::unsupported("libmcrd unknown task callback");
            }
            let step = self.word(0x8BC70)?;
            match step {
                0 | 10 => {
                    if step == 0 {
                        self.put(0x63F88, 0x8B918, 0, &mut emit);
                        self.put(0x63F90, 0x8B914, 0, &mut emit);
                        // 63FAC observes the old counter, then resets the selected port counter.
                        if let Some(v) = self.words.get(&(B + 0x50)).copied() {
                            self.put(0x63FB8, 0x754F4, v, &mut emit);
                        }
                        self.put(0x63FB0, B + 0x50, 0, &mut emit);
                    }
                    self.clear_events(&mut emit);
                    self.pending_timeout = true;
                    self.info_calls = self.info_calls.wrapping_add(1);
                    self.put(0x63FE4, 0x8BC70, 11, &mut emit);
                }
                11 => {
                    let flags = (self.word(0x8BCE0)? != 0) as u32
                        | (((self.word(0x8BCE4)? != 0) as u32) << 1)
                        | (((self.word(0x8BCE8)? != 0) as u32) << 2)
                        | (((self.word(0x8BCEC)? != 0) as u32) << 3);
                    if flags != 0 {
                        if flags != 4 {
                            return crate::unsupported(format!(
                                "libmcrd 63F20 non-timeout flags {flags:#x}"
                            ));
                        }
                        self.clear_events(&mut emit);
                        self.put(0x64018, 0x8B918, 2, &mut emit);
                        let n = self.word(0x8B914)?.wrapping_add(1);
                        self.put(0x64128, 0x8B914, n, &mut emit);
                        if (n as i32) < 3 {
                            self.put(0x64180, 0x8BC70, 10, &mut emit);
                        } else {
                            self.put(0x64138, B + 0x48, 1, &mut emit);
                            self.put(0x64154, B + 4, 1, &mut emit);
                            self.put(0x6CC14, 0x79C6C, u32::MAX, &mut emit);
                            self.put(0x6538C, B + 8, 1, &mut emit);
                            let cmd = self.word(B)?;
                            let res = self.word(B + 4)?;
                            self.put(0x6539C, 0x8B934, cmd, &mut emit);
                            self.put(0x653A8, 0x8B938, res, &mut emit);
                            self.put(0x653AC, B, 0, &mut emit);
                            self.put(0x653B4, B + 4, 0, &mut emit);
                            if self.word(B + 0x44)? != 0x16E34 {
                                return crate::unsupported("libmcrd unknown game callback");
                            }
                            self.game_callback(res, &mut emit)?;
                        }
                    }
                }
                _ => return crate::unsupported(format!("libmcrd task step {step:#x}")),
            }
        }
        for a in [B + 0x50, B + 0x54] {
            if let Some(v) = self.words.get(&a).copied() {
                self.put(
                    if a == B + 0x50 { 0x653DC } else { 0x653EC },
                    a,
                    v.wrapping_add(1),
                    &mut emit,
                );
            }
        }
        Ok(())
    }
    /// Executes every result arm of the game's `16E34` table, preserving its sequential tests.
    pub fn game_callback(
        &mut self,
        res: u32,
        mut emit: impl FnMut(Store),
    ) -> Result<(), ActorError> {
        match res {
            0 => {
                for (from, to, pc) in [
                    (2, 4, 0x16EA8),
                    (5, 3, 0x16EC4),
                    (7, 9, 0x16EE4),
                    (8, 10, 0x16F08),
                ] {
                    if self.word(0x80208)? == from {
                        self.put(pc, 0x80208, to, &mut emit);
                        if from == 7 {
                            self.put(0x16EEC, 0x7DB90, 0, &mut emit);
                        }
                    }
                }
            }
            1 => {
                self.put(0x16E78, 0x80208, 2, &mut emit);
                self.put(0x16E80, 0x7DBF0, 0, &mut emit);
            }
            2 => {
                if self.word(0x80208)? == 7 {
                    self.put(0x16F2C, 0x80208, 11, &mut emit);
                }
            }
            4 => self.put(0x16E64, 0x80208, 5, &mut emit),
            _ => {}
        }
        Ok(())
    }
    /// `65074`: polling mode, or nonblocking idle mode zero. Unwritten output pointers return None.
    pub fn sync(
        &mut self,
        mode: u32,
        mut emit: impl FnMut(Store),
    ) -> Result<(i32, Option<u32>, Option<u32>), ActorError> {
        let cmd = self.word(B)?;
        let res = self.word(B + 4)?;
        let done = self.word(B + 8)?;
        if cmd == 0 && done == 0 {
            return Ok((-1, None, None));
        }
        if mode == 0 && done == 0 {
            return crate::unsupported("MemCardSync(0) operation in flight");
        }
        if done == 0 {
            return Ok((0, Some(cmd), Some(res)));
        }
        let cmd = self.word(0x8B934)?;
        let res = self.word(0x8B938)?;
        self.put(
            if mode == 0 { 0x65110 } else { 0x65180 },
            B + 8,
            0,
            &mut emit,
        );
        Ok((1, Some(cmd), Some(res)))
    }
}
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn game_result_table_covers_all_five_source_arms() {
        let mut c = Card::default();
        c.start(|_| {}).unwrap();
        for (from, res, to) in [
            (2, 0, 4),
            (5, 0, 3),
            (7, 0, 9),
            (8, 0, 10),
            (3, 0, 3),
            (9, 1, 2),
            (7, 2, 11),
            (6, 2, 6),
            (7, 3, 7),
            (2, 4, 5),
            (7, 5, 7),
        ] {
            c.put(0, 0x80208, from, &mut |_| {});
            c.game_callback(res, |_| {}).unwrap();
            assert_eq!(c.word(0x80208).unwrap(), to);
        }
    }
    #[test]
    fn absent_card_finishes_after_six_vblanks() {
        let mut c = Card::default();
        c.start(|_| {}).unwrap();
        assert_eq!(c.word(0x79C6C).unwrap(), u32::MAX);
        assert!(c.word(B + 0x50).is_err());
        assert_eq!(c.word(B + 0x14).unwrap(), u32::MAX);
        assert_eq!(c.word(B + 0x48).unwrap(), 1);
        assert_eq!(c.sync(0, |_| {}).unwrap().0, -1);
        c.exist(0, |_| {}).unwrap();
        assert!(c.sync(0, |_| {}).is_err());
        for i in 0..6 {
            c.deliver_timeout(|_| {});
            c.vblank(|_| {}).unwrap();
            if i < 5 {
                assert_eq!(c.sync(1, |_| {}).unwrap().0, 0);
            }
        }
        assert_eq!(c.info_calls(), 3);
        assert_eq!(c.sync(1, |_| {}).unwrap(), (1, Some(1), Some(1)));
        assert_eq!(c.word(0x80208).unwrap(), 2);
        assert_eq!(c.sync(0, |_| {}).unwrap().0, -1);
        assert!(c.exist(16, |_| {}).is_err());
    }
}

/// Reached libmcrd requests; addresses are guest buffers, never native pointers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// Source6528C/6D54C raw directory formatting, invoked only by the game.
    Format,
    /// Completed65074 result, used by the caller's original callback.
    Result,
    /// Source game callback state, shared with16E34.
    GameState(u32),
    /// Current game callback state on its physical owner.
    State,
    /// Source-initialized card-owned word (for example16F48's file header size).
    Word(u32),
    /// Source65190 directory allocation, before64BE4 starts the file-data task.
    Allocate {
        /// Guest filename.
        name: u32,
        /// Number of card blocks.
        blocks: u32,
    },
    /// MemCardExist(0).
    Exist,
    /// MemCardAccept(0).
    Accept,
    /// MemCardGetDirentry(0,"*",destination,count,0,15).
    Directory {
        /// Original DIRENTRY array.
        destination: u32,
        /// Original count output.
        count: u32,
    },
    /// MemCardOpen(0,name,mode).
    Open {
        /// Guest filename.
        name: u32,
        /// Original access mode.
        mode: u32,
    },
    /// MemCardClose.
    Close,
    /// MemCardReadData or MemCardWriteData.
    Transfer {
        /// Guest data buffer.
        buffer: u32,
        /// File byte offset.
        offset: u32,
        /// Byte length.
        len: u32,
        /// Direction.
        write: bool,
    },
    /// MemCardCreateFile plus whole-file write.
    Create {
        /// Guest filename.
        name: u32,
        /// Guest data buffer.
        buffer: u32,
        /// Byte length.
        len: u32,
    },
}

/// One source6D54C format payload, before its BIOS write.
/// The MC identifier is committed only by frame zero, after frames1..35.
pub(crate) fn format_frame(frame: u32) -> Result<[u8; 128], ActorError> {
    let mut bytes = [0u8; 128];
    match frame {
        0 => bytes
            .get_mut(..2)
            .ok_or_else(|| ActorError::Range("format header".into()))?
            .copy_from_slice(b"MC"),
        1..=15 => {
            *bytes
                .first_mut()
                .ok_or_else(|| ActorError::Range("format directory".into()))? = 0xA0;
            bytes
                .get_mut(8..10)
                .ok_or_else(|| ActorError::Range("format chain".into()))?
                .fill(0xFF);
        }
        16..=35 => bytes
            .get_mut(..4)
            .ok_or_else(|| ActorError::Range("format bad sectors".into()))?
            .fill(0xFF),
        _ => return crate::unsupported("6D54C format frame outside source loops"),
    }
    let xor = bytes.iter().fold(0, |a, b| a ^ b);
    *bytes
        .last_mut()
        .ok_or_else(|| ActorError::Range("format checksum".into()))? = xor;
    Ok(bytes)
}

#[cfg(test)]
mod format077_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    #[test]
    fn source_format_payloads_and_bounds() {
        use super::format_frame;
        for frame in 0..36 {
            let bytes = format_frame(frame).unwrap();
            assert_eq!(bytes.iter().fold(0, |a, b| a ^ b), 0);
            if frame > 15 {
                assert_eq!(&bytes[..4], &[0xFF; 4]);
                assert!(bytes[4..127].iter().all(|b| *b == 0));
            }
        }
        assert!(format_frame(36).is_err());
        assert!(format_frame(u32::MAX).is_err());
    }
}
