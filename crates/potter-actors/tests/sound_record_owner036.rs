//! Whole-owner callback and completed-prefix checks for the shared `511A0` body.
#![allow(dead_code)]

#[path = "../src/sound_clock.rs"]
mod sound_clock;
#[path = "../src/sound_init.rs"]
mod sound_init;
#[path = "../src/sound_mode1.rs"]
mod sound_mode1;
use hp2_potter_actors::sound_buffer;
use hp2_potter_actors::sound_command_storage;
use hp2_potter_actors::sound_stream_resources;
#[path = "../src/sound_request.rs"]
mod sound_request;
#[path = "../src/sound_service.rs"]
mod sound_service;
#[path = "../src/sound_state.rs"]
mod sound_state;
#[path = "../src/sound_stream.rs"]
mod sound_stream;
#[path = "../src/sound_voice.rs"]
mod sound_voice;

use sound_buffer::BufferId;
use sound_mode1::construct_owner::{Owner, construct};
use sound_mode1::{
    ConstructError, ConstructOutcome, Record, Store, StoreValue, StreamContext, StreamContextInput,
    StreamSlotInput,
};
use sound_request::{LogicalRecord, LogicalRecordId};
use sound_stream::SampleDataId;

const RECORD_ADDRESS: u32 = 0x0007_7000;
const CONTEXT_ADDRESS: u32 = 0x0009_579C;
const ARRAY_ADDRESS: u32 = 0x0009_6EEC;
const DESCRIPTOR_ADDRESS: u32 = 0x0008_1230;
const SAMPLE: SampleDataId = SampleDataId::new(7);
const CALLBACK_MARK: u32 = 0xCA11_BACC;

struct RecordAccess<'a>(&'a mut LogicalRecord);

impl Record for RecordAccess<'_> {
    fn address(&self) -> u32 {
        RECORD_ADDRESS
    }

    fn mode(&self) -> Result<u32, sound_command_storage::CommandStorageError> {
        Ok(1)
    }

    fn flags(&self) -> Result<u32, sound_command_storage::CommandStorageError> {
        Ok(self.0.flags)
    }

    fn offset_48(&self) -> Result<Option<u32>, sound_command_storage::CommandStorageError> {
        Ok(self.0.stream_offset_48)
    }

    fn sample(&self, bits: u32) -> StoreValue {
        StoreValue::Sample {
            id: Some(SAMPLE),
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
    ) -> Result<(), sound_command_storage::CommandStorageError> {
        let address = RECORD_ADDRESS.wrapping_add(offset);
        match (offset, value) {
            (0x44, StoreValue::Sample { id, .. }) => {
                self.0.sample = id;
                self.0.sample_known = true;
            }
            (0x18, StoreValue::StreamSlot(slot)) => {
                self.0.stream_slot_18 = Some(slot);
                self.0.stream_slot_known = true;
            }
            (0x40, StoreValue::Bits(value)) => self.0.schedule_mode = Some(value as u16),
            (0x24, StoreValue::Bits(value)) => self.0.rate_divisor = Some(value),
            (0x42, StoreValue::Bits(value)) => self.0.stream_flag = Some(value as u16),
            (0x3E, StoreValue::Bits(value)) => self.0.channel_count = value as u8,
            (0x3B, StoreValue::Bits(value)) => self.0.volume_select = Some(value as u8),
            (0x34, StoreValue::Bits(value)) => self.0.balance_right = Some(value),
            (0x30, StoreValue::Bits(value)) => self.0.balance_left = Some(value),
            (0x28, StoreValue::Bits(value)) => self.0.volume_left = value,
            (0x2C, StoreValue::Bits(value)) => self.0.volume_right = value,
            (0x3F, StoreValue::Bits(value)) => self.0.retry = Some(value as u8),
            (0x1C, StoreValue::Bits(value)) => self.0.flags = value,
            (0x20, StoreValue::Bits(value)) => self.0.pitch = value,
            _ => {
                return Err(sound_command_storage::CommandStorageError::InvalidOffset {
                    pc,
                    address,
                    width,
                });
            }
        }
        Ok(())
    }
}

struct Facade {
    record: LogicalRecord,
    stream: StreamContext,
    fail_request: bool,
    request: Option<(u32, u32, u32)>,
    callback_writes: usize,
}

impl Facade {
    fn new(fail_request: bool) -> Self {
        let mut slot = StreamSlotInput::unknown();
        slot.set_word(8, 0).expect("free slot");
        slot.set_word(0x54, 0x5454_4545).expect("word 54");
        slot.set_word(0x4C, 0x4C4C_4343).expect("word 4C");
        slot.set_word(0x60, 0x1122_3344).expect("callback target");
        let stream = StreamContext::new(StreamContextInput {
            guest_base: CONTEXT_ADDRESS,
            array_base: ARRAY_ADDRESS,
            count: 1,
            slots: vec![slot],
        })
        .expect("stream");
        let mut record = LogicalRecord::fresh(LogicalRecordId::new(3));
        record.stream_offset_48 = Some(3);
        Self {
            record,
            stream,
            fail_request,
            request: None,
            callback_writes: 0,
        }
    }
}

