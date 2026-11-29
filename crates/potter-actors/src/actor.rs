//! Guest structures as blocks of [`Value`] words: the 0x16C-byte object record, and the same
//! representation for the other structures the ported code reads (locals, the secondary animation
//! block, …).
//!
//! A block keeps the guest byte layout of its scalar fields (the code addresses them by offset and
//! width, and the script properties are offsets), while every word that holds an address is a
//! [`Ptr`] handle. Byte and halfword accesses work on integer words only; reading a pointer word
//! as a number is an error. A frame halfword store may resolve a prior pointer through the live
//! World guest map and preserve the other two bytes; without that resolver it remains an error.
//! A frame-backed block instead owns its [`crate::initial_objects::FrameBlocks`] directly and
//! routes every access through that one payload owner; [`Block::words`] deliberately returns no
//! mutable mirror for this variant.

use crate::ActorError;
use crate::value::{Ptr, Value};

/// Size of an object record (`0x0001A1728` and its neighbours are `0x16C` apart in the list memory).
pub const OBJECT_SIZE: usize = 0x16C;

/// A block of guest words.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Block {
    words: Vec<Value>,
    /// Four validity bits per inline word, absent when all bytes are explicit inputs.
    known: Option<Vec<u8>>,
    frames: Option<Box<crate::initial_objects::FrameBlocks>>,
    what: &'static str,
    /// Optional per-word access log (bit 0 read, bit 1 written) for comparisons with the reference.
    access: Option<std::cell::RefCell<Vec<u8>>>,
}

impl Block {
    /// A block of `bytes / 4` zero words.
    pub fn zeroed(bytes: usize, what: &'static str) -> Self {
        Block {
            words: vec![Value::ZERO; bytes / 4],
            known: None,
            frames: None,
            what,
            access: None,
        }
    }

    /// A block from words.
    pub fn from_words(words: Vec<Value>, what: &'static str) -> Self {
        Block {
            words,
            known: None,
            frames: None,
            what,
            access: None,
        }
    }

    /// Creates inline storage with no established bytes. Stores define only their actual width;
    /// reads of unwritten lanes fail rather than observing the backing allocation's zero bits.
    pub fn unknown(bytes: usize, what: &'static str) -> Self {
        Self {
            words: vec![Value::ZERO; bytes / 4],
            known: Some(vec![0; bytes / 4]),
            frames: None,
            what,
            access: None,
        }
    }

    /// A heap block whose only mutable payload owner is the supplied frame allocator.
    pub fn from_frame_blocks(
        frames: crate::initial_objects::FrameBlocks,
        what: &'static str,
    ) -> Self {
        Block {
            words: Vec::new(),
            known: None,
            frames: Some(Box::new(frames)),
            what,
            access: None,
        }
    }

    /// The shared frame owner, absent for an ordinary inline-word block.
    pub fn frame_blocks(&self) -> Option<&crate::initial_objects::FrameBlocks> {
        self.frames.as_deref()
    }

    /// Mutable access to the same frame owner used by every block read and write.
    pub fn frame_blocks_mut(&mut self) -> Option<&mut crate::initial_objects::FrameBlocks> {
        self.frames.as_deref_mut()
    }

    /// Starts logging word accesses (test instrumentation).
    pub fn log_access(&mut self) {
        self.access = Some(std::cell::RefCell::new(vec![0; self.len_bytes() / 4]));
    }

    /// The access log (bit 0 read, bit 1 written), if enabled.
    pub fn access_log(&self) -> Option<Vec<u8>> {
        self.access.as_ref().map(|a| a.borrow().clone())
    }

    fn note(&self, i: usize, bit: u8) {
        if let Some(a) = &self.access
            && let Some(f) = a.borrow_mut().get_mut(i)
        {
            *f |= bit;
        }
    }

    /// Size in bytes.
    pub fn len_bytes(&self) -> usize {
        self.frames.as_ref().map_or(self.words.len() * 4, |frames| {
            frames.capacity_words() as usize * 4
        })
    }

    fn frame_error(&self, error: crate::initial_objects::FrameError) -> ActorError {
        ActorError::Range(format!("{}: {error}", self.what))
    }

    fn frame_address(&self, offset: u32) -> Result<u32, ActorError> {
        let frames = self
            .frames
            .as_ref()
            .ok_or_else(|| ActorError::Range("frame owner missing".into()))?;
        let base = frames
            .guest_base_address()
            .ok_or_else(|| ActorError::Range(format!("{}: frame guest base missing", self.what)))?;
        base.checked_add(offset)
            .ok_or_else(|| ActorError::Range(format!("{}: frame address overflow", self.what)))
    }

