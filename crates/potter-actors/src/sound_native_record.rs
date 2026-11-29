//! Record access shared by the explicit legacy component and the native payload owner.
use crate::sound_command_storage::CommandStorageError;
use crate::sound_context_owner::SoundContextOwner;
use crate::sound_loader_read::{BufferFailure, BufferPlatform, NativeBuffers};
use crate::sound_mode1::{
    ConstructError, ConstructOutcome, Record, Store, StoreValue, construct_record,
};
use crate::sound_native_driver::{Driver, PayloadAccess};

/// Borrowed descriptor and actual raw record selected by the native caller of `511A0`.
#[derive(Clone, Copy, Debug)]
pub struct NativeConstructInput<'a> {
    /// Exact record allocation address in the supplied driver.
    pub record_address: u32,
    /// Actual resource descriptor address stored at record `+44` before any mode read.
    pub descriptor_address: u32,
    /// Descriptor payload, read only at the original source instructions.
    pub descriptor: &'a [u8],
    /// Original `a3`, selecting context part `+148` for four and `+158` otherwise.
    pub argument_2c: u32,
}

/// Runs the same constructor against actual driver, stream and buffer owners.
/// Driver mode and record fields are read at their original source points, never preloaded into
/// a semantic record. Platform readiness/critical operations remain required services.
pub fn construct_native_511a0<P: BufferPlatform>(
    driver: &mut Driver,
    context: &mut SoundContextOwner,
    input: NativeConstructInput<'_>,
    platform: &mut P,
    loop_budget: usize,
    observe: impl FnMut(Store),
) -> Result<ConstructOutcome, ConstructError<BufferFailure<P::Error>>> {
    driver
        .check_context(context.core())
        .map_err(|_| ConstructError::ContextMismatch)?;
    if !driver
        .records()
        .iter()
        .any(|r| r.address() == input.record_address)
    {
        return Err(ConstructError::Record(
            CommandStorageError::ForeignAddress {
                pc: 0x511B4,
                address: input.record_address.wrapping_add(0x44),
            },
        ));
    }
    let (core, buffers, streams) = context.parts_mut();
    let access = driver
        .payload_access(core)
        .map_err(|_| ConstructError::ContextMismatch)?;
    let record = NativeRecord {
        access,
        address: input.record_address,
    };
    construct_record(
        record,
        input.descriptor_address,
        input.descriptor,
        input.argument_2c,
        streams,
        &mut NativeBuffers::new(buffers, platform, loop_budget),
        observe,
    )
}

struct NativeRecord<'a> {
    access: PayloadAccess<'a>,
    address: u32,
}
impl Record for NativeRecord<'_> {
    fn address(&self) -> u32 {
        self.address
    }
    fn mode(&self) -> Result<u32, CommandStorageError> {
        self.access
            .read(0x511B8, self.access.address().wrapping_add(0x4C), 4)
    }
    fn flags(&self) -> Result<u32, CommandStorageError> {
        self.access
            .read(0x51214, self.address.wrapping_add(0x1C), 4)
    }
    fn offset_48(&self) -> Result<Option<u32>, CommandStorageError> {
        self.access
            .read(0x5123C, self.address.wrapping_add(0x48), 4)
            .map(Some)
    }
    fn sample(&self, bits: u32) -> StoreValue {
        StoreValue::Bits(bits)
    }
    fn write(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: StoreValue,
    ) -> Result<(), CommandStorageError> {
        let bits = match value {
            StoreValue::Bits(bits)
            | StoreValue::Sample { bits, .. }
            | StoreValue::Buffer { bits, .. } => bits,
            StoreValue::StreamSlot(slot) => slot.guest_address(),
        };
        self.access
            .store(pc, self.address.wrapping_add(offset), width, bits)?;
        Ok(())
    }
}