impl Owner for Facade {
    type ServiceError = String;

    fn record_address(&self) -> u32 {
        RECORD_ADDRESS
    }

    fn sample(&self, descriptor_address: u32) -> StoreValue {
        StoreValue::Sample {
            id: Some(SAMPLE),
            bits: descriptor_address,
        }
    }

    fn record_mode(&self) -> Result<u32, sound_command_storage::CommandStorageError> {
        Ok(1)
    }

    fn record_flags(&self) -> Result<u32, sound_command_storage::CommandStorageError> {
        Ok(self.record.flags)
    }

    fn record_offset_48(&self) -> Result<Option<u32>, sound_command_storage::CommandStorageError> {
        Ok(self.record.stream_offset_48)
    }

    fn record_store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: StoreValue,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), sound_command_storage::CommandStorageError> {
        RecordAccess(&mut self.record).store(pc, offset, width, value, observe)
    }

    fn record_clear_sample(
        &mut self,
        pc: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), sound_command_storage::CommandStorageError> {
        RecordAccess(&mut self.record).clear_sample(pc, observe)
    }

    fn stream(&self) -> &StreamContext {
        &self.stream
    }

    fn stream_mut(&mut self) -> &mut StreamContext {
        &mut self.stream
    }

    fn buffer_request(
        &mut self,
        context_part: u32,
        word_54: u32,
        word_4c: u32,
        _observe: &mut dyn FnMut(sound_buffer::Store),
    ) -> Result<sound_buffer::RequestOutcome, Self::ServiceError> {
        self.request = Some((context_part, word_54, word_4c));
        self.stream
            .store_at_address(ARRAY_ADDRESS, 0x60, CALLBACK_MARK)
            .map_err(|error| error.to_string())?;
        self.callback_writes += 1;
        if self.fail_request {
            Err("injected whole-owner request failure".to_owned())
        } else {
            Ok(sound_buffer::RequestOutcome::Exhausted)
        }
    }

    fn buffer_serial(&mut self, _id: BufferId) -> Result<u32, Self::ServiceError> {
        Err("unexpected serial call".to_owned())
    }
}

fn descriptor() -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[0..4].copy_from_slice(&0x1000u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&0x0003_FFFFu32.to_le_bytes());
    bytes[12..16].copy_from_slice(&0x20u32.to_le_bytes());
    bytes
}

fn run(owner: &mut Facade) -> (Result<ConstructOutcome, ConstructError<String>>, Vec<Store>) {
    let descriptor = descriptor();
    let mut stores = Vec::new();
    let result = construct(owner, DESCRIPTOR_ADDRESS, &descriptor, 4, |store| {
        stores.push(store)
    });
    (result, stores)
}

fn pcs(stores: &[Store]) -> Vec<u32> {
    stores.iter().map(|store| store.pc).collect()
}

#[test]
fn callback_mutates_actual_stream_before_post_request_delay_stores() {
    let mut owner = Facade::new(false);
    let (result, stores) = run(&mut owner);
    assert_eq!(
        result,
        Ok(ConstructOutcome::BufferNotPositive {
            bits: 0,
            buffer: None,
        })
    );
    let slot = owner.record.stream_slot_18.expect("acquired slot");
    assert_eq!(owner.callback_writes, 1);
    assert_eq!(
        owner.request,
        Some((CONTEXT_ADDRESS + 0x148, 0x5454_4545, 0x4C4C_4343))
    );
    assert_eq!(owner.stream.word(slot, 0x60), Ok(Some(CALLBACK_MARK)));
    assert_eq!(owner.stream.word(slot, 0), Ok(Some(0)));
    assert_eq!(owner.stream.word(slot, 8), Ok(Some(0)));
    assert_eq!(
        pcs(&stores)[pcs(&stores).len() - 3..],
        [0x51320, 0x51324, 0x5132C]
    );
}

#[test]
fn request_error_keeps_callback_mutation_and_exact_completed_prefix() {
    let mut owner = Facade::new(true);
    owner.record.flags = 0x20;
    owner.record.volume_left = 0x55;
    let (result, stores) = run(&mut owner);
    assert_eq!(
        result,
        Err(ConstructError::BufferRequest(
            "injected whole-owner request failure".to_owned()
        ))
    );
    let slot = owner.record.stream_slot_18.expect("acquired slot");
    assert_eq!(owner.callback_writes, 1);
    assert_eq!(owner.stream.word(slot, 0x60), Ok(Some(CALLBACK_MARK)));
    assert_eq!(owner.stream.word(slot, 8), Ok(Some(1)));
    assert_eq!(owner.stream.word(slot, 0), Ok(None));
    assert_eq!(
        pcs(&stores),
        [
            0x511B4, 0x51238, 0x5124C, 0x51260, 0x5126C, 0x51270, 0x51288, 0x512BC, 0x512D0,
            0x512E4,
        ]
    );
    assert_eq!(owner.record.sample, Some(SAMPLE));
    assert_eq!(owner.record.flags, 0x20);
    assert_eq!(owner.record.volume_left, 0x55);
}