    fn from_frame_value(
        value: crate::initial_objects::FramePayloadValue,
    ) -> Result<Value, ActorError> {
        match value {
            crate::initial_objects::FramePayloadValue::Word(value) => Ok(Value::Int(value as i32)),
            crate::initial_objects::FramePayloadValue::Dpsx(offset) => {
                Ok(Value::Ptr(Ptr::Dpsx(offset.0)))
            }
            crate::initial_objects::FramePayloadValue::Handle(pointer) => Ok(Value::Ptr(pointer)),
            crate::initial_objects::FramePayloadValue::Unknown => {
                Err(ActorError::Range("unknown frame payload".into()))
            }
        }
    }

    fn to_frame_value(
        value: Value,
    ) -> Result<crate::initial_objects::FramePayloadValue, ActorError> {
        match value {
            Value::Int(value) => Ok(crate::initial_objects::FramePayloadValue::Word(
                value as u32,
            )),
            Value::Ptr(Ptr::Dpsx(offset)) => Ok(crate::initial_objects::FramePayloadValue::Dpsx(
                crate::actor_init::DpsxOffset(offset),
            )),
            Value::Ptr(pointer) => Ok(crate::initial_objects::FramePayloadValue::Handle(pointer)),
        }
    }

    fn index(&self, offset: u32, width: u32) -> Result<usize, ActorError> {
        if !offset.is_multiple_of(width) {
            return Err(ActorError::Range(format!(
                "{}: unaligned {width}-byte access at {offset:#x}",
                self.what
            )));
        }
        let i = (offset / 4) as usize;
        if i >= self.words.len() {
            return Err(ActorError::Range(format!(
                "{}: offset {offset:#x} outside the {:#x}-byte block",
                self.what,
                self.len_bytes()
            )));
        }
        Ok(i)
    }

    fn require_known(&self, offset: u32, width: u32) -> Result<(), ActorError> {
        let index = self.index(offset, width)?;
        let mask = ((1u8 << width) - 1) << (offset & 3);
        if let Some(known) = &self.known
            && known.get(index).is_none_or(|bits| bits & mask != mask)
        {
            return Err(ActorError::Range(format!(
                "{}: unknown {width}-byte field at {offset:#x}",
                self.what
            )));
        }
        Ok(())
    }

    fn mark_known(&mut self, offset: u32, width: u32) -> Result<(), ActorError> {
        let index = self.index(offset, width)?;
        if let Some(known) = &mut self.known {
            let mask = ((1u8 << width) - 1) << (offset & 3);
            let bits = known
                .get_mut(index)
                .ok_or_else(|| ActorError::Range("inline byte validity".into()))?;
            *bits |= mask;
        }
        Ok(())
    }

    /// The word at `offset` as stored.
    pub fn value(&self, offset: u32) -> Result<Value, ActorError> {
        if self.frames.is_some() {
            let address = self.frame_address(offset)?;
            let value = self
                .frames
                .as_ref()
                .ok_or_else(|| ActorError::Range("frame owner missing".into()))?
                .read_word(address)
                .map_err(|error| self.frame_error(error))?;
            self.note((offset / 4) as usize, 1);
            return Self::from_frame_value(value);
        }
        let i = self.index(offset, 4)?;
        self.require_known(offset, 4)?;
        self.note(i, 1);
        self.words
            .get(i)
            .copied()
            .ok_or_else(|| ActorError::Range(self.what.into()))
    }

    /// Diagnostic live-word copy. Instrumented or cross-allocation reads retain the scalar path.
    pub(crate) fn word_snapshot(&self, start: u32, end: u32) -> Result<Vec<Value>, ActorError> {
        if start <= end
            && start & 3 == 0
            && end & 3 == 0
            && self.access.is_none()
            && let Some(frames) = &self.frames
            && let Ok(address) = self.frame_address(start)
            && let Some(values) = frames.read_word_span(address, (end - start) / 4)
        {
            return values
                .map_err(|error| self.frame_error(error))?
                .into_iter()
                .map(Self::from_frame_value)
                .collect();
        }
        (start..end)
            .step_by(4)
            .map(|offset| self.value(offset))
            .collect()
    }

