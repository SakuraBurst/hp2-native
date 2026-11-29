//! Focused A21 checks for the reached mode-1 request producer.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use hp2_potter_actors::sound_buffer::{
    self, BufferContext, BufferContextInput, BufferId, ReleaseOutcome, RequestOutcome,
};
use hp2_potter_actors::sound_mode1::{
    BufferService, Store, StreamContext, StreamContextInput, StreamSlotInput,
};
use hp2_potter_actors::sound_request::{
    LogicalCommandQueue, LogicalDriverConfig, LogicalGroupLayout, LogicalRecordId,
    LogicalSampleDescriptor, LogicalSoundRequest, Mode1RequestError, Mode1RequestInputs,
    Mode1RequestService, SoundRequestError, SoundRequestEvent, SoundRequestProducer,
};
use hp2_potter_actors::sound_service::SoundResourceId;
use hp2_potter_actors::sound_stream_resources::Mode1DescriptorTable;

const DRIVER: u32 = 0x0007_0000;
const RECORDS: u32 = 0x0007_1000;
const REQUEST: u32 = 0x0007_8000;
const PENDING: u32 = 0x0007_9000;
const CONTEXT: u32 = 0x0009_579C;
const STREAM_ARRAY: u32 = 0x0009_6EEC;
const SPSX: u32 = 0x000B_BAE8;
const AUXILIARY_OFFSET: usize = 0x3F0;
const RETAINED_08: u32 = 0xAABB_CCDD;

struct RealBufferService {
    context: BufferContext,
    read_659dc: u32,
    fail_serial: bool,
    fail_after_release: bool,
    requests: Vec<(u32, u32, u32)>,
    serial_calls: usize,
}

impl RealBufferService {
    fn new() -> Self {
        let mut input = BufferContextInput::new(CONTEXT, 1, 0x1234);
        for record in &mut input.records {
            record.set_word(4, 0).expect("free buffer record");
        }
        Self {
            context: BufferContext::new(input).expect("valid buffer context"),
            read_659dc: sound_buffer::EXPECTED_659DC,
            fail_serial: false,
            fail_after_release: false,
            requests: Vec::new(),
            serial_calls: 0,
        }
    }
}

impl BufferService for RealBufferService {
    type Error = String;

    fn request_4cc7c(
        &mut self,
        context_part: u32,
        word_54: u32,
        word_4c: u32,
        observe: &mut dyn FnMut(sound_buffer::Store),
    ) -> Result<RequestOutcome, Self::Error> {
        self.requests.push((context_part, word_54, word_4c));
        let read_659dc = self.read_659dc;
        sound_buffer::request_4cc7c(
            Some(&mut self.context),
            word_54,
            word_4c,
            1,
            &mut || read_659dc,
            &mut |_, _, _| Err("injected 6292C failure".to_owned()),
            observe,
        )
        .map_err(|error| format!("{error:?}"))
    }

    fn serial_4cc68(&mut self, buffer: BufferId) -> Result<u32, Self::Error> {
        self.serial_calls += 1;
        if self.fail_serial {
            return Err("injected serial failure".to_owned());
        }
        self.context
            .serial_4cc68(Some(buffer))
            .map_err(|error| format!("{error:?}"))
    }
}

impl Mode1RequestService for RealBufferService {
    fn release_4cd80(
        &mut self,
        buffer: Option<BufferId>,
        observe: &mut dyn FnMut(sound_buffer::Store),
    ) -> Result<ReleaseOutcome, Self::Error> {
        let outcome = self
            .context
            .release_4cd80(buffer, observe)
            .map_err(|error| format!("{error:?}"))?;
        if self.fail_after_release {
            return Err("injected post-release failure".to_owned());
        }
        Ok(outcome)
    }
}

struct Fixture {
    producer: SoundRequestProducer,
    request: LogicalSoundRequest,
    table: Mode1DescriptorTable,
    stream: StreamContext,
    service: RealBufferService,
    inputs: Mode1RequestInputs,
    stores: Vec<Store>,
}

impl Fixture {
    fn new(queue_capacity: usize) -> Self {
        let mut config = LogicalDriverConfig::fresh(32).expect("fresh driver");
        config.driver_mode = 1;
        config.queue = LogicalCommandQueue::new(queue_capacity).expect("queue");
        config.pending_value_08 = Some(RETAINED_08);
        let mut producer = SoundRequestProducer::new(config).expect("producer");
        let bank = producer
            .construct_group_capped(31)
            .expect("group construction")
            .expect("31 records fit");
        assert_eq!(bank, LogicalRecordId::new(31));
        let mut request = producer.request(Some(bank), SoundResourceId::new(281));
        request.flags = 0x0D;
        request.selector = 38;
        request.slot = 0;
        request.volume = 127;
        request.pitch = 0x1000;
        Self {
            producer,
            request,
            table: descriptor_table(),
            stream: stream_with_slots(vec![free_slot()]),
            service: RealBufferService::new(),
            inputs: inputs(4),
            stores: Vec::new(),
        }
    }

