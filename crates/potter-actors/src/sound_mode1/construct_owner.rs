//! Shared `511A0` source flow with short borrows around callback-capable services.
use std::sync::atomic::Ordering;

use super::{
    BufferId, BufferService, ConstructError, ConstructOutcome, NEXT_EPOCH, Record, RequestOutcome,
    STREAM_SLOT_STRIDE, Store, StoreValue, StreamContext, StreamError, StreamSlot, StreamSlotId,
    descriptor_half, descriptor_word, slot_address,
};
use crate::sound_command_storage::CommandStorageError;

pub(crate) trait Owner {
    type ServiceError;

    fn record_address(&self) -> u32;
    fn sample(&self, descriptor_address: u32) -> StoreValue;
    fn record_mode(&self) -> Result<u32, CommandStorageError>;
    fn record_flags(&self) -> Result<u32, CommandStorageError>;
    fn record_offset_48(&self) -> Result<Option<u32>, CommandStorageError>;
    fn record_store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: StoreValue,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError>;
    fn record_clear_sample(
        &mut self,
        pc: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError>;
    fn stream(&self) -> &StreamContext;
    fn stream_mut(&mut self) -> &mut StreamContext;
    fn buffer_request(
        &mut self,
        context_part: u32,
        word_54: u32,
        word_4c: u32,
        observe: &mut dyn FnMut(crate::sound_buffer::Store),
    ) -> Result<RequestOutcome, Self::ServiceError>;
    fn buffer_serial(&mut self, id: BufferId) -> Result<u32, Self::ServiceError>;
}

pub(super) struct ComponentOwner<'a, R, S> {
    pub(super) record: R,
    pub(super) stream: &'a mut StreamContext,
    pub(super) service: &'a mut S,
}

impl<R: Record, S: BufferService> Owner for ComponentOwner<'_, R, S> {
    type ServiceError = S::Error;

    fn record_address(&self) -> u32 {
        self.record.address()
    }

    fn sample(&self, descriptor_address: u32) -> StoreValue {
        self.record.sample(descriptor_address)
    }

    fn record_mode(&self) -> Result<u32, CommandStorageError> {
        self.record.mode()
    }

    fn record_flags(&self) -> Result<u32, CommandStorageError> {
        self.record.flags()
    }

    fn record_offset_48(&self) -> Result<Option<u32>, CommandStorageError> {
        self.record.offset_48()
    }

    fn record_store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: StoreValue,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        self.record.store(pc, offset, width, value, observe)
    }

    fn record_clear_sample(
        &mut self,
        pc: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        self.record.clear_sample(pc, observe)
    }

    fn stream(&self) -> &StreamContext {
        self.stream
    }

    fn stream_mut(&mut self) -> &mut StreamContext {
        self.stream
    }

    fn buffer_request(
        &mut self,
        context_part: u32,
        word_54: u32,
        word_4c: u32,
        observe: &mut dyn FnMut(crate::sound_buffer::Store),
    ) -> Result<RequestOutcome, Self::ServiceError> {
        self.service
            .request_4cc7c(context_part, word_54, word_4c, observe)
    }

    fn buffer_serial(&mut self, id: BufferId) -> Result<u32, Self::ServiceError> {
        self.service.serial_4cc68(id)
    }
}