    /// Stores a word (integer or handle).
    pub fn set_value(&mut self, offset: u32, v: Value) -> Result<(), ActorError> {
        if self.frames.is_some() {
            let address = self.frame_address(offset)?;
            let value = Self::to_frame_value(v)?;
            self.frames
                .as_mut()
                .ok_or_else(|| ActorError::Range("frame owner missing".into()))?
                .write_word_value(address, value)
                .map_err(|error| self.frame_error(error))?;
            self.note((offset / 4) as usize, 2);
            return Ok(());
        }
        let i = self.index(offset, 4)?;
        self.note(i, 2);
        let w = self
            .words
            .get_mut(i)
            .ok_or_else(|| ActorError::Range("block".into()))?;
        *w = v;
        self.mark_known(offset, 4)?;
        Ok(())
    }

    fn int_word(&self, offset: u32) -> Result<u32, ActorError> {
        if self.frames.is_some() {
            let address = self.frame_address(offset & !3)?;
            let value = self
                .frames
                .as_ref()
                .ok_or_else(|| ActorError::Range("frame owner missing".into()))?
                .read_word(address)
                .map_err(|error| self.frame_error(error))?;
            self.note((offset / 4) as usize, 1);
            return match value {
                crate::initial_objects::FramePayloadValue::Word(value) => Ok(value),
                crate::initial_objects::FramePayloadValue::Dpsx(pointer) => {
                    Err(ActorError::Kind(format!(
                        "{}: scalar access to the DPSX pointer word at {:#x} ({pointer:?})",
                        self.what,
                        offset & !3
                    )))
                }
                crate::initial_objects::FramePayloadValue::Handle(pointer) => {
                    Err(ActorError::Kind(format!(
                        "{}: scalar access to the pointer word at {:#x} ({pointer:?})",
                        self.what,
                        offset & !3
                    )))
                }
                crate::initial_objects::FramePayloadValue::Unknown => {
                    Err(ActorError::Range("unknown frame payload".into()))
                }
            };
        }
        let i = self.index(offset & !3, 4)?;
        self.note(i, 1);
        match self.words.get(i) {
            Some(Value::Int(v)) => Ok(*v as u32),
            Some(Value::Ptr(p)) => Err(ActorError::Kind(format!(
                "{}: scalar access to the pointer word at {:#x} ({p:?})",
                self.what,
                offset & !3
            ))),
            None => Err(ActorError::Range(self.what.into())),
        }
    }

    /// `lw` as an integer.
    pub fn u32(&self, offset: u32) -> Result<u32, ActorError> {
        if self.frames.is_some() {
            if !offset.is_multiple_of(4) {
                return Err(ActorError::Range(format!(
                    "{}: unaligned word {offset:#x}",
                    self.what
                )));
            }
            return self.int_word(offset);
        }
        self.index(offset, 4)?;
        self.require_known(offset, 4)?;
        self.int_word(offset)
    }

    /// Returns an integer word only when all four bytes are established. Invalid offsets and
    /// pointer words remain errors; unknown inline bytes are never read or defined.
    pub fn known_u32(&self, offset: u32) -> Result<Option<u32>, ActorError> {
        if let Some(frames) = &self.frames {
            let address = self.frame_address(offset)?;
            return frames
                .known_word(address)
                .map_err(|e| self.frame_error(e))?
                .map(|value| {
                    Self::from_frame_value(value)?
                        .int("known scalar word")
                        .map(|v| v as u32)
                })
                .transpose();
        }
        let index = self.index(offset, 4)?;
        if self
            .known
            .as_ref()
            .is_some_and(|known| known.get(index).is_none_or(|bits| bits & 15 != 15))
        {
            return Ok(None);
        }
        self.u32(offset).map(Some)
    }

    /// `lw` as a signed integer.
    pub fn i32(&self, offset: u32) -> Result<i32, ActorError> {
        Ok(self.u32(offset)? as i32)
    }

    /// `lhu`.
    pub fn u16(&self, offset: u32) -> Result<u16, ActorError> {
        if !offset.is_multiple_of(2) {
            return Err(ActorError::Range(format!(
                "{}: unaligned halfword {offset:#x}",
                self.what
            )));
        }
        if self.frames.is_some() {
            let next = offset
                .checked_add(1)
                .ok_or_else(|| ActorError::Range("halfword address overflow".into()))?;
            return Ok(u16::from_le_bytes([self.u8(offset)?, self.u8(next)?]));
        }
        self.require_known(offset, 2)?;
        let w = self.int_word(offset)?;
        Ok((w >> ((offset & 2) * 8)) as u16)
    }

    /// `lh`.
    pub fn i16(&self, offset: u32) -> Result<i16, ActorError> {
        Ok(self.u16(offset)? as i16)
    }