    fn start(&mut self) -> Result<i32, Mode1RequestError<String>> {
        let mut stores = Vec::new();
        let result = self.producer.start_mode1(
            &mut self.request,
            Some(&self.table),
            &mut self.stream,
            &mut self.service,
            self.inputs,
            |store| stores.push(store),
        );
        self.stores = stores;
        result
    }

    fn status(&mut self) -> Result<u32, Mode1RequestError<String>> {
        let mut stores = Vec::new();
        let result = self.producer.status_mode1(
            &self.request,
            Some(&self.table),
            &mut self.stream,
            &mut self.service,
            self.inputs,
            |store| stores.push(store),
        );
        self.stores = stores;
        result
    }

    fn commands(&self) -> Vec<(u16, Option<u32>, Option<u32>, bool)> {
        self.producer
            .events()
            .iter()
            .filter_map(|event| match event {
                SoundRequestEvent::CommandInserted {
                    command, inserted, ..
                } => Some((
                    command.opcode,
                    command.value_04,
                    command.value_08,
                    *inserted,
                )),
                _ => None,
            })
            .collect()
    }
}

fn inputs(argument_2c: u32) -> Mode1RequestInputs {
    Mode1RequestInputs {
        producer_argument_2c: argument_2c,
        layout: LogicalGroupLayout {
            driver_address: DRIVER,
            record_array_address: RECORDS,
        },
        request_guest_base: REQUEST,
        pending_command_base: PENDING,
    }
}

fn descriptor_table() -> Mode1DescriptorTable {
    let count = 39_u32;
    let mut window = vec![0_u8; (count as usize * 4 + 2) * 4];
    window[0..4].copy_from_slice(&count.to_le_bytes());
    window[4..8].copy_from_slice(&0xA800_u32.to_le_bytes());
    let reached_38 = [
        0x00, 0x88, 0x89, 0x0A, 0x00, 0x08, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x78, 0x0B,
        0x00,
    ];
    let start = 8 + 38 * 16;
    window[start..start + 16].copy_from_slice(&reached_38);
    Mode1DescriptorTable::from_auxiliary_window(&window, AUXILIARY_OFFSET, SPSX)
        .expect("real descriptor-table owner")
}

fn free_slot() -> StreamSlotInput {
    let mut slot = StreamSlotInput::unknown();
    slot.set_word(8, 0).expect("free stream slot");
    slot.set_word(0x54, 0x5454_4545).expect("word 54");
    slot.set_word(0x4C, 0x4C4C_4343).expect("word 4C");
    slot.set_word(0x64, 0xDEAD_BEEF).expect("neighbor");
    slot
}

fn stream_with_slots(slots: Vec<StreamSlotInput>) -> StreamContext {
    let array_base = if slots.is_empty() { 0 } else { STREAM_ARRAY };
    StreamContext::new(StreamContextInput {
        guest_base: CONTEXT,
        array_base,
        count: slots.len() as u32,
        slots,
    })
    .expect("valid stream context")
}

fn has_pc(stores: &[Store], pc: u32) -> bool {
    stores.iter().any(|store| store.pc == pc)
}

#[test]
fn synthetic_low_flags_request_emits_9_8_2_with_retained_08() {
    let mut fixture = Fixture::new(124);
    assert_eq!(fixture.request.resource, SoundResourceId::new(281));
    assert_eq!(fixture.inputs.producer_argument_2c, 4);
    assert_eq!(fixture.start(), Ok(0));
    assert_eq!(fixture.request.slot, 0);
    assert_eq!(
        fixture.commands(),
        [
            (9, Some(127), Some(RETAINED_08), true),
            (8, Some(22_050), Some(RETAINED_08), true),
            (2, Some(22_050), Some(RETAINED_08), true),
        ]
    );
    assert_eq!(fixture.service.requests.len(), 1);
    assert_eq!(fixture.service.requests[0].0, CONTEXT + 0x148);
    assert_eq!(fixture.service.serial_calls, 1);
    let record = fixture
        .producer
        .record(LogicalRecordId::new(31))
        .expect("first record");
    assert_eq!(record.logical_slot, 0);
    assert_eq!(record.stream_offset_48, Some(0));
    assert!(record.stream_slot_known);
    assert!(record.stream_slot_18.is_some());
    assert_eq!(record.flags & 8, 8);
    let sample = fixture
        .producer
        .sample(record.sample.expect("constructed sample"))
        .expect("interned sample");
    assert!(matches!(sample.selected, LogicalSampleDescriptor::Mode1(_)));
    assert_eq!(sample.selector, 38);
    assert!(has_pc(&fixture.stores, 0x0005_18DC));
    assert!(has_pc(&fixture.stores, 0x0005_11B4));
    assert!(has_pc(&fixture.stores, 0x0005_1DE8));
    eprintln!(
        "HP2_A21_SYNTHETIC flags=0D selector=38 bank_records=31 slot=0 volume=127 pitch=1000 commands=9,8,2 return=0 argument_2c=4 retained_08={RETAINED_08:08X}"
    );
}

