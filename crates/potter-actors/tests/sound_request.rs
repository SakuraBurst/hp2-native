//! Focused tests for the task-027c logical sound request producer.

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

use sound_clock::{SampleData, SoundClockError};
use sound_init::{BURROW_SPSX_FLAGS, SampleTable, SpsxSoundResources};
use sound_request::{
    LogicalCommand, LogicalCommandQueue, LogicalRecordId, LogicalRequestOutcome, SoundRequestError,
    SoundRequestEvent, SoundRequestProducer,
};
use sound_service::{
    SoundBackendCompletion, SoundBackendRequest, SoundRecordConfig, SoundRequestOutcome,
    SoundResourceId, SoundService, SoundServiceConfig, SoundServiceError, SoundServiceEvent,
};
use sound_state::{OwnerState, SoundState};
use sound_stream::{
    Command2Outcome, LoopTarget, SampleDataId, SoundStream, StreamContext, StreamDriver, StreamNode,
};
use sound_voice::{
    VoiceBoundary, VoiceError, VoiceNodeId, VoicePool, VoiceRecordId, VoiceRecordInit,
};

fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn resource_bytes() -> Vec<u8> {
    let mut bytes = vec![0u8; 0x94];
    put32(&mut bytes, 0, BURROW_SPSX_FLAGS);
    put32(&mut bytes, 4, 1);
    put32(&mut bytes, 8, 0x1234);
    put32(&mut bytes, 0x0C, 0x007F_1000);
    put32(&mut bytes, 0x18, 0x20);
    put32(&mut bytes, 0x20, 1);
    put32(&mut bytes, 0x24, 0x2C);
    put32(&mut bytes, 0x28, 2);
    put32(&mut bytes, 0x34, 1);
    put32(&mut bytes, 0x54, 1);
    put32(&mut bytes, 0x6C, 0x20);
    bytes
}

