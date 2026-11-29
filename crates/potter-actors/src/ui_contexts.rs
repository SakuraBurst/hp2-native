//! The two persistent context records initialized by `fn_00059028`.
//!
//! Only the source reset fields and checked reads are established here. This is not a text,
//! dialogue or audio backend. Unwritten bytes remain unknown, including the fourth byte of the
//! word containing the status byte read by property 174.

use crate::ActorError;
use crate::actor::Block;
use crate::effect_nodes::Store;

/// First context passed to `fn_00058FF4` at `0x00059038`.
pub const FIRST_CONTEXT: u32 = 0x0007_E558;
/// Second context passed to `fn_00058FF4` at `0x00059048`.
pub const SECOND_CONTEXT: u32 = 0x0007_EBCC;
const CONTEXT_BYTES: usize = 0x5F4;

/// Single mutable owner of the two source context records.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct UiContexts {
    records: [Block; 2],
}

impl Default for UiContexts {
    fn default() -> Self {
        Self::unknown()
    }
}

impl UiContexts {
    /// Adopt actual sparse context storage after its source reset. Partial-word validity and
    /// untouched prior values are copied exactly; the caller retires the old storage on commit.
    pub(crate) fn adopt_globals(
        globals: &crate::engine_globals::Globals,
    ) -> Result<Self, ActorError> {
        let mut contexts = Self::unknown();
        for (base, record) in [FIRST_CONTEXT, SECOND_CONTEXT]
            .into_iter()
            .zip(&mut contexts.records)
        {
            for offset in 0..CONTEXT_BYTES as u32 {
                let address = base + offset;
                if let Some(byte) = globals
                    .bytes(address & !3)
                    .get((address & 3) as usize)
                    .copied()
                    .flatten()
                {
                    record.set_u8(offset, byte)?;
                }
            }
        }
        Ok(contexts)
    }
    /// Creates unknown storage; this does not imply execution of any initializer.
    pub fn unknown() -> Self {
        Self {
            records: [
                Block::unknown(CONTEXT_BYTES, "first UI context"),
                Block::unknown(CONTEXT_BYTES, "second UI context"),
            ],
        }
    }

    /// Executes both ordered reset calls of `fn_00059028`, retaining every unwritten byte.
    /// Observations are issued only after each complete source store, including JR delay 59024.
    pub fn reset_observed(&mut self, mut observe: impl FnMut(Store)) -> Result<(), ActorError> {
        for (base, block) in [FIRST_CONTEXT, SECOND_CONTEXT]
            .into_iter()
            .zip(&mut self.records)
        {
            for (pc, offset, width, value) in [
                (0x58FF8, 0x5A8, 2, 0x1000),
                (0x59000, 0, 1, 0),
                (0x59004, 1, 1, 0),
                (0x59008, 2, 1, 0),
                (0x5900C, 0x5CA, 2, 0),
                (0x59010, 0x5B0, 4, 0),
                (0x59014, 0x5B4, 4, u32::MAX),
                (0x59018, 0x5B8, 4, 0),
                (0x5901C, 0x5E0, 4, 0),
                (0x59024, 0x5F0, 4, 0),
            ] {
                match width {
                    1 => block.set_u8(offset, value as u8)?,
                    2 => block.set_u16(offset, value as u16)?,
                    _ => block.set_u32(offset, value)?,
                }
                observe(Store {
                    pc,
                    address: base.wrapping_add(offset),
                    width,
                    value,
                });
            }
        }
        Ok(())
    }

    fn locate(&self, address: u32) -> Result<(&Block, u32), ActorError> {
        [FIRST_CONTEXT, SECOND_CONTEXT]
            .into_iter()
            .zip(&self.records)
            .find_map(|(base, block)| {
                address
                    .checked_sub(base)
                    .filter(|offset| *offset < CONTEXT_BYTES as u32)
                    .map(|offset| (block, offset))
            })
            .ok_or_else(|| ActorError::Range(format!("UI context address {address:#010x}")))
    }

    /// Reads an established byte without requiring its adjacent bytes to be known.
    pub fn read_byte(&self, address: u32) -> Result<u8, ActorError> {
        let (block, offset) = self.locate(address)?;
        block.u8(offset)
    }

    /// Reads an established aligned word; partial words remain unavailable as words.
    pub fn read_word(&self, address: u32) -> Result<u32, ActorError> {
        let (block, offset) = self.locate(address)?;
        block.u32(offset)
    }

    /// Reads an established aligned halfword without requiring the adjacent halfword.
    pub fn read_half(&self, address: u32) -> Result<u16, ActorError> {
        let (block, offset) = self.locate(address)?;
        block.u16(offset)
    }

    /// Completes a source store on the same context payload used by its status consumers.
    pub fn write_observed(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
        mut observe: impl FnMut(Store),
    ) -> Result<(), ActorError> {
        let (block, offset) = [FIRST_CONTEXT, SECOND_CONTEXT]
            .into_iter()
            .zip(&mut self.records)
            .find_map(|(base, block)| {
                address
                    .checked_sub(base)
                    .filter(|offset| *offset < CONTEXT_BYTES as u32)
                    .map(|offset| (block, offset))
            })
            .ok_or_else(|| ActorError::Range(format!("UI context address {address:#010x}")))?;
        match width {
            1 => block.set_u8(offset, value as u8)?,
            2 => block.set_u16(offset, value as u16)?,
            4 => block.set_u32(offset, value)?,
            _ => {
                return Err(ActorError::Range(format!(
                    "UI context store width {width} at {pc:#x}"
                )));
            }
        }
        observe(Store {
            pc,
            address,
            width,
            value,
        });
        Ok(())
    }

    /// Executes the source no-active-context exits of `59060` on either original record.
    /// A live record with no exit flag retains a typed boundary at `590A0` before its next load.
    pub fn service_59060(
        &mut self,
        base: u32,
        observe: impl FnMut(Store),
    ) -> Result<(), ActorError> {
        if !matches!(base, FIRST_CONTEXT | SECOND_CONTEXT) {
            return Err(ActorError::Range(format!(
                "59060 foreign UI context {base:#x}"
            )));
        }
        if self.read_byte(base)? as i8 == 0 {
            return Ok(());
        }
        if self.read_half(base.wrapping_add(0x5A8))? != 0 {
            // Unconditional-jump delay slot 5909C, before the common return at 5948C.
            return self.write_observed(0x5909C, base, 1, 0, observe);
        }
        Err(ActorError::Unsupported {
            what: "active UI context service at 590A0".into(),
            site: None,
        })
    }
}