#[test]
fn active_refresh_returns_zero_after_offset_store_without_calling_511a0() {
    let mut fixture = Fixture::new(124);
    assert_eq!(fixture.start(), Ok(0));
    let requests = fixture.service.requests.len();
    let commands = fixture.commands().len();
    fixture.request.stream_offset_28 = 0x1234_5678;
    fixture.request.flags |= 0x10;
    fixture.inputs.producer_argument_2c = 9;
    assert_eq!(fixture.status(), Ok(0));
    assert_eq!(fixture.service.requests.len(), requests);
    assert_eq!(fixture.commands().len(), commands);
    assert!(has_pc(&fixture.stores, 0x0005_18D8));
    assert!(!has_pc(&fixture.stores, 0x0005_11B4));
    assert_eq!(
        fixture
            .producer
            .record(LogicalRecordId::new(31))
            .expect("record")
            .stream_offset_48,
        Some(0x1234_5678)
    );
}

#[test]
fn missing_resource_invalid_signed_selector_and_free_exhaustion_are_not_success() {
    let mut missing = Fixture::new(124);
    let mut stores = Vec::new();
    assert_eq!(
        missing.producer.status_mode1(
            &missing.request,
            None,
            &mut missing.stream,
            &mut missing.service,
            missing.inputs,
            |store| stores.push(store),
        ),
        Ok(0)
    );
    assert!(stores.is_empty());
    assert!(missing.commands().is_empty());

    let mut invalid = Fixture::new(124);
    invalid.request.selector = -1;
    assert_eq!(invalid.status(), Ok(0));
    assert!(invalid.stores.is_empty());
    assert_eq!(
        invalid
            .producer
            .record(LogicalRecordId::new(31))
            .expect("record")
            .stream_offset_48,
        None
    );

    let mut exhausted = Fixture::new(124);
    exhausted.stream = stream_with_slots(Vec::new());
    assert_eq!(exhausted.status(), Ok(0));
    assert!(has_pc(&exhausted.stores, 0x0005_11B4));
    assert!(has_pc(&exhausted.stores, 0x0005_132C));
    assert!(exhausted.commands().is_empty());
    let record = exhausted
        .producer
        .record(LogicalRecordId::new(31))
        .expect("record");
    assert_eq!(record.sample, None);
    assert!(record.sample_known);
}

#[test]
fn null_bank_disabled_context_and_missing_sample_are_distinct() {
    let mut null_bank = Fixture::new(124);
    null_bank.request.bank = None;
    assert_eq!(null_bank.status(), Ok(0));
    assert!(null_bank.stores.is_empty());

    let mut disabled_config = LogicalDriverConfig::fresh(32).expect("config");
    disabled_config.driver_mode = 1;
    disabled_config.context_ready = false;
    let mut disabled = SoundRequestProducer::new(disabled_config).expect("producer");
    let mut disabled_request =
        disabled.request(Some(LogicalRecordId::new(31)), SoundResourceId::new(281));
    disabled_request.flags = 0x0D;
    disabled_request.selector = 38;
    disabled_request.slot = 0;
    let mut disabled_stream = stream_with_slots(vec![free_slot()]);
    let mut disabled_service = RealBufferService::new();
    let table = descriptor_table();
    assert_eq!(
        disabled.status_mode1(
            &disabled_request,
            Some(&table),
            &mut disabled_stream,
            &mut disabled_service,
            inputs(4),
            |_| {},
        ),
        Ok(0)
    );
    assert!(disabled_service.requests.is_empty());

    let mut missing_config = LogicalDriverConfig::fresh(32).expect("config");
    missing_config.driver_mode = 1;
    let mut missing = SoundRequestProducer::new(missing_config).expect("producer");
    missing
        .construct_group_capped(1)
        .expect("group")
        .expect("one record");
    let mut request = missing.request(Some(LogicalRecordId::new(31)), SoundResourceId::new(281));
    request.slot = 0;
    let mut stream = stream_with_slots(vec![free_slot()]);
    let mut service = RealBufferService::new();
    let result = missing.status_mode1(
        &request,
        Some(&table),
        &mut stream,
        &mut service,
        inputs(4),
        |_| {},
    );
    assert!(matches!(
        result,
        Err(Mode1RequestError::Request(
            SoundRequestError::MissingRecordField {
                offset: 0x44,
                pc: 0x0005_180C,
                ..
            }
        ))
    ));
}

