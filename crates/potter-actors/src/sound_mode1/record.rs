//! Source-time record access for the shared 511A0 algorithm.
use super::{ConstructInput, Store, StoreValue};
use crate::sound_command_storage::CommandStorageError;
use crate::sound_request::LogicalRecord;

pub(crate) trait Record {
    fn address(&self) -> u32;
    fn mode(&self) -> Result<u32, CommandStorageError>;
    fn flags(&self) -> Result<u32, CommandStorageError>;
    fn offset_48(&self) -> Result<Option<u32>, CommandStorageError>;
    fn sample(&self, bits: u32) -> StoreValue;
    fn cleared_sample(&self) -> StoreValue {
        StoreValue::Bits(0)
    }
    fn write(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: StoreValue,
    ) -> Result<(), CommandStorageError>;
    fn store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: StoreValue,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        self.write(pc, offset, width, value)?;
        observe(Store {
            pc,
            address: self.address().wrapping_add(offset),
            width,
            value,
        });
        Ok(())
    }
    fn clear_sample(
        &mut self,
        pc: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        self.store(pc, 0x44, 4, self.cleared_sample(), observe)
    }
}
pub(super) struct LegacyRecord<'a> {
    pub record: &'a mut LogicalRecord,
    pub input: ConstructInput<'a>,
}
impl Record for LegacyRecord<'_> {
    fn address(&self) -> u32 {
        self.input.record_address
    }
    fn mode(&self) -> Result<u32, CommandStorageError> {
        Ok(self.input.driver_mode)
    }
    fn flags(&self) -> Result<u32, CommandStorageError> {
        Ok(self.record.flags)
    }
    fn offset_48(&self) -> Result<Option<u32>, CommandStorageError> {
        Ok(self.record.stream_offset_48)
    }
    fn sample(&self, bits: u32) -> StoreValue {
        StoreValue::Sample {
            id: Some(self.input.sample),
            bits,
        }
    }
    fn cleared_sample(&self) -> StoreValue {
        StoreValue::Sample { id: None, bits: 0 }
    }
    fn write(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: StoreValue,
    ) -> Result<(), CommandStorageError> {
        let address = self.address().wrapping_add(offset);
        let record = &mut self.record;
        match (offset, value) {
            (0x44, StoreValue::Sample { id, .. }) => {
                record.sample = id;
                record.sample_known = true;
            }
            (0x18, StoreValue::StreamSlot(slot)) => {
                record.stream_slot_18 = Some(slot);
                record.stream_slot_known = true;
            }
            (0x40, StoreValue::Bits(v)) => record.schedule_mode = Some(v as u16),
            (0x24, StoreValue::Bits(v)) => record.rate_divisor = Some(v),
            (0x42, StoreValue::Bits(v)) => record.stream_flag = Some(v as u16),
            (0x3E, StoreValue::Bits(v)) => record.channel_count = v as u8,
            (0x3B, StoreValue::Bits(v)) => record.volume_select = Some(v as u8),
            (0x34, StoreValue::Bits(v)) => record.balance_right = Some(v),
            (0x30, StoreValue::Bits(v)) => record.balance_left = Some(v),
            (0x28, StoreValue::Bits(v)) => record.volume_left = v,
            (0x2C, StoreValue::Bits(v)) => record.volume_right = v,
            (0x3F, StoreValue::Bits(v)) => record.retry = Some(v as u8),
            (0x1C, StoreValue::Bits(v)) => record.flags = v,
            (0x20, StoreValue::Bits(v)) => record.pitch = v,
            _ => return Err(CommandStorageError::InvalidOffset { pc, address, width }),
        }
        Ok(())
    }
}