    /// `lbu`.
    pub fn u8(&self, offset: u32) -> Result<u8, ActorError> {
        if self.frames.is_some() {
            let address = self.frame_address(offset)?;
            let value = self
                .frames
                .as_ref()
                .ok_or_else(|| ActorError::Range("frame owner missing".into()))?
                .read_byte(address)
                .map_err(|error| self.frame_error(error))?;
            self.note((offset / 4) as usize, 1);
            return Ok(value);
        }
        self.require_known(offset, 1)?;
        let w = self.int_word(offset)?;
        Ok((w >> ((offset & 3) * 8)) as u8)
    }

    /// `sw` of an integer.
    pub fn set_u32(&mut self, offset: u32, v: u32) -> Result<(), ActorError> {
        self.set_value(offset, Value::Int(v as i32))
    }

    /// Checks an inline halfword destination without reading its residual byte values.
    pub(crate) fn check_inline_halfword_store(&self, offset: u32) -> Result<(), ActorError> {
        if self.frames.is_some() || !offset.is_multiple_of(2) {
            return Err(ActorError::Range(format!(
                "{}: invalid inline halfword destination {offset:#x}",
                self.what
            )));
        }
        let index = self.index(offset, 2)?;
        match self.words.get(index) {
            Some(Value::Int(_)) => Ok(()),
            Some(Value::Ptr(pointer)) => Err(ActorError::Kind(format!(
                "{}: halfword store to pointer word at {:#x} ({pointer:?})",
                self.what,
                offset & !3
            ))),
            None => Err(ActorError::Range(self.what.into())),
        }
    }

    /// `sh`, retaining strict pointer errors when no World resolver is supplied.
    pub fn set_u16(&mut self, offset: u32, v: u16) -> Result<(), ActorError> {
        self.set_u16_resolved(offset, v, |_| None)
    }

    /// `sh` with exact guest-bit resolution of a typed frame word before its partial overwrite.
    pub fn set_u16_resolved(
        &mut self,
        offset: u32,
        v: u16,
        resolve: impl FnOnce(Ptr) -> Option<u32>,
    ) -> Result<(), ActorError> {
        if !offset.is_multiple_of(2) {
            return Err(ActorError::Range(format!(
                "{}: unaligned halfword {offset:#x}",
                self.what
            )));
        }
        if self.frames.is_some() {
            let address = self.frame_address(offset)?;
            let next_address = address
                .checked_add(1)
                .ok_or_else(|| ActorError::Range("halfword address overflow".into()))?;
            let frames = self
                .frames
                .as_mut()
                .ok_or_else(|| ActorError::Range("frame owner missing".into()))?;
            // An aligned halfword stays in one payload word. Validate both lanes before the
            // first store, without reading or inventing the two untouched residual bytes.
            frames
                .resolve_guest_address(address, 1)
                .and_then(|_| frames.resolve_guest_address(next_address, 1))
                .map_err(|error| ActorError::Range(format!("{}: {error}", self.what)))?;
            let [low, high] = v.to_le_bytes();
            frames
                .write_byte_resolved(address, low, |value| match value {
                    crate::initial_objects::FramePayloadValue::Dpsx(offset) => {
                        resolve(Ptr::Dpsx(offset.0))
                    }
                    crate::initial_objects::FramePayloadValue::Handle(pointer) => resolve(pointer),
                    _ => None,
                })
                .and_then(|_| frames.write_byte(next_address, high))
                .map_err(|error| ActorError::Range(format!("{}: {error}", self.what)))?;
            self.note((offset / 4) as usize, 2);
            return Ok(());
        }
        let w = self.int_word(offset)?;
        let sh = (offset & 2) * 8;
        let nw = (w & !(0xFFFF << sh)) | (u32::from(v) << sh);
        self.set_inline_partial(offset, 2, nw)
    }

    /// `sb`.
    pub fn set_u8(&mut self, offset: u32, v: u8) -> Result<(), ActorError> {
        if self.frames.is_some() {
            let address = self.frame_address(offset)?;
            self.frames
                .as_mut()
                .ok_or_else(|| ActorError::Range("frame owner missing".into()))?
                .write_byte(address, v)
                .map_err(|error| self.frame_error(error))?;
            self.note((offset / 4) as usize, 2);
            return Ok(());
        }
        let w = self.int_word(offset)?;
        let sh = (offset & 3) * 8;
        let nw = (w & !(0xFF << sh)) | (u32::from(v) << sh);
        self.set_inline_partial(offset, 1, nw)
    }