pub(crate) fn construct<O: Owner>(
    owner: &mut O,
    descriptor_address: u32,
    descriptor: &[u8],
    argument_2c: u32,
    mut observe: impl FnMut(Store),
) -> Result<ConstructOutcome, ConstructError<O::ServiceError>> {
    let record_address = owner.record_address();
    let sample = owner.sample(descriptor_address);
    owner
        .record_store(0x511B4, 0x44, 4, sample, &mut observe)
        .map_err(ConstructError::Record)?;
    let driver_mode = owner.record_mode().map_err(ConstructError::Record)?;
    if driver_mode != 1 {
        let loop_count = descriptor_half(descriptor, descriptor_address, 0xA, 0x51340)?;
        owner
            .record_store(
                0x5134C,
                0x40,
                2,
                StoreValue::Bits(u32::from(loop_count == 0)),
                &mut observe,
            )
            .map_err(ConstructError::Record)?;
        let pitch = i32::from(descriptor_half(descriptor, descriptor_address, 4, 0x51350)? as i16);
        // Original shifts/adds wrap to 32 bits before the signed SRA at 5137C.
        let rate = pitch.wrapping_mul(44_100) >> 12;
        owner
            .record_store(
                0x51380,
                0x24,
                4,
                StoreValue::Bits(rate as u32),
                &mut observe,
            )
            .map_err(ConstructError::Record)?;
        let flags = descriptor_half(descriptor, descriptor_address, 8, 0x51384)?;
        // $4 was loaded with 1 at 511BC, before the mode branch.
        owner
            .record_store(0x51388, 0x3E, 1, StoreValue::Bits(1), &mut observe)
            .map_err(ConstructError::Record)?;
        owner
            .record_store(
                0x51390,
                0x42,
                2,
                StoreValue::Bits(u32::from(flags & 1)),
                &mut observe,
            )
            .map_err(ConstructError::Record)?;
        common_tail(owner, &mut observe)?;
        return Ok(ConstructOutcome::Ordinary);
    }

    let (count, array_base) = {
        let stream = owner.stream();
        (stream.count, stream.array_base)
    };
    if count != 0 && array_base == 0 {
        return Err(StreamError::NullArray.into());
    }
    let mut selected = None;
    for index in 0..count {
        let busy = {
            let stream = owner.stream();
            let slot_index =
                usize::try_from(index).map_err(|_| StreamError::InvalidWordOffset {
                    offset: STREAM_SLOT_STRIDE,
                })?;
            let slot = stream
                .slots
                .get(slot_index)
                .ok_or(StreamError::SlotCountMismatch {
                    count,
                    slots: stream.slots.len(),
                })?;
            required_slot_word(slot, index, 8, 0x0005_11EC)?
        };
        if busy == 0 {
            selected = Some(index);
            break;
        }
    }
    let Some(index) = selected else {
        owner
            .record_clear_sample(0x5132C, &mut observe)
            .map_err(ConstructError::Record)?;
        return Ok(ConstructOutcome::NoFreeSlot);
    };
    // The scan's wrapping address is copied into s0 before the original null test at 5120C.
    if slot_address(array_base, index) == 0 {
        owner
            .record_clear_sample(0x5132C, &mut observe)
            .map_err(ConstructError::Record)?;
        return Ok(ConstructOutcome::NoFreeSlot);
    }
    if owner.record_flags().map_err(ConstructError::Record)? & 8 != 0 {
        owner
            .record_clear_sample(0x5122C, &mut observe)
            .map_err(ConstructError::Record)?;
        return Ok(ConstructOutcome::ActiveRecord);
    }

    let slot_address = slot_address(array_base, index);
    let epoch = NEXT_EPOCH
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .map_err(|_| StreamError::EpochExhausted)?;
    let slot_id = StreamSlotId {
        owner: owner.stream().owner,
        epoch,
        index,
        guest_address: slot_address,
    };
    {
        let stream = owner.stream_mut();
        let slot_index =
            usize::try_from(index).map_err(|_| StreamError::InvalidWordOffset { offset: 0 })?;
        if let Some(slot) = stream.slots.get_mut(slot_index) {
            slot.epoch = Some(epoch);
        } else {
            return Err(StreamError::StaleSlot { id: slot_id }.into());
        }
    }

    write_stream_word(
        owner.stream_mut(),
        index,
        slot_id,
        0x0005_1238,
        8,
        1,
        &mut observe,
    )?;

    let offset_48 = owner
        .record_offset_48()
        .map_err(ConstructError::Record)?
        .ok_or(ConstructError::MissingRecordOffset48 {
            record: record_address,
            pc: 0x0005_123C,
        })?;
    let desc_0 = descriptor_word(descriptor, descriptor_address, 0, 0x0005_1240)?;
    let stream_14 = desc_0.wrapping_add(offset_48.wrapping_shl(11));
    write_stream_word(
        owner.stream_mut(),
        index,
        slot_id,
        0x0005_124C,
        0x14,
        stream_14,
        &mut observe,
    )?;
    let desc_0 = descriptor_word(descriptor, descriptor_address, 0, 0x0005_1250)?;
    let desc_c = descriptor_word(descriptor, descriptor_address, 0x0C, 0x0005_1254)?;
    write_stream_word(
        owner.stream_mut(),
        index,
        slot_id,
        0x0005_1260,
        0x10,
        desc_0.wrapping_add(desc_c),
        &mut observe,
    )?;
    let desc_c = descriptor_word(descriptor, descriptor_address, 0x0C, 0x0005_1264)?;
    write_stream_word(
        owner.stream_mut(),
        index,
        slot_id,
        0x0005_126C,
        0x18,
        desc_c,
        &mut observe,
    )?;
    owner
        .record_store(
            0x51270,
            0x18,
            4,
            StoreValue::StreamSlot(slot_id),
            &mut observe,
        )
        .map_err(ConstructError::Record)?;

    let desc_4 = descriptor_word(descriptor, descriptor_address, 4, 0x0005_1274)?;
    let schedule = ((desc_4 >> 18) ^ 1) & 1;
    owner
        .record_store(0x51288, 0x40, 2, StoreValue::Bits(schedule), &mut observe)
        .map_err(ConstructError::Record)?;
    let pitch = u32::from(descriptor_half(
        descriptor,
        descriptor_address,
        4,
        0x0005_128C,
    )?);
    let rate = pitch.wrapping_mul(44_100) >> 12;
    owner
        .record_store(0x512BC, 0x24, 4, StoreValue::Bits(rate), &mut observe)
        .map_err(ConstructError::Record)?;
    let desc_4 = descriptor_word(descriptor, descriptor_address, 4, 0x0005_12C0)?;
    let stream_flag = (desc_4 >> 17) & 1;
    owner
        .record_store(
            0x512D0,
            0x42,
            2,
            StoreValue::Bits(stream_flag),
            &mut observe,
        )
        .map_err(ConstructError::Record)?;
    let channels =
        u32::from(descriptor_half(descriptor, descriptor_address, 6, 0x0005_12D4)? & 1) + 1;
    owner
        .record_store(0x512E4, 0x3E, 1, StoreValue::Bits(channels), &mut observe)
        .map_err(ConstructError::Record)?;
    let word_54 = {
        let stream = owner.stream();
        required_slot_word(stream_slot(stream, index)?, index, 0x54, 0x0005_130C)?
    };
    let word_4c = {
        let stream = owner.stream();
        required_slot_word(stream_slot(stream, index)?, index, 0x4C, 0x0005_1310)?
    };
    let context_offset = if argument_2c == 4 { 0x148 } else { 0x158 };
    let context_part = owner.stream().guest_base.wrapping_add(context_offset);
    let request = {
        let mut buffer_observe = |store: crate::sound_buffer::Store| {
            observe(Store {
                pc: store.pc,
                address: store.address,
                width: store.width,
                value: StoreValue::Bits(store.value),
            });
        };
        owner
            .buffer_request(context_part, word_54, word_4c, &mut buffer_observe)
            .map_err(ConstructError::BufferRequest)?
    };
    let bits = request.guest_bits();
    let buffer = match request {
        RequestOutcome::Allocated(id) => Some(id),
        RequestOutcome::ModeDisabled | RequestOutcome::Exhausted => None,
    };
    write_stream_buffer(
        owner.stream_mut(),
        index,
        slot_id,
        bits,
        buffer,
        &mut observe,
    )?;
    if (bits as i32) <= 0 {
        write_stream_word(
            owner.stream_mut(),
            index,
            slot_id,
            0x0005_1324,
            8,
            0,
            &mut observe,
        )?;
        owner
            .record_clear_sample(0x5132C, &mut observe)
            .map_err(ConstructError::Record)?;
        return Ok(ConstructOutcome::BufferNotPositive { bits, buffer });
    }
    let buffer = match buffer {
        Some(buffer) => buffer,
        None => {
            return Err(ConstructError::Stream(StreamError::StaleSlot {
                id: slot_id,
            }));
        }
    };
    let serial = owner
        .buffer_serial(buffer)
        .map_err(ConstructError::BufferSerial)?;
    write_stream_word(
        owner.stream_mut(),
        index,
        slot_id,
        0x0005_133C,
        0x5C,
        serial,
        &mut observe,
    )?;

    common_tail(owner, &mut observe)?;
    Ok(ConstructOutcome::Constructed {
        slot: slot_id,
        buffer,
        serial,
    })
}

