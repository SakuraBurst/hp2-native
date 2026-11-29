//! Byte-valid mutable request record shared by the reached startup sound wrappers.

use crate::ActorError;
use crate::actor::Block;
use crate::effect_nodes::Store;

/// Original request storage, distinct from any logical driver or voice record.
pub const ADDRESS: u32 = 0x0007_F7B8;
/// Bytes occupied by the request through its producer argument at `+0x2C`.
pub const BYTES: usize = 0x30;

/// One request owner. Creating it does not execute an initializer or establish zero bytes.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Scratch {
    bytes: Block,
}

impl Default for Scratch {
    fn default() -> Self {
        Self::unknown()
    }
}

impl Scratch {
    pub(crate) fn adopt_globals(
        globals: &crate::engine_globals::Globals,
    ) -> Result<Self, ActorError> {
        let mut out = Self::unknown();
        for offset in 0..BYTES as u32 {
            let address = ADDRESS + offset;
            if let Some(byte) = globals
                .bytes(address & !3)
                .get((address & 3) as usize)
                .copied()
                .flatten()
            {
                out.bytes.set_u8(offset, byte)?;
            }
        }
        Ok(out)
    }
    /// Allocates unknown request bytes. Reaching writes establish validity individually.
    pub fn unknown() -> Self {
        Self {
            bytes: Block::unknown(BYTES, "startup sound request"),
        }
    }

    /// Executes only the request resets at `10B3C`, `10B44` and `10B4C`.
    /// The enclosing loader and the residual request fields are separate reaching history.
    pub fn reset_for_level(&mut self, mut observe: impl FnMut(Store)) -> Result<(), ActorError> {
        self.write_word(0x10B3C, 0, 0, &mut observe)?;
        self.write_word(0x10B44, 8, 0, &mut observe)?;
        self.write_half(0x10B4C, 0x0E, u16::MAX, observe)
    }

    pub(crate) fn restore_globals(
        &self,
        globals: &mut crate::engine_globals::Globals,
    ) -> Result<(), ActorError> {
        for offset in 0..BYTES as u32 {
            if let Ok(byte) = self.bytes.u8(offset) {
                globals.write(0, ADDRESS + offset, 1, u32::from(byte))?;
            }
        }
        Ok(())
    }

    /// Reads an aligned known request word, without replacing missing bytes by zero.
    pub fn word(&self, offset: u32) -> Result<u32, ActorError> {
        self.bytes.u32(offset)
    }

    /// Reads an aligned known request halfword independently of its neighboring halfword.
    pub fn half(&self, offset: u32) -> Result<u16, ActorError> {
        self.bytes.u16(offset)
    }

    /// Completes a source word store and then reports it.
    pub fn write_word(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        mut observe: impl FnMut(Store),
    ) -> Result<(), ActorError> {
        self.bytes.set_u32(offset, value)?;
        observe(Store {
            pc,
            address: ADDRESS.wrapping_add(offset),
            width: 4,
            value,
        });
        Ok(())
    }

    /// Completes a source halfword store, preserving the other bytes and their validity.
    pub fn write_half(
        &mut self,
        pc: u32,
        offset: u32,
        value: u16,
        mut observe: impl FnMut(Store),
    ) -> Result<(), ActorError> {
        self.bytes.set_u16(offset, value)?;
        observe(Store {
            pc,
            address: ADDRESS.wrapping_add(offset),
            width: 2,
            value: u32::from(value),
        });
        Ok(())
    }
}

/// Short-borrow request access shared by the main scratch record and the auxiliary UI request.
/// Implementations keep byte validity in their actual physical owner; no request mirror is required.
pub trait Request {
    /// Physical base used by completed store observations.
    fn address(&self) -> u32;
    /// Reads a known aligned word.
    fn word(&self, offset: u32) -> Result<u32, ActorError>;
    /// Reads a known aligned halfword.
    fn half(&self, offset: u32) -> Result<u16, ActorError>;
    /// Completes a word store before observing it.
    fn write_word(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError>;
    /// Completes a halfword store before observing it.
    fn write_half(
        &mut self,
        pc: u32,
        offset: u32,
        value: u16,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError>;
}
impl Request for Scratch {
    fn address(&self) -> u32 {
        ADDRESS
    }
    fn word(&self, offset: u32) -> Result<u32, ActorError> {
        self.word(offset)
    }
    fn half(&self, offset: u32) -> Result<u16, ActorError> {
        self.half(offset)
    }
    fn write_word(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        self.write_word(pc, offset, value, observe)
    }
    fn write_half(
        &mut self,
        pc: u32,
        offset: u32,
        value: u16,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        self.write_half(pc, offset, value, observe)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod transfer_tests {
    use super::*;
    #[test]
    fn retired_request_transfer_keeps_isolated_bytes_without_reading_their_neighbors() {
        let mut scratch = Scratch::unknown();
        scratch.bytes.set_u8(1, 0xA5).unwrap();
        scratch.bytes.set_u8(0x2F, 0x5A).unwrap();
        let mut globals = crate::engine_globals::Globals::new();
        scratch.restore_globals(&mut globals).unwrap();
        assert_eq!(globals.bytes(ADDRESS), [None, Some(0xA5), None, None]);
        assert_eq!(
            globals.bytes(ADDRESS + 0x2C),
            [None, None, None, Some(0x5A)]
        );
        let restored = Scratch::adopt_globals(&globals).unwrap();
        assert_eq!(restored, scratch);
    }
}