    fn set_inline_partial(&mut self, offset: u32, width: u32, word: u32) -> Result<(), ActorError> {
        let index = self.index(offset, width)?;
        let slot = self
            .words
            .get_mut(index)
            .ok_or_else(|| ActorError::Range("inline partial store".into()))?;
        *slot = Value::Int(word as i32);
        self.mark_known(offset, width)?;
        self.note(index, 2);
        Ok(())
    }

    /// The handle stored at `offset`, `None` for a zero word.
    pub fn ptr(&self, offset: u32) -> Result<Option<Ptr>, ActorError> {
        match self.value(offset)? {
            Value::Ptr(p) => Ok(Some(p)),
            Value::Int(0) => Ok(None),
            Value::Int(v) => Err(ActorError::Kind(format!(
                "{}: the word at {offset:#x} is the integer {v:#x}, not a pointer",
                self.what
            ))),
        }
    }

    /// Inline backing words for diagnostics. For an unknown block these must be interpreted with
    /// [`Self::known_bytes`]; bits in an unknown lane are not an established guest value.
    /// Frame-backed blocks return no mirror;
    /// their actual payload is available through [`FrameBlocks::payload_snapshots`].
    ///
    /// [`FrameBlocks::payload_snapshots`]: crate::initial_objects::FrameBlocks::payload_snapshots
    pub fn words(&self) -> &[Value] {
        &self.words
    }

    /// Four low validity bits per inline word, or `None` when every inline byte is known.
    /// Frame-backed blocks expose validity through their frame payload snapshots instead.
    pub fn known_bytes(&self) -> Option<&[u8]> {
        self.known.as_deref()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod snapshot_tests {
    use super::*;
    use crate::initial_objects::{FrameBlocks, FramePayloadValue};

    fn scalar(block: &Block, start: u32, end: u32) -> Result<Vec<Value>, ActorError> {
        (start..end)
            .step_by(4)
            .map(|offset| block.value(offset))
            .collect()
    }

    #[test]
    fn snapshots_match_scalar_reads_for_handles_partial_bytes_and_invalid_spans() {
        let mut frames = FrameBlocks::reset_with_guest_base(96, 0x1000).unwrap();
        frames.allocate(16).unwrap();
        frames.allocate(8).unwrap();
        let mut block = Block::from_frame_blocks(frames, "snapshot differential");
        for word in 0..16 {
            block.set_u32(12 + word * 4, word * 12345).unwrap();
        }
        block.set_value(16, Value::Ptr(Ptr::Dpsx(0x612FC))).unwrap();
        block.set_value(20, Value::Ptr(Ptr::Object(17))).unwrap();
        block.set_u8(25, 0xAB).unwrap();
        // Typed handles, scalar subword writes and unknown residual allocations remain distinct.
        for start in [0, 4, 12, 13, 16, 20, 24, 64, 76, 88, 96, 376, 384] {
            for end in [start, start + 4, start + 8, start + 32, 400] {
                assert_eq!(
                    block.word_snapshot(start, end),
                    scalar(&block, start, end),
                    "{start:x}..{end:x}"
                );
            }
        }
        block.set_u32(16, 0).unwrap();
        for lane in 0..4 {
            block
                .frame_blocks_mut()
                .unwrap()
                .write_byte(0x1010 + lane, lane as u8)
                .unwrap();
        }
        assert_eq!(block.word_snapshot(12, 76), scalar(&block, 12, 76));
        assert_eq!(
            block.frame_blocks().unwrap().read_word(0x1010),
            Ok(FramePayloadValue::Word(0x03020100))
        );
    }

    #[test]
    fn snapshots_preserve_access_logging_and_released_allocation_errors() {
        let mut frames = FrameBlocks::reset_with_guest_base(48, 0x2000).unwrap();
        let allocation = frames.allocate(8).unwrap();
        let mut block = Block::from_frame_blocks(frames, "snapshot released");
        for word in 0..8 {
            block.set_u32(12 + word * 4, word).unwrap();
        }
        let mut logged = block.clone();
        block.log_access();
        logged.log_access();
        assert_eq!(block.word_snapshot(12, 44), scalar(&logged, 12, 44));
        assert_eq!(block.access_log(), logged.access_log());
        block
            .frame_blocks_mut()
            .unwrap()
            .free(allocation.id)
            .unwrap();
        assert_eq!(block.word_snapshot(12, 44), scalar(&block, 12, 44));
    }
}