fn common_tail<O: Owner>(
    owner: &mut O,
    observe: &mut dyn FnMut(Store),
) -> Result<(), ConstructError<O::ServiceError>> {
    for (pc, offset, width, value) in [
        (0x0005_1398, 0x3B, 1, 0x80),
        (0x0005_13A0, 0x34, 4, 0x7F),
        (0x0005_13A4, 0x30, 4, 0x7F),
        (0x0005_13AC, 0x28, 4, 0x80),
        (0x0005_13B0, 0x2C, 4, 0x80),
        (0x0005_13B8, 0x3F, 1, 0),
        (0x0005_13BC, 0x1C, 4, 0),
        (0x0005_13C0, 0x20, 4, 0x1000),
    ] {
        owner
            .record_store(pc, offset, width, StoreValue::Bits(value), observe)
            .map_err(ConstructError::Record)?;
    }
    Ok(())
}

fn stream_slot(stream: &StreamContext, index: u32) -> Result<&StreamSlot, StreamError> {
    let index = usize::try_from(index).map_err(|_| StreamError::InvalidWordOffset {
        offset: STREAM_SLOT_STRIDE,
    })?;
    stream
        .slots
        .get(index)
        .ok_or(StreamError::InvalidWordOffset { offset: 0 })
}

fn required_slot_word<E>(
    slot: &StreamSlot,
    index: u32,
    offset: u32,
    pc: u32,
) -> Result<u32, ConstructError<E>> {
    slot.word(offset)?.ok_or(ConstructError::MissingSlotWord {
        slot: index,
        offset,
        pc,
    })
}