fn with_table<T>(f: impl FnOnce(&SampleTable<'_>) -> T) -> T {
    let bytes = resource_bytes();
    let resources = SpsxSoundResources::parse(&bytes).unwrap();
    f(&resources.primary)
}

fn owner() -> SoundState {
    SoundState::new(OwnerState {
        slot: 0,
        handle: 1,
        voice_mask: 0,
    })
}

fn request(
    producer: &SoundRequestProducer,
    bank: LogicalRecordId,
) -> sound_request::LogicalSoundRequest {
    let mut request = producer.request(Some(bank), SoundResourceId::new(1));
    request.flags = 0xF;
    request.selector = 0;
    request.volume = 0x7E;
    request.balance_left = 0x40;
    request.balance_right = -0x20;
    request.pitch = 0x1000;
    request
}

fn grouped(records: usize, group: u32) -> (SoundRequestProducer, LogicalRecordId) {
    let mut producer = SoundRequestProducer::fresh(records).unwrap();
    let bank = producer.construct_group(group).unwrap().unwrap();
    (producer, bank)
}

fn started(
    records: usize,
) -> (
    SoundRequestProducer,
    LogicalRecordId,
    LogicalRecordId,
    SoundState,
) {
    let (mut producer, bank) = grouped(records, 1);
    let mut owner = owner();
    let mut request = request(&producer, bank);
    let outcome = with_table(|table| {
        producer
            .start(&mut request, Some(table), &mut owner)
            .unwrap()
    });
    let LogicalRequestOutcome::Started { record, .. } = outcome else {
        panic!("expected logical start, got {outcome:?}");
    };
    (producer, bank, record, owner)
}

fn command_opcodes(producer: &SoundRequestProducer) -> Vec<u16> {
    producer
        .queue()
        .active()
        .iter()
        .map(|active| active.command.opcode)
        .collect()
}

fn node(id: usize) -> StreamNode {
    StreamNode {
        id: VoiceNodeId::new(id),
        flags_18: 0,
        volume_left: 1,
        volume_right: 2,
        pitch: 1,
        sample_data: SampleDataId::new(999),
        loop_target: LoopTarget::Sample(SampleDataId::new(999)),
        flags_4e: 0,
        flags_50: 0,
    }
}

fn downstream_stream(
    producer: &SoundRequestProducer,
    record: LogicalRecordId,
    voices: usize,
    channels: u8,
) -> SoundStream {
    let mut pool = VoicePool::new(voices as u32).unwrap();
    pool.add_record(VoiceRecordInit {
        channel_count: channels,
        state: 0,
        command_byte: 0x55,
    })
    .unwrap();
    let mut stream_record = producer
        .stream_record(record, VoiceRecordId::new(0))
        .unwrap();
    stream_record.channel_count = channels;
    SoundStream::new(
        pool,
        StreamDriver {
            mode_4c: 0,
            minimum_delay: 60,
            volume_scale: 0x1000,
        },
        StreamContext {
            mask_2c: 0,
            stream_ready_80: 1,
            flags_90: 4,
            mode_a4: 2,
            balance_control_bc: 0,
            volume_scale_c0: 0x1000,
        },
        vec![stream_record],
        (0..voices).map(node).collect(),
    )
    .unwrap()
}

#[test]
fn request_slot_comes_from_logical_record_and_full_payload_precedes_owner_start() {
    let (producer, bank, record, owner) = started(4);
    assert_eq!(bank, LogicalRecordId::new(3));
    assert_eq!(record, bank);
    assert_eq!(producer.record(record).unwrap().logical_slot, 0);
    assert_eq!(producer.record(record).unwrap().flags & 8, 8);
    assert_eq!(producer.record(record).unwrap().rate_divisor, Some(0xAC44));
    assert_eq!(owner.owner().voice_mask, 1);
    assert_eq!(command_opcodes(&producer), vec![9, 10, 8, 2]);
    assert!(
        producer
            .queue()
            .active()
            .iter()
            .all(|command| command.relative_delay == 0)
    );

    let commands = producer.queue().active();
    assert_eq!(commands[0].command.value_04, Some(0x7E));
    assert_eq!(commands[0].command.value_08, None);
    assert_eq!(commands[1].command.value_04, Some(0x40));
    assert_eq!(commands[1].command.value_08, Some(0xFFFF_FFE0));
    assert_eq!(commands[2].command.value_04, Some(0xAC44));
    assert_eq!(commands[2].command.value_08, Some(0xFFFF_FFE0));
    assert_eq!(commands[3].command.value_04, Some(0xAC44));
    assert_eq!(commands[3].command.value_08, Some(0xFFFF_FFE0));

    let sample_id = producer.record(record).unwrap().sample.unwrap();
    let sample = producer.sample(sample_id).unwrap();
    assert_eq!(sample.selected.mode0().unwrap().data_offset, 0);
    assert_eq!(sample.selected.mode0().unwrap().data_len, 0x20);
    assert_eq!(sample.selected.mode0().unwrap().sample_count, 56);
    assert_eq!(
        sample.selected.mode0().unwrap().raw.pitch_flags,
        0x007F_1000
    );

    let command2 = producer
        .events()
        .iter()
        .position(|event| {
            matches!(
                event,
                SoundRequestEvent::CommandInserted {
                    command: sound_request::LogicalCommand { opcode: 2, .. },
                    call_pc: 0x00051DF4,
                    inserted: true,
                    ..
                }
            )
        })
        .unwrap();
    let owner_started = producer
        .events()
        .iter()
        .position(|event| matches!(event, SoundRequestEvent::OwnerStarted(_)))
        .unwrap();
    assert!(command2 < owner_started);
}

#[test]
fn logical_slot_is_invariant_across_spu_pools_and_retry_does_not_reallocate() {
    for voices in [1usize, 2, 24] {
        let (producer, _bank, record, owner) = started(4);
        let before = producer.clone();
        let mut stream = downstream_stream(&producer, record, voices, 1);
        let outcome = stream
            .execute_command2(VoiceRecordId::new(0), &mut 0)
            .unwrap();
        assert!(matches!(outcome, Command2Outcome::Started(_)));
        assert_eq!(stream.pool().active().len(), 1);
        assert_eq!(stream.pool().active()[0].index(), voices - 1);
        assert_eq!(producer, before);
        assert_eq!(producer.record(record).unwrap().logical_slot, 0);
        assert_eq!(owner.owner().voice_mask, 1);
        assert_eq!(
            producer
                .events()
                .iter()
                .filter(|event| matches!(event, SoundRequestEvent::OwnerStarted(_)))
                .count(),
            1
        );
    }

    let (producer, _bank, record, owner) = started(4);
    let before = producer.clone();
    let mut stream = downstream_stream(&producer, record, 0, 1);
    let outcome = stream
        .execute_command2(VoiceRecordId::new(0), &mut 0)
        .unwrap();
    assert_eq!(
        outcome,
        Command2Outcome::Retry {
            record: VoiceRecordId::new(0),
            retry: 1,
            delay: 60,
        }
    );
    assert_eq!(producer, before);
    assert_eq!(producer.record(record).unwrap().logical_slot, 0);
    assert_eq!(owner.owner().voice_mask, 1);
}

#[test]
fn active_record_allocation_assigns_next_slot_and_inactive_record_is_reused() {
    let (mut producer, bank, first, mut owner) = started(4);
    let free_after_first = producer.free().len();
    let mut second_request = request(&producer, bank);
    let second = with_table(|table| {
        producer
            .start(&mut second_request, Some(table), &mut owner)
            .unwrap()
    });
    let LogicalRequestOutcome::Started {
        record: second,
        logical_slot: 1,
        ..
    } = second
    else {
        panic!("expected second logical allocation, got {second:?}");
    };
    assert_ne!(first, second);
    assert_eq!(producer.free().len(), free_after_first - 1);
    assert_eq!(owner.owner().voice_mask, 3);

    let free_before_reuse = producer.free().len();
    producer.record_mut(second).unwrap().flags &= !8;
    let mut third_request = request(&producer, bank);
    let third = with_table(|table| {
        producer
            .start(&mut third_request, Some(table), &mut owner)
            .unwrap()
    });
    assert!(matches!(
        third,
        LogicalRequestOutcome::Started {
            record,
            logical_slot: 1,
            ..
        } if record == second
    ));
    assert_eq!(producer.free().len(), free_before_reuse);
    assert!(producer.events().iter().any(|event| matches!(
        event,
        SoundRequestEvent::LogicalSlotReused {
            record,
            logical_slot: 1
        } if *record == second
    )));
}

#[test]
fn selector_stops_at_bank_capacity_before_an_older_matching_record() {
    let (mut producer, bank, _first, mut owner) = started(4);
    let mut second = request(&producer, bank);
    let outcome = with_table(|table| {
        producer
            .start(&mut second, Some(table), &mut owner)
            .unwrap()
    });
    assert!(matches!(
        outcome,
        LogicalRequestOutcome::Started {
            logical_slot: 1,
            ..
        }
    ));
    producer.record_mut(bank).unwrap().capacity = 1;

    let mut oldest = request(&producer, bank);
    oldest.slot = 0;
    let before = producer.clone();
    assert_eq!(producer.status(&oldest, None).unwrap(), 0);
    assert_eq!(producer, before);
}

#[test]
fn logical_exhaustion_can_emit_command13_but_never_starts_owner() {
    let (mut producer, bank) = grouped(1, 1);
    producer.record_mut(bank).unwrap().flags = 8;
    let mut request = producer.request(Some(bank), SoundResourceId::new(1));
    let mut owner = owner();
    let outcome = producer.start(&mut request, None, &mut owner).unwrap();
    assert_eq!(
        outcome,
        LogicalRequestOutcome::Unavailable {
            request_slot: -1,
            record: Some(bank),
            command_inserted: true,
        }
    );
    assert_eq!(command_opcodes(&producer), vec![13]);
    assert_eq!(owner.owner().voice_mask, 0);
    assert!(
        !producer
            .events()
            .iter()
            .any(|event| matches!(event, SoundRequestEvent::OwnerStarted(_)))
    );
}

#[test]
fn slot_32_exhaustion_preserves_free_record_and_does_not_allocate() {
    let (mut producer, bank) = grouped(33, 32);
    for index in 0..=32 {
        producer
            .record_mut(LogicalRecordId::new(index))
            .unwrap()
            .flags = 8;
    }
    let free_before = producer.free().to_vec();
    let mut request = producer.request(Some(bank), SoundResourceId::new(1));
    let mut owner = owner();
    let outcome = producer.start(&mut request, None, &mut owner).unwrap();
    assert!(matches!(
        outcome,
        LogicalRequestOutcome::Unavailable {
            request_slot: -1,
            ..
        }
    ));
    assert_eq!(producer.free(), free_before);
    assert_eq!(owner.owner().voice_mask, 0);
}

#[test]
fn command_free_exhaustion_is_not_reported_as_an_inserted_command() {
    let (mut producer, bank, _record, mut owner) = started(1);
    assert_eq!(producer.queue().free_len(), 0);
    let mut request = request(&producer, bank);
    request.slot = 0;
    let outcome = with_table(|table| {
        producer
            .start(&mut request, Some(table), &mut owner)
            .unwrap()
    });
    assert!(matches!(
        outcome,
        LogicalRequestOutcome::Started {
            command_inserted: false,
            ..
        }
    ));
    assert_eq!(command_opcodes(&producer), vec![9, 10, 8, 2]);
    assert!(producer.events().iter().any(|event| matches!(
        event,
        SoundRequestEvent::CommandInserted {
            command: sound_request::LogicalCommand { opcode: 2, .. },
            inserted: false,
            ..
        }
    )));
}

#[test]
fn recycle_order_stale_request_and_reconstruction_are_checked() {
    let (mut producer, bank) = grouped(3, 2);
    let record = bank;
    let mut owner = owner();
    let mut initial = request(&producer, bank);
    let outcome = with_table(|table| {
        producer
            .start(&mut initial, Some(table), &mut owner)
            .unwrap()
    });
    assert!(matches!(outcome, LogicalRequestOutcome::Started { .. }));
    producer.record_mut(record).unwrap().state = 2;
    let recycled = producer.recycle(Some(bank)).unwrap();
    assert_eq!(
        recycled.records,
        vec![LogicalRecordId::new(2), LogicalRecordId::new(1)]
    );
    assert_eq!(recycled.command_inserted, vec![true]);
    assert_eq!(
        producer.free(),
        &[
            LogicalRecordId::new(1),
            LogicalRecordId::new(2),
            LogicalRecordId::new(0)
        ]
    );
    assert_eq!(command_opcodes(&producer), vec![9, 10, 8, 2, 3]);
    assert_eq!(producer.record(record).unwrap().owner, None);
    assert_eq!(producer.record(record).unwrap().logical_slot, 0);

    let starts_before = producer.events().len();
    let mut stale = producer.request(Some(bank), SoundResourceId::new(1));
    stale.slot = 0;
    let outcome = producer.start(&mut stale, None, &mut owner).unwrap();
    assert!(matches!(
        outcome,
        LogicalRequestOutcome::Unavailable { record: None, .. }
    ));
    assert_eq!(producer.events().len(), starts_before);

    let new_bank = producer.construct_group(1).unwrap().unwrap();
    assert_eq!(new_bank, LogicalRecordId::new(1));
    let mut reused = request(&producer, new_bank);
    let outcome = with_table(|table| {
        producer
            .start(&mut reused, Some(table), &mut owner)
            .unwrap()
    });
    assert!(matches!(
        outcome,
        LogicalRequestOutcome::Started {
            logical_slot: 0,
            ..
        }
    ));
}

#[test]
fn reset_rejects_old_request_without_mutating_new_epoch() {
    let (mut producer, bank, _record, mut owner) = started(2);
    let mut old_request = request(&producer, bank);
    old_request.slot = 0;
    producer.reset().unwrap();
    let before = producer.clone();
    assert_eq!(
        with_table(|table| producer.start(&mut old_request, Some(table), &mut owner)),
        Err(SoundRequestError::StaleRequest {
            request: 0,
            current: 1,
        })
    );
    assert_eq!(producer, before);

    let bank = producer.construct_group(1).unwrap().unwrap();
    let mut current = request(&producer, bank);
    let outcome = with_table(|table| {
        producer
            .start(&mut current, Some(table), &mut owner)
            .unwrap()
    });
    assert!(matches!(
        outcome,
        LogicalRequestOutcome::Started {
            logical_slot: 0,
            ..
        }
    ));
}

#[test]
fn single_and_all_status_have_distinct_flag8_semantics() {
    let (mut producer, bank, record, _owner) = started(2);
    producer.record_mut(record).unwrap().flags = 0;
    let mut single = producer.request(Some(bank), SoundResourceId::new(1));
    single.slot = 0;
    assert_eq!(producer.status(&single, None).unwrap(), 1);
    let mut all = producer.request(Some(bank), SoundResourceId::new(1));
    all.slot = -1;
    assert_eq!(producer.status(&all, None).unwrap(), 0);

    producer.record_mut(record).unwrap().logical_slot = 0xFFFE;
    single.slot = -2;
    assert_eq!(producer.status(&single, None).unwrap(), 0);
}

#[test]
fn active_single_refresh_preserves_record_but_pitch_uses_requested_descriptor() {
    let (mut producer, bank, record, _owner) = started(2);
    while producer.pop_command().is_some() {}
    producer.record_mut(record).unwrap().retry = Some(3);
    let before = *producer.record(record).unwrap();
    let event_start = producer.events().len();
    let mut request = producer.request(Some(bank), SoundResourceId::new(2));
    request.slot = 0;
    request.flags = 1 | 4;
    let mut bytes = resource_bytes();
    put32(&mut bytes, 0x0C, 0x007F_0800);
    let resources = SpsxSoundResources::parse(&bytes).unwrap();
    // 518FC skips 511A0 for an active mode-0 record, but $s3 still addresses
    // the requested descriptor and supplies command8 pitch at 51A68.
    assert_eq!(producer.status(&request, Some(&resources.primary)), Ok(1));
    assert_eq!(*producer.record(record).unwrap(), before);
    assert_eq!(producer.samples_len(), 1);
    assert!(
        !producer.events()[event_start..]
            .iter()
            .any(|event| matches!(event, SoundRequestEvent::RecordProduced { .. }))
    );
    assert_eq!(command_opcodes(&producer), [8]);
    assert_eq!(producer.queue().active()[0].command.value_04, Some(22_050));
}

#[test]
fn inactive_high_bit_single_mode0_returns_before_commands_or_flag_writes() {
    let (mut producer, bank, record, _owner) = started(2);
    while producer.pop_command().is_some() {}
    producer.record_mut(record).unwrap().flags = 0;
    let before = producer.clone();
    let mut request = producer.request(Some(bank), SoundResourceId::new(1));
    request.slot = 0;
    request.flags = 0x8000_0008;
    // 51954 sees schedule1; mode0 != 1 at 5196C returns0 with no writer.
    assert_eq!(producer.status(&request, None), Ok(0));
    assert_eq!(producer, before);
}

#[test]
fn active_refresh_missing_sample_stops_after_original_offset_write() {
    let (mut producer, bank) = grouped(1, 1);
    producer.record_mut(bank).unwrap().flags = 8;
    let mut request = producer.request(Some(bank), SoundResourceId::new(1));
    request.slot = 0;
    request.flags = 0x11;
    request.stream_offset_28 = 0x1234;
    assert_eq!(
        with_table(|table| producer.status(&request, Some(table))),
        Err(SoundRequestError::MissingRecordField {
            record: bank,
            offset: 0x44,
            pc: 0x51920
        })
    );
    assert_eq!(
        producer.record(bank).unwrap().stream_offset_48,
        Some(0x1234)
    );
    assert!(!producer.record(bank).unwrap().sample_known);
    assert_eq!(producer.record(bank).unwrap().flags, 8);
    assert_eq!(producer.samples_len(), 0);
    assert!(producer.queue().active().is_empty());
}

#[test]
fn all_status_uses_bank_capacity_and_one_high_bit_store_per_record() {
    let (mut producer, bank, first, mut owner) = started(5);
    for _ in 0..2 {
        let mut next = request(&producer, bank);
        with_table(|table| producer.start(&mut next, Some(table), &mut owner).unwrap());
    }
    while producer.pop_command().is_some() {}
    let second = producer.record(first).unwrap().previous.unwrap();
    // 51438 reads bank+3D even when traversing another record.
    producer.record_mut(second).unwrap().capacity = 1;
    let event_start = producer.events().len();
    let mut request = producer.request(Some(bank), SoundResourceId::new(1));
    request.flags = 0x8000_0000;
    assert_eq!(producer.status(&request, None), Ok(7));
    let stores: Vec<_> = producer.events()[event_start..]
        .iter()
        .filter_map(|event| match event {
            SoundRequestEvent::RecordFlagsWritten {
                record, value, pc, ..
            } => Some((*record, *value, *pc)),
            _ => None,
        })
        .collect();
    assert_eq!(stores.len(), 3);
    assert!(
        stores
            .iter()
            .all(|(_, value, pc)| *value == 0x8000_0008 && *pc == 0x51714)
    );
}

#[test]
fn all_status_and_recycle_keep_reverse_record_identity_and_payload_order() {
    let (mut producer, bank, _first, mut owner) = started(5);
    for expected_slot in [1i16, 2] {
        let mut next = request(&producer, bank);
        let outcome =
            with_table(|table| producer.start(&mut next, Some(table), &mut owner).unwrap());
        assert!(matches!(
            outcome,
            LogicalRequestOutcome::Started { logical_slot, .. } if logical_slot == expected_slot as u16
        ));
    }
    let mut status = producer.request(Some(bank), SoundResourceId::new(1));
    status.flags = 2;
    status.balance_left = -200;
    status.balance_right = 200;
    assert_eq!(producer.status(&status, None).unwrap(), 7);
    let commands: Vec<_> = producer
        .queue()
        .active()
        .iter()
        .filter(|active| active.command.opcode == 10)
        .collect();
    let last = commands.len() - 3;
    let identities: Vec<usize> = commands[last..]
        .iter()
        .map(|active| active.command.record.unwrap().index())
        .collect();
    assert_eq!(identities, vec![4, 3, 2]);
    for command in &commands[last..] {
        assert_eq!(command.command.value_04, Some(0xFFFF_FF80));
        assert_eq!(command.command.value_08, Some(0x7F));
        assert_eq!(command.relative_delay, 0);
    }
}

#[test]
fn multichannel_and_late_completion_do_not_change_logical_identity() {
    let (producer, _bank, record, owner) = started(4);
    let mut stream = downstream_stream(&producer, record, 2, 2);
    let outcome = stream
        .execute_command2(VoiceRecordId::new(0), &mut 0)
        .unwrap();
    assert!(matches!(outcome, Command2Outcome::Started(_)));
    assert_eq!(producer.record(record).unwrap().logical_slot, 0);
    assert_eq!(owner.owner().voice_mask, 1);
    stream.complete_mask24(3).unwrap();
    let first = stream.next_boundary(VoiceRecordId::new(0), 0).unwrap();
    let second = stream.next_boundary(VoiceRecordId::new(0), 1).unwrap();
    let (VoiceBoundary::SpuStatus(first), VoiceBoundary::SpuStatus(second)) = (first, second)
    else {
        panic!("expected explicit status requests");
    };
    stream.complete_spu_status(second, 0).unwrap();
    stream.complete_spu_status(first, 0).unwrap();
    assert_eq!(
        stream.complete_spu_status(second, 0),
        Err(sound_stream::SoundStreamError::Voice(
            VoiceError::UnexpectedRequest(second.node)
        ))
    );
    stream.release_channel(VoiceRecordId::new(0), 0).unwrap();
    stream.release_channel(VoiceRecordId::new(0), 1).unwrap();
    assert_eq!(
        stream.pool().recyclable(),
        &[VoiceNodeId::new(0), VoiceNodeId::new(1)]
    );
    assert_eq!(producer.record(record).unwrap().logical_slot, 0);
}

#[test]
fn test_only_adapter_runs_produced_record_through_service_and_completion() {
    let (producer, _bank, logical_record, owner) = started(1);
    let producer_before = producer.clone();
    let stream_record = producer
        .stream_record(logical_record, VoiceRecordId::new(0))
        .unwrap();
    let sample_id = producer.record(logical_record).unwrap().sample.unwrap();
    let selected = producer
        .sample(sample_id)
        .unwrap()
        .selected
        .mode0()
        .unwrap();
    let mut service = SoundService::new(SoundServiceConfig {
        driver: StreamDriver {
            mode_4c: 0,
            minimum_delay: 60,
            volume_scale: 0x1000,
        },
        context: StreamContext {
            mask_2c: 0,
            stream_ready_80: 1,
            flags_90: 4,
            mode_a4: 2,
            balance_control_bc: 0,
            volume_scale_c0: 0x1000,
        },
        context_queue_34: 0,
        context_event_7c: 0,
        records: vec![SoundRecordConfig {
            command_byte: 0x55,
            channel_count: 1,
            owner_voice: Some(producer.record(logical_record).unwrap().logical_slot),
        }],
        constructed_records: vec![stream_record],
        initial_samples: vec![SampleData {
            sample_count: selected.sample_count,
            pitch_flags: selected.raw.pitch_flags,
            loop_halfword: selected.raw.loop_halfword(),
        }],
        nodes: vec![node(0)],
        owner: *owner.owner(),
        logical_current: None,
    })
    .unwrap();
    let voice_record = VoiceRecordId::new(0);
    assert_eq!(
        service.execute_command2(voice_record).unwrap(),
        SoundRequestOutcome::Started {
            record: voice_record,
            command4_delay: Some(60),
        }
    );
    let pass = service.hardware_pass().unwrap();
    assert_eq!(pass.requests.len(), 2);
    match &pass.requests[0] {
        SoundBackendRequest::ApplyNode {
            node,
            voice_bit,
            flags_18,
            volume_left,
            volume_right,
            pitch,
            sample_data,
            loop_target,
            flags_4e,
            flags_50,
            ..
        } => {
            assert_eq!(*node, VoiceNodeId::new(0));
            assert_eq!(*voice_bit, 1);
            assert_eq!(*flags_18, 0x50093);
            assert_eq!(*volume_left, 0xF010);
            assert_eq!(*volume_right, 0xF010);
            assert_eq!(*pitch, 0x1000);
            assert_eq!(*sample_data, sample_id);
            assert_eq!(*loop_target, LoopTarget::NonLoop);
            assert_eq!(*flags_4e, 0);
            assert_eq!(*flags_50, 4);
        }
        other => panic!("expected full node payload, got {other:?}"),
    }
    assert!(matches!(
        pass.requests[1],
        SoundBackendRequest::Mask24 { mask: 1, .. }
    ));
    for request in &pass.requests {
        service
            .complete_backend(request.action(), SoundBackendCompletion::Complete)
            .unwrap();
    }
    let status = service.hardware_pass().unwrap();
    assert_eq!(status.requests.len(), 1);
    let SoundBackendRequest::Status { action, .. } = status.requests[0] else {
        panic!("expected status observation");
    };
    service
        .complete_backend(action, SoundBackendCompletion::Status(0))
        .unwrap();
    assert!(matches!(
        service.dispatch_next(),
        Err(SoundServiceError::Clock(
            SoundClockError::DispatchLimit { .. }
        ))
    ));
    assert_eq!(service.record(voice_record).unwrap().state, 0);
    assert_eq!(
        service.pool().record(voice_record).unwrap().channels(),
        &[None]
    );
    assert!(service.events().iter().any(|event| matches!(
        event,
        SoundServiceEvent::RecordStateWritten {
            value: 3,
            pc: 0x4E338,
            ..
        }
    )));
    assert!(
        service
            .events()
            .iter()
            .any(|event| matches!(event, SoundServiceEvent::ChannelRecycled { .. }))
    );
    assert!(
        !service
            .events()
            .iter()
            .any(|event| matches!(event, SoundServiceEvent::StreamStopped { .. }))
    );
    assert_eq!(
        service
            .owner_status(voice_record, 0)
            .unwrap()
            .unwrap()
            .voice_mask,
        0
    );
    assert_eq!(producer, producer_before);
    assert_eq!(
        producer
            .events()
            .iter()
            .filter(|event| matches!(event, SoundRequestEvent::OwnerStarted(_)))
            .count(),
        1
    );
}

#[test]
fn unknown_sample_and_all_record_refresh_are_typed_frontiers() {
    let (mut producer, bank) = grouped(1, 1);
    let mut request = producer.request(Some(bank), SoundResourceId::new(1));
    let mut owner = owner();
    let outcome = producer.start(&mut request, None, &mut owner).unwrap();
    assert!(matches!(outcome, LogicalRequestOutcome::Started { .. }));
    assert_eq!(
        producer.stream_record(bank, VoiceRecordId::new(0)),
        Err(SoundRequestError::MissingRecordField {
            record: bank,
            offset: 0x44,
            pc: 0x0004E140,
        })
    );

    let (mut producer, bank, _record, _owner) = started(2);
    let mut all = producer.request(Some(bank), SoundResourceId::new(1));
    all.flags = 1;
    let before = producer.clone();
    assert_eq!(
        producer.status(&all, None),
        Err(SoundRequestError::AllRecordRefreshMapping { pc: 0x0005146C })
    );
    assert_eq!(producer, before);
}

#[test]
fn missing_refresh_resource_is_an_ordinary_failure_before_flag8_or_owner_start() {
    let (mut producer, bank) = grouped(1, 1);
    let mut request = producer.request(Some(bank), SoundResourceId::new(1));
    request.flags = 1;
    let mut owner = owner();
    let outcome = producer.start(&mut request, None, &mut owner).unwrap();
    assert!(matches!(
        outcome,
        LogicalRequestOutcome::Unavailable { record: None, .. }
    ));
    assert_eq!(producer.record(bank).unwrap().flags, 0);
    assert!(producer.queue().active().is_empty());
    assert_eq!(owner.owner().voice_mask, 0);
}

#[test]
fn group_exhaustion_preserves_partial_original_writes() {
    let mut producer = SoundRequestProducer::fresh(2).unwrap();
    assert_eq!(producer.construct_group(3).unwrap(), None);
    assert_eq!(producer.free().len(), 0);
    assert_eq!(producer.allocated_head(), Some(LogicalRecordId::new(0)));
    assert_eq!(
        producer
            .events()
            .iter()
            .filter(|event| matches!(event, SoundRequestEvent::GroupRecordInitialized { .. }))
            .count(),
        2
    );
}

#[test]
fn command_queue_removal_preserves_payload_delay_wrapping_and_exhaustion() {
    let mut queue = LogicalCommandQueue::new(2).unwrap();
    let first = LogicalCommand {
        opcode: 9,
        record: Some(LogicalRecordId::new(0)),
        value_04: Some(0x1234_5678),
        value_08: None,
    };
    let second = LogicalCommand {
        opcode: 10,
        record: Some(LogicalRecordId::new(1)),
        value_04: Some(0xFFFF_FFE0),
        value_08: Some(0x40),
    };
    assert_eq!(queue.insert(first, 0xFFFF_FFF0), Ok(true));
    assert_eq!(queue.insert(second, 0x20), Ok(true));
    assert_eq!(queue.active()[0].relative_delay, 0xFFFF_FFF0);
    assert_eq!(queue.active()[1].relative_delay, 0x30);
    let full = queue.clone();
    assert_eq!(queue.insert(second, 0), Ok(false));
    assert_eq!(queue, full);

    assert_eq!(queue.remove_record(LogicalRecordId::new(0)), Ok(1));
    assert_eq!(queue.active().len(), 1);
    assert_eq!(queue.active()[0].command, second);
    assert_eq!(queue.active()[0].relative_delay, 0x20);
    assert_eq!(queue.free_len(), 1);
}