#[test]
fn zero_queue_capacity_preserves_successful_wrapper_return_and_offered_commands() {
    let mut fixture = Fixture::new(0);
    assert_eq!(fixture.start(), Ok(0));
    assert_eq!(
        fixture.commands(),
        [
            (9, Some(127), Some(RETAINED_08), false),
            (8, Some(22_050), Some(RETAINED_08), false),
            (2, Some(22_050), Some(RETAINED_08), false),
        ]
    );
    assert!(fixture.producer.queue().active().is_empty());
    assert_eq!(fixture.producer.queue().free_len(), 0);
    assert_eq!(fixture.service.serial_calls, 1);
}

#[test]
fn schedule_one_release_error_preserves_completed_buffer_prefix_and_stream_ownership() {
    let mut fixture = Fixture::new(124);
    assert_eq!(fixture.start(), Ok(0));
    let record = fixture
        .producer
        .record_mut(LogicalRecordId::new(31))
        .expect("record");
    record.flags = 0;
    record.schedule_mode = Some(1);
    let slot = record.stream_slot_18.expect("stream slot");
    let sample = record.sample;
    fixture.request.flags = 0x8000_0000;
    fixture.service.fail_after_release = true;
    assert_eq!(
        fixture.status(),
        Err(Mode1RequestError::BufferRelease(
            "injected post-release failure".to_owned()
        ))
    );
    assert!(has_pc(&fixture.stores, 0x0004_CDA0));
    assert!(has_pc(&fixture.stores, 0x0004_CDA4));
    assert!(!has_pc(&fixture.stores, 0x0005_1990));
    assert!(!has_pc(&fixture.stores, 0x0005_199C));
    assert!(fixture.stream.slot(slot).is_ok());
    let record = fixture
        .producer
        .record(LogicalRecordId::new(31))
        .expect("record");
    assert_eq!(record.stream_slot_18, Some(slot));
    assert_eq!(record.sample, sample);
}

#[test]
fn schedule_one_real_release_cleans_buffer_then_stream_then_record() {
    let mut fixture = Fixture::new(124);
    assert_eq!(fixture.start(), Ok(0));
    let record = fixture
        .producer
        .record_mut(LogicalRecordId::new(31))
        .expect("record");
    record.flags = 0;
    record.schedule_mode = Some(1);
    let slot = record.stream_slot_18.expect("stream slot");
    let sample = record.sample;
    fixture.request.flags = 0x8000_0000;
    assert_eq!(fixture.status(), Ok(0));
    let release = fixture
        .stores
        .iter()
        .position(|store| store.pc == 0x0004_CDA0)
        .expect("buffer release");
    let stream_release = fixture
        .stores
        .iter()
        .position(|store| store.pc == 0x0005_1990)
        .expect("stream release");
    let record_clear = fixture
        .stores
        .iter()
        .position(|store| store.pc == 0x0005_199C)
        .expect("record clear");
    assert!(release < stream_release && stream_release < record_clear);
    assert!(fixture.stream.slot(slot).is_err());
    let record = fixture
        .producer
        .record(LogicalRecordId::new(31))
        .expect("record");
    assert_eq!(record.stream_slot_18, None);
    assert_eq!(record.sample, sample);
    assert!(fixture.commands().iter().all(|command| command.0 != 12));
}

#[test]
fn stale_request_epoch_is_rejected_before_mode1_side_effects() {
    let mut fixture = Fixture::new(124);
    fixture.producer.reset().expect("reset");
    assert_eq!(
        fixture.start(),
        Err(Mode1RequestError::Request(
            SoundRequestError::StaleRequest {
                request: 0,
                current: 1,
            }
        ))
    );
    assert!(fixture.stores.is_empty());
    assert!(fixture.service.requests.is_empty());
    assert!(fixture.producer.events().is_empty());
}