fn write_stream_word<E>(
    stream: &mut StreamContext,
    index: u32,
    id: StreamSlotId,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut impl FnMut(Store),
) -> Result<(), ConstructError<E>> {
    let slot = stream_slot_mut(stream, index, id)?;
    slot.write_word(offset, value)?;
    observe(Store {
        pc,
        address: id.guest_address.wrapping_add(offset),
        width: 4,
        value: StoreValue::Bits(value),
    });
    Ok(())
}

fn write_stream_buffer<E>(
    stream: &mut StreamContext,
    index: u32,
    id: StreamSlotId,
    bits: u32,
    buffer: Option<BufferId>,
    observe: &mut impl FnMut(Store),
) -> Result<(), ConstructError<E>> {
    let slot = stream_slot_mut(stream, index, id)?;
    slot.write_word(0, bits)?;
    slot.buffer = buffer;
    observe(Store {
        pc: 0x0005_1320,
        address: id.guest_address,
        width: 4,
        value: StoreValue::Buffer { bits, id: buffer },
    });
    Ok(())
}

fn stream_slot_mut(
    stream: &mut StreamContext,
    index: u32,
    id: StreamSlotId,
) -> Result<&mut StreamSlot, StreamError> {
    let resolved = stream.resolve(id)?;
    let expected = usize::try_from(index).map_err(|_| StreamError::StaleSlot { id })?;
    if resolved != expected {
        return Err(StreamError::StaleSlot { id });
    }
    stream
        .slots
        .get_mut(resolved)
        .ok_or(StreamError::StaleSlot { id })
}
