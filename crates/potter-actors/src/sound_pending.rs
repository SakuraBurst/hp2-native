//! The single global command payload at `7E078`, shared by every native sound driver.
//! Per-driver current commands and queue copies are separate source allocations. Only explicit
//! writes establish bytes here; constructing a driver does not clear residual words or high16.
use crate::sound_command_storage::{CommandStorageError, RawPayload, Store};

/// Original `gp+0x1760` command address.
pub const ADDRESS: u32 = 0x7E078;

/// Move-only owner of the global pending command; no per-driver copy is stored here.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Pending {
    payload: RawPayload,
}
impl Default for Pending {
    fn default() -> Self {
        Self::unknown()
    }
}
impl Pending {
    /// Creates the shared payload before any reaching constructor/request writer.
    pub const fn unknown() -> Self {
        Self {
            payload: RawPayload::unknown(),
        }
    }
    /// Borrows the actual bytes for original four-word queue copying or strict numeric reads.
    pub const fn payload(&self) -> &RawPayload {
        &self.payload
    }
    /// Performs one source-width store and returns its actual completed before/after bytes.
    pub fn store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, CommandStorageError> {
        let store = self.payload.store_bits(pc, offset, width, value)?;
        Ok(Store {
            pc: store.pc,
            address: ADDRESS.wrapping_add(store.offset),
            width: store.width,
            before: store.before,
            after: store.after,
        })
    }
}
