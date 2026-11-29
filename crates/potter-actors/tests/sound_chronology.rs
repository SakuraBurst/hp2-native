//! Chronological state, original-subset and partial-failure checks for task-031C.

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

use sound_init::SpsxSoundResources;
use sound_request::{
    ActiveLogicalCommand, LogicalCommand, LogicalDriverConfig, SoundRequestProducer,
};
use sound_service::{
    SoundChronologyPayload, SoundDispatchOutcome, SoundRecordConfig, SoundRequestOutcome,
    SoundResourceId, SoundService, SoundServiceConfig,
};
use sound_state::OwnerState;
use sound_stream::{LoopTarget, SampleDataId, StreamContext, StreamDriver, StreamNode};
use sound_voice::{VoiceNodeId, VoiceRecordId};

fn config() -> SoundServiceConfig {
    SoundServiceConfig {
        driver: StreamDriver {
            mode_4c: 0,
            minimum_delay: 0x3C,
            volume_scale: 0x7F,
        },
        context: StreamContext {
            mask_2c: 0x0040_0000,
            stream_ready_80: 5,
            flags_90: 0,
            mode_a4: 1,
            balance_control_bc: 0,
            volume_scale_c0: 0x1000,
        },
        context_queue_34: 0,
        context_event_7c: 0,
        records: vec![SoundRecordConfig {
            command_byte: 0x55,
            channel_count: 1,
            owner_voice: None,
        }],
        constructed_records: Vec::new(),
        initial_samples: Vec::new(),
        nodes: (0..22)
            .map(|index| StreamNode {
                id: VoiceNodeId::new(index),
                flags_18: 0,
                volume_left: 0,
                volume_right: 0,
                pitch: 0x3FFF,
                sample_data: SampleDataId::new(999),
                loop_target: LoopTarget::NonLoop,
                flags_4e: 0,
                flags_50: 0,
            })
            .collect(),
        owner: OwnerState {
            slot: 0,
            handle: 1,
            voice_mask: 0,
        },
        logical_current: Some(ActiveLogicalCommand {
            command: LogicalCommand::zero(),
            relative_delay: 0x3C,
        }),
    }
}

fn original_service_with_trace(trace: bool) -> (SoundService, sound_request::LogicalRecordId) {
    let mut driver = LogicalDriverConfig::fresh(4).unwrap();
    driver.pending_value_04 = Some(0x33);
    driver.pending_value_08 = Some(0x43);
    let producer = SoundRequestProducer::new(driver).unwrap();
    let mut service = SoundService::new_with_logical(config(), producer).unwrap();
    let bank = service.construct_logical_group(1).unwrap().unwrap();
    if trace {
        service.enable_chronology();
    }
    (service, bank)
}

fn original_service() -> (SoundService, sound_request::LogicalRecordId) {
    original_service_with_trace(true)
}

fn run_original_chain() -> SoundService {
    run_chain(true)
}

fn run_chain(trace: bool) -> SoundService {
    let bytes =
        hp2_test_data::wad_chunk("T1I0M001.WAD", hp2_potter_static_world::wad::TAG_SPSX).unwrap();
    let resources = SpsxSoundResources::parse(&bytes).unwrap();
    let table = resources.relocation_table(1).unwrap();
    let selected = table.sample(3).unwrap();
    assert_eq!(selected.sample_count, 79_128);
    assert_eq!(selected.rate_divisor(), 44_100);

    let (mut service, bank) = original_service_with_trace(trace);
    let mut initial = service
        .logical_request(Some(bank), SoundResourceId::new(262))
        .unwrap();
    initial.flags = 0xD;
    initial.selector = 3;
    initial.volume = 0x7E;
    initial.balance_left = 0x33;
    initial.balance_right = 0x43;
    initial.pitch = 0x1000;
    service.execute_logical_request(&table, initial).unwrap();

    let mut late = service
        .logical_request(Some(bank), SoundResourceId::new(262))
        .unwrap();
    late.slot = -1;
    late.flags = 2;
    late.balance_left = 0x7F;
    late.balance_right = 0x7D;
    assert_eq!(service.logical_status(&late, Some(&table)), Ok(1));

    for expected in [0, 9, 8, 2, 10] {
        assert_eq!(service.current_logical().unwrap().command.opcode, expected);
        let outcome = service.dispatch_next().unwrap();
        if expected == 2 {
            assert_eq!(
                outcome,
                Some(SoundDispatchOutcome::Command2(
                    SoundRequestOutcome::Started {
                        record: VoiceRecordId::new(0),
                        command4_delay: Some(1794),
                    }
                ))
            );
        }
    }
    assert_eq!(service.hardware_pass().unwrap().requests.len(), 3);
    service
}

#[test]
fn original_chain_is_globally_chronological_with_full_linked_snapshots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let service = run_original_chain();
    let events = service.chronology();
    assert!(!events.is_empty());
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.sequence, index);
        assert_eq!(event.before.nodes.len(), 22);
        assert_eq!(event.after.nodes.len(), 22);
        if index != 0 {
            assert!(
                events[index - 1].after == event.before,
                "broken link {} -> {} at sequence {index}",
                events[index - 1].stage,
                event.stage,
            );
        }
    }
    let handlers: Vec<u16> = events
        .iter()
        .filter_map(|event| match event.payload {
            SoundChronologyPayload::Handler { command, .. } => Some(command.opcode),
            _ => None,
        })
        .collect();
    assert_eq!(handlers, [0, 9, 8, 2, 10]);
    let insertions: Vec<u16> = events
        .iter()
        .filter_map(|event| match event.payload {
            SoundChronologyPayload::QueueInsert { command, .. } => Some(command.opcode),
            _ => None,
        })
        .collect();
    assert_eq!(insertions, [9, 8, 2, 10]);
    assert_eq!(
        events
            .iter()
            .filter(|event| event.stage == "next_pop")
            .count(),
        5
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.stage == "backend")
            .count(),
        3
    );
    assert!(events[0].before.active.is_empty());
    assert_eq!(events[0].before.available.len(), 22);
    assert_eq!(
        events[0].before.logical.as_ref().unwrap().records[0].state,
        0
    );
    assert_eq!(events[0].before.driver.minimum_delay, 60);
    assert_eq!(events[0].before.driver.volume_scale, 0x7F);
    let final_state = &events.last().unwrap().after;
    assert_eq!(final_state.active, [VoiceNodeId::new(21)]);
    assert_eq!(final_state.current_logical.unwrap().command.opcode, 0);
    assert_eq!(final_state.current_logical.unwrap().relative_delay, 60);
    let queue = &final_state.logical.as_ref().unwrap().queue;
    assert_eq!(queue.active().len(), 1);
    assert_eq!(queue.active()[0].command.opcode, 4);
    assert_eq!(queue.active()[0].relative_delay, 1734);
    assert_eq!(queue.free_len(), 15);

    for event in events {
        println!("HP2S030 {}", event_json(event));
    }
}

fn array<T>(values: &[T], convert: impl Fn(&T) -> String) -> String {
    format!(
        "[{}]",
        values.iter().map(convert).collect::<Vec<_>>().join(",")
    )
}

fn optional(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "null".to_string(), |value| value.to_string())
}

fn logical_id(value: Option<sound_request::LogicalRecordId>) -> String {
    optional(value.map(|id| id.index()))
}

fn voice_id(value: Option<VoiceRecordId>) -> String {
    optional(value.map(|id| id.index()))
}

fn active_json(active: &ActiveLogicalCommand) -> String {
    format!(
        "{{\"command\":{},\"relative_delay\":{}}}",
        command_json(&active.command),
        active.relative_delay
    )
}

fn command_json(command: &LogicalCommand) -> String {
    format!(
        "{{\"opcode\":{},\"record\":{},\"value_04\":{},\"value_08\":{}}}",
        command.opcode,
        logical_id(command.record),
        optional(command.value_04),
        optional(command.value_08)
    )
}

fn queue_json(queue: &sound_request::LogicalCommandQueue) -> String {
    let active = queue.active();
    let head = active
        .first()
        .map_or_else(|| "null".to_string(), active_json);
    let tail = active
        .last()
        .map_or_else(|| "null".to_string(), active_json);
    format!(
        "{{\"capacity\":{},\"count\":{},\"free\":{},\"head\":{},\"tail\":{},\"active\":{}}}",
        queue.capacity(),
        active.len(),
        queue.free_len(),
        head,
        tail,
        array(active, active_json)
    )
}

fn logical_record_json(record: &sound_request::LogicalRecord) -> String {
    format!(
        concat!(
            "{{\"id\":{},\"owner\":{},\"logical_slot\":{},\"capacity\":{},\"flags\":{},",
            "\"pitch\":{},\"rate_divisor\":{},\"volume_left\":{},\"volume_right\":{},",
            "\"balance_left\":{},\"balance_right\":{},\"state\":{},\"volume_select\":{},",
            "\"channel_count\":{},\"retry\":{},\"schedule_mode\":{},\"stream_flag\":{},",
            "\"sample\":{},\"sample_known\":{},\"stream_offset_48\":{},\"next\":{},\"previous\":{}}}"
        ),
        record.id.index(),
        logical_id(record.owner),
        record.logical_slot,
        record.capacity,
        record.flags,
        record.pitch,
        optional(record.rate_divisor),
        record.volume_left,
        record.volume_right,
        optional(record.balance_left),
        optional(record.balance_right),
        record.state,
        optional(record.volume_select),
        record.channel_count,
        optional(record.retry),
        optional(record.schedule_mode),
        optional(record.stream_flag),
        optional(record.sample.map(|sample| sample.index())),
        record.sample_known,
        optional(record.stream_offset_48),
        logical_id(record.next),
        logical_id(record.previous)
    )
}

fn selected_sample_json(sample: &sound_init::SelectedSample) -> String {
    format!(
        concat!(
            "{{\"sample_count\":{},\"data_offset\":{},\"data_len\":{},\"rate_divisor\":{},",
            "\"schedule_mode\":{},\"flags_0c\":{},\"flags_0e\":{},\"source_word_00\":{},",
            "\"pitch_flags\":{},\"word_08\":{},\"raw_flags_0c\":{},\"raw_flags_0e\":{},",
            "\"data_word\":{},\"loop_halfword\":{}}}"
        ),
        sample.sample_count,
        sample.data_offset,
        sample.data_len,
        sample.rate_divisor(),
        sample.schedule_mode(),
        sample.flags_0c,
        sample.flags_0e,
        sample.raw.source_word_00,
        sample.raw.pitch_flags,
        sample.raw.word_08,
        sample.raw.flags_0c,
        sample.raw.flags_0e,
        sample.raw.data_word,
        sample.raw.loop_halfword()
    )
}

fn logical_sample_json(sample: &sound_request::LogicalSample) -> String {
    format!(
        "{{\"resource\":{},\"selector\":{},\"selected\":{}}}",
        sample.resource.value(),
        sample.selector,
        selected_sample_json(&sample.selected.mode0().unwrap())
    )
}

fn logical_snapshot_json(snapshot: &sound_request::LogicalDriverSnapshot) -> String {
    format!(
        concat!(
            "{{\"records\":{},\"free\":{},\"allocated\":{},\"allocated_head\":{},\"queue\":{},",
            "\"samples\":{},\"pending_opcode\":{},\"pending_record\":{},\"pending_value_04\":{},",
            "\"pending_value_08\":{},\"context_ready\":{},\"driver_mode\":{},\"global_flags_90\":{}}}"
        ),
        array(&snapshot.records, logical_record_json),
        array(&snapshot.free, |id| id.index().to_string()),
        array(&snapshot.allocated, |id| id.index().to_string()),
        logical_id(snapshot.allocated_head),
        queue_json(&snapshot.queue),
        array(&snapshot.samples, logical_sample_json),
        snapshot.pending_opcode,
        logical_id(snapshot.pending_record),
        optional(snapshot.pending_value_04),
        optional(snapshot.pending_value_08),
        snapshot.context_ready,
        snapshot.driver_mode,
        snapshot.global_flags_90
    )
}

fn stream_sample_json(sample: &sound_stream::StreamSample) -> String {
    format!(
        "{{\"volume\":{},\"flags_08\":{},\"flags_0c\":{},\"flags_0e\":{},\"data\":{}}}",
        sample.volume,
        sample.flags_08,
        sample.flags_0c,
        sample.flags_0e,
        sample.data.index()
    )
}

fn stream_record_json(record: &sound_stream::StreamRecord) -> String {
    format!(
        concat!(
            "{{\"id\":{},\"flags\":{},\"pitch\":{},\"rate_divisor\":{},\"volume_left\":{},",
            "\"volume_right\":{},\"balance_left\":{},\"balance_right\":{},\"state\":{},",
            "\"volume_select\":{},\"channel_count\":{},\"retry\":{},\"schedule_mode\":{},",
            "\"stream_flag\":{},\"sample\":{}}}"
        ),
        record.id.index(),
        record.flags,
        record.pitch,
        record.rate_divisor,
        record.volume_left,
        record.volume_right,
        record.balance_left,
        record.balance_right,
        record.state,
        record.volume_select,
        record.channel_count,
        record.retry,
        record.schedule_mode,
        record.stream_flag,
        record
            .sample
            .as_ref()
            .map_or_else(|| "null".to_string(), stream_sample_json)
    )
}

fn stream_node_json(node: &StreamNode) -> String {
    let loop_target = match node.loop_target {
        LoopTarget::NonLoop => "{\"kind\":\"non_loop\"}".to_string(),
        LoopTarget::Sample(sample) => {
            format!("{{\"kind\":\"sample\",\"data\":{}}}", sample.index())
        }
    };
    format!(
        concat!(
            "{{\"id\":{},\"flags_18\":{},\"volume_left\":{},\"volume_right\":{},\"pitch\":{},",
            "\"sample_data\":{},\"loop_target\":{},\"flags_4e\":{},\"flags_50\":{}}}"
        ),
        node.id.index(),
        node.flags_18,
        node.volume_left,
        node.volume_right,
        node.pitch,
        node.sample_data.index(),
        loop_target,
        node.flags_4e,
        node.flags_50
    )
}

fn voice_record_json(record: &sound_voice::VoiceRecord) -> String {
    format!(
        "{{\"state\":{},\"command_byte\":{},\"channels\":{}}}",
        record.state(),
        record.command_byte(),
        array(record.channels(), |node| optional(
            node.map(|id| id.index())
        ))
    )
}

fn voice_node_json(node: &sound_voice::VoiceNode) -> String {
    format!(
        concat!(
            "{{\"owner\":{},\"index\":{},\"voice_bit\":{},\"hardware_word\":{},",
            "\"flags_18\":{},\"request_epoch\":{}}}"
        ),
        voice_id(node.owner()),
        node.index(),
        node.voice_bit(),
        optional(node.hardware_word()),
        node.flags_18(),
        node.request_epoch()
    )
}

fn legacy_command_json(command: &sound_clock::Command) -> String {
    format!(
        "{{\"opcode\":{},\"record\":{}}}",
        command.opcode,
        command.record.index()
    )
}

fn legacy_active_json(active: &sound_clock::ActiveCommand) -> String {
    format!(
        "{{\"command\":{},\"relative_delay\":{}}}",
        legacy_command_json(&active.command),
        active.relative_delay
    )
}

fn backend_json(request: &sound_service::SoundBackendRequest) -> String {
    match request {
        sound_service::SoundBackendRequest::ApplyNode {
            action,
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
        } => {
            let loop_target = match loop_target {
                LoopTarget::NonLoop => "{\"kind\":\"non_loop\"}".to_string(),
                LoopTarget::Sample(sample) => {
                    format!("{{\"kind\":\"sample\",\"data\":{}}}", sample.index())
                }
            };
            format!(
                concat!(
                    "{{\"kind\":\"apply_node\",\"action\":{{\"id\":{},\"epoch\":{}}},\"node\":{},",
                    "\"voice_bit\":{},\"flags_18\":{},\"volume_left\":{},\"volume_right\":{},",
                    "\"pitch\":{},\"sample_data\":{},\"loop_target\":{},\"flags_4e\":{},\"flags_50\":{}}}"
                ),
                action.id,
                action.epoch,
                node.index(),
                voice_bit,
                flags_18,
                volume_left,
                volume_right,
                pitch,
                sample_data.index(),
                loop_target,
                flags_4e,
                flags_50
            )
        }
        sound_service::SoundBackendRequest::Mask28 { action, mask } => format!(
            "{{\"kind\":\"mask28\",\"action\":{{\"id\":{},\"epoch\":{}}},\"mask\":{}}}",
            action.id, action.epoch, mask
        ),
        sound_service::SoundBackendRequest::StreamMask2c { action, mask } => format!(
            "{{\"kind\":\"stream_mask2c\",\"action\":{{\"id\":{},\"epoch\":{}}},\"mask\":{}}}",
            action.id, action.epoch, mask
        ),
        sound_service::SoundBackendRequest::Mask24 { action, mask } => format!(
            "{{\"kind\":\"mask24\",\"action\":{{\"id\":{},\"epoch\":{}}},\"mask\":{}}}",
            action.id, action.epoch, mask
        ),
        sound_service::SoundBackendRequest::Status { action, request } => format!(
            concat!(
                "{{\"kind\":\"status\",\"action\":{{\"id\":{},\"epoch\":{}}},",
                "\"record\":{},\"node\":{},\"voice\":{},\"request_epoch\":{}}}"
            ),
            action.id,
            action.epoch,
            request.record.index(),
            request.node.index(),
            request.voice,
            request.request_epoch
        ),
    }
}

fn snapshot_json(snapshot: &sound_service::SoundChronologySnapshot) -> String {
    let logical = snapshot
        .logical
        .as_ref()
        .map_or_else(|| "null".to_string(), logical_snapshot_json);
    let current = snapshot
        .current_logical
        .as_ref()
        .map_or_else(|| "null".to_string(), active_json);
    let pending_logical = snapshot
        .pending_logical
        .as_ref()
        .map_or_else(|| "null".to_string(), active_json);
    let pending_command = snapshot
        .pending_command
        .as_ref()
        .map_or_else(|| "null".to_string(), legacy_command_json);
    format!(
        concat!(
            "{{\"logical\":{},\"logical_to_voice\":{},\"current_logical\":{},\"pending_logical\":{},",
            "\"last_delay\":{},\"legacy_queue\":{{\"count\":{},\"active\":{}}},\"pending_command\":{},",
            "\"driver\":{{\"mode_4c\":{},\"minimum_delay\":{},\"volume_scale\":{}}},",
            "\"context\":{{\"mask_2c\":{},\"stream_ready_80\":{},\"flags_90\":{},\"mode_a4\":{},",
            "\"balance_control_bc\":{},\"volume_scale_c0\":{}}},\"context_queue_34\":{},",
            "\"context_event_7c\":{},\"owner\":{{\"slot\":{},\"handle\":{},\"voice_mask\":{}}},",
            "\"records\":{},\"voice_records\":{},\"nodes\":{},\"voice_nodes\":{},\"available\":{},",
            "\"active\":{},\"recyclable\":{},\"mask_20\":{},\"mask_24\":{},\"mask_28\":{},",
            "\"samples\":{},\"selected_resources\":{},\"pending_backend\":{},",
            "\"restore_after_backend\":{},\"epoch\":{}}}"
        ),
        logical,
        array(&snapshot.logical_to_voice, |id| voice_id(*id)),
        current,
        pending_logical,
        snapshot.last_delay,
        snapshot.legacy_queue.active().len(),
        array(snapshot.legacy_queue.active(), legacy_active_json),
        pending_command,
        snapshot.driver.mode_4c,
        snapshot.driver.minimum_delay,
        snapshot.driver.volume_scale,
        snapshot.context.mask_2c,
        snapshot.context.stream_ready_80,
        snapshot.context.flags_90,
        snapshot.context.mode_a4,
        snapshot.context.balance_control_bc,
        snapshot.context.volume_scale_c0,
        snapshot.context_queue_34,
        snapshot.context_event_7c,
        snapshot.owner.slot,
        snapshot.owner.handle,
        snapshot.owner.voice_mask,
        array(&snapshot.records, stream_record_json),
        array(&snapshot.voice_records, voice_record_json),
        array(&snapshot.nodes, stream_node_json),
        array(&snapshot.voice_nodes, voice_node_json),
        array(&snapshot.available, |id| id.index().to_string()),
        array(&snapshot.active, |id| id.index().to_string()),
        array(&snapshot.recyclable, |id| id.index().to_string()),
        snapshot.mask_20,
        snapshot.mask_24,
        snapshot.mask_28,
        array(&snapshot.samples, |sample| format!(
            "{{\"sample_count\":{},\"pitch_flags\":{},\"loop_halfword\":{}}}",
            sample.sample_count, sample.pitch_flags, sample.loop_halfword
        )),
        array(&snapshot.selected_resources, |selected| selected
            .map_or_else(
                || "null".to_string(),
                |(resource, selector)| format!("[{},{}]", resource.value(), selector)
            )),
        array(&snapshot.pending_backend, backend_json),
        snapshot.restore_after_backend,
        snapshot.epoch
    )
}

fn request_json(request: &sound_request::LogicalSoundRequest) -> String {
    format!(
        concat!(
            "{{\"flags\":{},\"resource\":{},\"bank\":{},\"selector\":{},\"slot\":{},\"volume\":{},",
            "\"balance_left\":{},\"balance_right\":{},\"pitch\":{},\"stream_offset_28\":{},",
            "\"epoch\":{}}}"
        ),
        request.flags,
        request.resource.value(),
        logical_id(request.bank),
        request.selector,
        request.slot,
        request.volume,
        request.balance_left,
        request.balance_right,
        request.pitch,
        request.stream_offset_28,
        request.epoch()
    )
}

fn error_json(error: &sound_service::SoundServiceError) -> String {
    use sound_service::{SoundFrontier, SoundServiceError};

    match error {
        SoundServiceError::Frontier(SoundFrontier::MissingLogicalPayload {
            command,
            offset,
            pc,
        }) => format!(
            "{{\"kind\":\"missing_logical_payload\",\"command\":{},\"offset\":{},\"pc\":{}}}",
            active_json(command),
            offset,
            pc
        ),
        SoundServiceError::Stream(sound_stream::SoundStreamError::MissingSample {
            record,
            channel,
        }) => format!(
            "{{\"kind\":\"missing_sample\",\"record\":{},\"channel\":{}}}",
            record.index(),
            channel
        ),
        SoundServiceError::Request(sound_request::SoundRequestError::MissingRecordField {
            record,
            offset,
            pc,
        }) => format!(
            "{{\"kind\":\"missing_record_field\",\"record\":{},\"offset\":{},\"pc\":{}}}",
            record.index(),
            offset,
            pc
        ),
        SoundServiceError::ScaleDivideByZero => {
            "{\"kind\":\"scale_divide_by_zero\",\"pc\":337244}".to_string()
        }
        SoundServiceError::ScaleTableAddress { index, address } => format!(
            "{{\"kind\":\"scale_table_address\",\"index\":{},\"address\":{}}}",
            index, address
        ),
        SoundServiceError::ScaleDriverMismatch { selected, attached } => format!(
            "{{\"kind\":\"scale_driver_mismatch\",\"selected\":{},\"attached\":{}}}",
            selected, attached
        ),
        other => {
            let debug = format!("{other:?}")
                .replace('\\', "\\\\")
                .replace('"', "\\\"");
            format!("{{\"kind\":\"other\",\"debug\":\"{debug}\"}}")
        }
    }
}

fn payload_json(payload: &SoundChronologyPayload) -> String {
    match payload {
        SoundChronologyPayload::Request(request) => format!(
            "{{\"kind\":\"request\",\"request\":{}}}",
            request_json(request)
        ),
        SoundChronologyPayload::ProducerState => "{\"kind\":\"producer_state\"}".to_string(),
        SoundChronologyPayload::QueueInsert {
            command,
            delay,
            inserted,
            call_pc,
        } => format!(
            "{{\"kind\":\"queue_insert\",\"command\":{},\"delay\":{},\"inserted\":{},\"call_pc\":{}}}",
            command_json(command),
            delay,
            inserted,
            call_pc
        ),
        SoundChronologyPayload::OwnerStart => "{\"kind\":\"owner_start\"}".to_string(),
        SoundChronologyPayload::ServiceSync => "{\"kind\":\"service_sync\"}".to_string(),
        SoundChronologyPayload::ScaleWrite { previous, value } => format!(
            "{{\"kind\":\"scale_write\",\"previous\":{},\"value\":{}}}",
            previous, value
        ),
        SoundChronologyPayload::ScaleError { error } => format!(
            "{{\"kind\":\"scale_error\",\"error\":{}}}",
            error_json(error)
        ),
        SoundChronologyPayload::Handler {
            command,
            handler_pc,
            return_pc,
        } => format!(
            "{{\"kind\":\"handler\",\"command\":{},\"handler_pc\":{},\"return_pc\":{}}}",
            command_json(command),
            handler_pc,
            return_pc
        ),
        SoundChronologyPayload::HandlerError {
            command,
            handler_pc,
            return_pc,
            error,
        } => format!(
            "{{\"kind\":\"handler_error\",\"command\":{},\"handler_pc\":{},\"return_pc\":{},\"error\":{}}}",
            command_json(command),
            handler_pc,
            return_pc,
            error_json(error)
        ),
        SoundChronologyPayload::NextPop { executed, next } => format!(
            "{{\"kind\":\"next_pop\",\"executed\":{},\"next\":{}}}",
            command_json(executed),
            next.as_ref()
                .map_or_else(|| "null".to_string(), active_json)
        ),
        SoundChronologyPayload::ContextMask2c { previous, value } => format!(
            "{{\"kind\":\"context_mask2c\",\"previous\":{},\"value\":{}}}",
            previous, value
        ),
        SoundChronologyPayload::Backend(request) => format!(
            "{{\"kind\":\"backend\",\"request\":{}}}",
            backend_json(request)
        ),
    }
}

fn original_time(sequence: usize) -> (Option<u32>, Option<u64>, Option<&'static str>) {
    let exact = |event, cycles| (Some(event), Some(cycles), Some("exact"));
    let window = |event, cycles| (Some(event), Some(cycles), Some("window_entry"));
    match sequence {
        0 => exact(6143, 1_692_182_443),
        1 => exact(6146, 1_692_182_803),
        2 => exact(6147, 1_692_182_991),
        4 => exact(6148, 1_692_183_282),
        6 => exact(6149, 1_692_183_640),
        7 => exact(6150, 1_692_183_965),
        9 => exact(6151, 1_692_187_897),
        11 => exact(6152, 1_692_188_164),
        12 => window(6166, 1_692_201_812),
        13 => exact(6169, 1_692_202_369),
        14 => exact(6171, 1_692_202_400),
        15 => exact(6174, 1_692_202_658),
        16 => exact(6176, 1_692_202_689),
        17 => exact(6179, 1_692_202_958),
        18 => exact(6181, 1_692_202_989),
        19 => exact(6196, 1_692_204_632),
        20 => exact(6198, 1_692_204_663),
        21 => exact(6201, 1_692_205_225),
        22..=25 => window(6202, 1_692_205_281),
        _ => (None, None, None),
    }
}

fn event_json(event: &sound_service::SoundChronologyEvent) -> String {
    let object = event.object.map_or_else(
        || "null".to_string(),
        |object| format!("\"logical:{}\"", object.index()),
    );
    let record = event.record.map_or_else(
        || "null".to_string(),
        |record| format!("\"voice:{}\"", record.index()),
    );
    let (original_event, original_cycles, relation) = original_time(event.sequence);
    format!(
        concat!(
            "{{\"schema\":\"hp2.task030c.sound-chronology/1\",\"sequence\":{},\"stage\":\"{}\",",
            "\"object\":{},\"record\":{},\"pc\":{},\"payload\":{},",
            "\"time\":{{\"component\":\"caller_stepped\",\"host_clock\":null,\"original_event\":{},",
            "\"original_cycles\":{},\"relation\":{}}},\"state\":{{\"before\":{},\"after\":{}}}}}"
        ),
        event.sequence,
        event.stage,
        object,
        record,
        optional(event.pc),
        payload_json(&event.payload),
        optional(original_event),
        optional(original_cycles),
        relation.map_or_else(|| "null".to_string(), |relation| format!("\"{relation}\"")),
        snapshot_json(&event.before),
        snapshot_json(&event.after)
    )
}

fn failure_event_json(event: &sound_service::SoundChronologyEvent) -> String {
    let object = event.object.map_or_else(
        || "null".to_string(),
        |object| format!("\"logical:{}\"", object.index()),
    );
    let record = event.record.map_or_else(
        || "null".to_string(),
        |record| format!("\"voice:{}\"", record.index()),
    );
    format!(
        concat!(
            "{{\"schema\":\"hp2.task031c.sound-failure/1\",\"sequence\":{},\"stage\":\"{}\",",
            "\"object\":{},\"record\":{},\"pc\":{},\"payload\":{},",
            "\"time\":{{\"component\":\"caller_stepped\",\"host_clock\":null,\"original_event\":null,",
            "\"original_cycles\":null,\"relation\":null}},\"state\":{{\"before\":{},\"after\":{}}}}}"
        ),
        event.sequence,
        event.stage,
        object,
        record,
        optional(event.pc),
        payload_json(&event.payload),
        snapshot_json(&event.before),
        snapshot_json(&event.after)
    )
}

fn zero_service_with_trace(kind: &str, trace: bool) -> SoundService {
    let mut driver = LogicalDriverConfig::fresh(1).unwrap();
    let mut waiting = LogicalCommand::zero();
    waiting.value_04 = Some(0x1234);
    if kind != "empty" {
        driver.queue.insert(waiting, 120).unwrap();
    }
    if kind == "full" {
        driver.queue = sound_request::LogicalCommandQueue::new(1).unwrap();
        driver.queue.insert(waiting, 120).unwrap();
    }
    let producer = SoundRequestProducer::new(driver).unwrap();
    let mut service = SoundService::new_with_logical(config(), producer).unwrap();
    if trace {
        service.enable_chronology();
    }
    service
}

fn zero_service(kind: &str) -> SoundService {
    zero_service_with_trace(kind, true)
}

#[test]
fn zero_delay_chronology_covers_empty_nonempty_and_full_queues() {
    for kind in ["empty", "nonempty", "full"] {
        let mut service = zero_service(kind);
        service.dispatch_next().unwrap();
        let events = service.chronology();
        assert_eq!(events.len(), 2, "{kind}");
        assert_eq!(events[0].stage, "handler");
        assert_eq!(events[1].stage, "next_pop");
        assert_eq!(events[0].after, events[1].before);
        let handler_queue = &events[0].after.logical.as_ref().unwrap().queue;
        let final_state = &events[1].after;
        let final_queue = &final_state.logical.as_ref().unwrap().queue;
        match kind {
            "empty" => {
                assert_eq!(handler_queue.active().len(), 1);
                assert!(final_queue.active().is_empty());
                assert_eq!(final_queue.free_len(), 4);
                assert_eq!(final_state.last_delay, 60);
                assert_eq!(final_state.current_logical.unwrap().command.opcode, 0);
            }
            "nonempty" => {
                assert_eq!(handler_queue.active().len(), 2);
                assert_eq!(handler_queue.active()[0].relative_delay, 60);
                assert_eq!(handler_queue.active()[1].relative_delay, 60);
                assert_eq!(final_queue.active().len(), 1);
                assert_eq!(final_queue.active()[0].command.value_04, Some(0x1234));
                assert_eq!(final_queue.active()[0].relative_delay, 60);
                assert_eq!(final_state.last_delay, 60);
            }
            "full" => {
                assert_eq!(handler_queue.active().len(), 1);
                assert_eq!(handler_queue.active()[0].command.value_04, Some(0x1234));
                assert!(final_queue.active().is_empty());
                assert_eq!(final_queue.free_len(), 1);
                assert_eq!(final_state.last_delay, 120);
                assert_eq!(
                    final_state.current_logical.unwrap().command.value_04,
                    Some(0x1234)
                );
                assert!(
                    service
                        .logical()
                        .unwrap()
                        .events()
                        .iter()
                        .any(|event| matches!(
                            event,
                            sound_request::SoundRequestEvent::CommandInserted {
                                inserted: false,
                                call_pc: 0x4DE64,
                                ..
                            }
                        ))
                );
            }
            _ => unreachable!(),
        }
    }
}

fn command10_failure(trace: bool, emit: bool) -> (SoundService, sound_service::SoundServiceError) {
    let bytes =
        hp2_test_data::wad_chunk("T1I0M001.WAD", hp2_potter_static_world::wad::TAG_SPSX).unwrap();
    let resources = SpsxSoundResources::parse(&bytes).unwrap();
    let table = resources.relocation_table(1).unwrap();
    let (mut service, bank) = original_service_with_trace(trace);
    let mut request = service
        .logical_request(Some(bank), SoundResourceId::new(262))
        .unwrap();
    request.flags = 1;
    request.selector = 3;
    service.execute_logical_request(&table, request).unwrap();
    service.dispatch_next().unwrap();
    service.dispatch_next().unwrap();
    service
        .insert_logical_command(
            LogicalCommand {
                opcode: 10,
                record: Some(bank),
                value_04: Some(0x4455_6677),
                value_08: None,
            },
            0,
            0x51670,
        )
        .unwrap();
    service.dispatch_next().unwrap();
    let current = service.current_logical();
    let queue = service.logical().unwrap().queue().clone();
    let event_start = service.chronology().len();
    let previous = service.chronology().last().map(|event| event.after.clone());
    let error = service.dispatch_next().unwrap_err();
    assert!(matches!(
        &error,
        sound_service::SoundServiceError::Frontier(
            sound_service::SoundFrontier::MissingLogicalPayload {
                offset: 8,
                pc: 0x4E5D4,
                ..
            }
        )
    ));
    assert_eq!(service.current_logical(), current);
    assert_eq!(service.logical().unwrap().queue(), &queue);
    assert_eq!(
        service.record(VoiceRecordId::new(0)).unwrap().balance_left,
        0x4455_6677
    );
    assert_eq!(
        service
            .logical()
            .unwrap()
            .record(bank)
            .unwrap()
            .balance_left,
        Some(0x4455_6677)
    );
    if trace {
        let events = &service.chronology()[event_start..];
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].stage, "handler_error");
        assert_eq!(Some(&events[0].before), previous.as_ref());
        assert_eq!(events[0].after.current_logical, current);
        assert_eq!(events[0].after.logical.as_ref().unwrap().queue, queue);
        assert!(matches!(
            &events[0].payload,
            SoundChronologyPayload::HandlerError { error: traced, .. } if traced == &error
        ));
        if emit {
            println!("HP2S031 {}", failure_event_json(&events[0]));
        }
    } else {
        assert!(service.chronology().is_empty());
    }
    (service, error)
}

fn command2_failure(trace: bool, emit: bool) -> (SoundService, sound_service::SoundServiceError) {
    let bytes =
        hp2_test_data::wad_chunk("T1I0M001.WAD", hp2_potter_static_world::wad::TAG_SPSX).unwrap();
    let resources = SpsxSoundResources::parse(&bytes).unwrap();
    let table = resources.relocation_table(1).unwrap();
    let (mut service, bank) = original_service_with_trace(trace);
    let mut request = service
        .logical_request(Some(bank), SoundResourceId::new(262))
        .unwrap();
    request.flags = 1;
    request.selector = 3;
    service.execute_logical_request(&table, request).unwrap();
    service.dispatch_next().unwrap();
    service
        .logical_mut()
        .unwrap()
        .record_mut(bank)
        .unwrap()
        .sample = None;
    let current = service.current_logical().unwrap();
    let queue = service.logical().unwrap().queue().clone();
    let event_start = service.chronology().len();
    let error = service.dispatch_next().unwrap_err();
    assert_eq!(
        error,
        sound_service::SoundServiceError::Stream(sound_stream::SoundStreamError::MissingSample {
            record: VoiceRecordId::new(0),
            channel: 0,
        })
    );
    let after_current = service.current_logical().unwrap();
    assert_eq!(after_current.command.opcode, 2);
    assert_eq!(after_current.command.record, current.command.record);
    assert_eq!(after_current.command.value_04, Some(0x80));
    assert_eq!(after_current.relative_delay, current.relative_delay);
    assert_eq!(service.logical().unwrap().queue(), &queue);
    let record = service.record(VoiceRecordId::new(0)).unwrap();
    assert_eq!(record.state, 2);
    assert_eq!(record.volume_select, 0x80);
    assert!(record.sample.is_none());
    assert_eq!(service.pool().active(), &[VoiceNodeId::new(21)]);
    assert_eq!(
        service
            .pool()
            .record(VoiceRecordId::new(0))
            .unwrap()
            .channels(),
        &[Some(VoiceNodeId::new(21))]
    );
    assert_eq!(service.logical().unwrap().record(bank).unwrap().state, 2);
    assert!(
        service
            .stream_operations()
            .iter()
            .any(|operation| matches!(operation, sound_stream::StreamOperation::Allocate(_)))
    );
    assert!(service.stream_operations().iter().any(|operation| matches!(
        operation,
        sound_stream::StreamOperation::RecordState { previous: 0, .. }
    )));
    assert!(service.stream_operations().iter().any(|operation| matches!(
        operation,
        sound_stream::StreamOperation::CommandValue { value: 0x80 }
    )));
    assert!(
        !service.stream_operations().iter().any(|operation| matches!(
            operation,
            sound_stream::StreamOperation::RateDivisor { .. }
        ))
    );
    if trace {
        let events = &service.chronology()[event_start..];
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].stage, "handler_error");
        assert_eq!(events[0].after, service.chronology_snapshot().unwrap());
        assert!(matches!(
            &events[0].payload,
            SoundChronologyPayload::HandlerError {
                command,
                handler_pc: 0x4E06C,
                error: traced,
                ..
            } if command.value_04 == Some(0x80) && traced == &error
        ));
        if emit {
            println!("HP2S031 {}", failure_event_json(&events[0]));
        }
    } else {
        assert!(service.chronology().is_empty());
    }
    (service, error)
}

#[test]
fn partial_command10_is_traced_without_next_pop_or_queue_loss() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let _ = command10_failure(true, true);
}

#[test]
fn partial_command2_is_traced_after_allocation_state_and_command_writes() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let _ = command2_failure(true, true);
}

#[test]
fn partial_failures_are_identical_with_tracing_off_and_on() {
    if hp2_test_data::disc().is_none() {
        return;
    }
    for run in [command2_failure, command10_failure] {
        let (traced, traced_error) = run(true, false);
        let (untraced, untraced_error) = run(false, false);
        assert_eq!(traced_error, untraced_error);
        assert_eq!(
            traced.chronology_snapshot().unwrap(),
            untraced.chronology_snapshot().unwrap()
        );
        assert_eq!(traced.events(), untraced.events());
        assert_eq!(
            traced.logical().unwrap().events(),
            untraced.logical().unwrap().events()
        );
        assert_eq!(traced.stream_operations(), untraced.stream_operations());
    }
}

// Reviewer: tracing metadata must not introduce validation ahead of original entry gates.
#[test]
fn chronology_preserves_context_and_stale_request_entry_gates() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes =
        hp2_test_data::wad_chunk("T1I0M001.WAD", hp2_potter_static_world::wad::TAG_SPSX).unwrap();
    let resources = SpsxSoundResources::parse(&bytes).unwrap();
    let table = resources.relocation_table(1).unwrap();
    for trace in [false, true] {
        let mut driver = LogicalDriverConfig::fresh(4).unwrap();
        driver.context_ready = false;
        let producer = SoundRequestProducer::new(driver).unwrap();
        let mut service = SoundService::new_with_logical(config(), producer).unwrap();
        if trace {
            service.enable_chronology();
        }
        let unknown = sound_request::LogicalRecordId::new(999);
        let request = service
            .logical_request(Some(unknown), SoundResourceId::new(262))
            .unwrap();
        assert_eq!(
            service.logical_status(&request, Some(&table)),
            Ok(0),
            "context status gate, trace={trace}"
        );
        assert_eq!(
            service.execute_logical_request(&table, request.clone()),
            Ok(sound_request::LogicalRequestOutcome::Unavailable {
                request_slot: 0,
                record: None,
                command_inserted: false
            }),
            "context start gate, trace={trace}"
        );
        service.reset().unwrap();
        if trace {
            service.enable_chronology();
        }
        for result in [
            service.logical_status(&request, Some(&table)).map(|_| ()),
            service
                .execute_logical_request(&table, request.clone())
                .map(|_| ()),
        ] {
            assert!(
                matches!(
                    result,
                    Err(sound_service::SoundServiceError::Request(
                        sound_request::SoundRequestError::StaleRequest {
                            request: 0,
                            current: 1
                        }
                    ))
                ),
                "stale gate, trace={trace}: {result:?}"
            );
        }
    }
}

#[test]
fn tracing_is_observational_for_the_resource_first_start_chain() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let traced = run_chain(true);
    let untraced = run_chain(false);
    assert!(untraced.chronology().is_empty());
    assert_eq!(
        traced.chronology_snapshot().unwrap(),
        untraced.chronology_snapshot().unwrap()
    );
    assert_eq!(traced.events(), untraced.events());
    assert_eq!(
        traced.logical().unwrap().events(),
        untraced.logical().unwrap().events()
    );
}

#[test]
fn zero_empty_nonempty_and_full_are_identical_with_tracing_off_and_on() {
    for kind in ["empty", "nonempty", "full"] {
        let mut traced = zero_service_with_trace(kind, true);
        let mut untraced = zero_service_with_trace(kind, false);
        traced.dispatch_next().unwrap();
        untraced.dispatch_next().unwrap();
        assert!(untraced.chronology().is_empty(), "{kind}");
        assert_eq!(
            traced.chronology_snapshot().unwrap(),
            untraced.chronology_snapshot().unwrap(),
            "{kind}"
        );
        assert_eq!(traced.events(), untraced.events(), "{kind}");
        assert_eq!(
            traced.logical().unwrap().events(),
            untraced.logical().unwrap().events(),
            "{kind}"
        );
    }
}

fn retry_service(trace: bool) -> (SoundService, sound_request::LogicalRecordId) {
    let bytes =
        hp2_test_data::wad_chunk("T1I0M001.WAD", hp2_potter_static_world::wad::TAG_SPSX).unwrap();
    let resources = SpsxSoundResources::parse(&bytes).unwrap();
    let table = resources.relocation_table(1).unwrap();
    let producer = SoundRequestProducer::fresh(4).unwrap();
    let mut cfg = config();
    cfg.nodes.clear();
    let mut service = SoundService::new_with_logical(cfg, producer).unwrap();
    let bank = service.construct_logical_group(1).unwrap().unwrap();
    if trace {
        service.enable_chronology();
    }
    let mut request = service
        .logical_request(Some(bank), SoundResourceId::new(262))
        .unwrap();
    request.flags = 1;
    request.selector = 3;
    service.execute_logical_request(&table, request).unwrap();
    service.dispatch_next().unwrap();
    (service, bank)
}

#[test]
fn retry_reinsertion_precedes_next_pop_and_is_tracing_pure() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut traced, bank) = retry_service(true);
    let (mut untraced, untraced_bank) = retry_service(false);
    assert_eq!(bank, untraced_bank);
    let event_start = traced.chronology().len();
    for service in [&mut traced, &mut untraced] {
        assert_eq!(
            service.dispatch_next().unwrap(),
            Some(SoundDispatchOutcome::Command2(SoundRequestOutcome::Retry {
                record: VoiceRecordId::new(0),
                retry: 1,
                delay: 60,
            }))
        );
        assert_eq!(service.current_logical().unwrap().command.opcode, 0);
        assert_eq!(service.last_delay(), 60);
        let queue = service.logical().unwrap().queue().active();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].command.opcode, 2);
        assert_eq!(queue[0].command.record, Some(bank));
        assert_eq!(queue[0].relative_delay, 0);
    }
    let events = &traced.chronology()[event_start..];
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].stage, "handler");
    assert_eq!(events[1].stage, "next_pop");
    let handler_queue = &events[0].after.logical.as_ref().unwrap().queue;
    assert_eq!(
        handler_queue
            .active()
            .iter()
            .map(|entry| (entry.command.opcode, entry.relative_delay))
            .collect::<Vec<_>>(),
        [(0, 60), (2, 0)]
    );
    assert_eq!(events[0].after, events[1].before);
    assert!(matches!(
        events[1].payload,
        SoundChronologyPayload::NextPop {
            next: Some(ActiveLogicalCommand {
                command: LogicalCommand { opcode: 0, .. },
                relative_delay: 60,
            }),
            ..
        }
    ));
    assert_eq!(
        traced.chronology_snapshot().unwrap(),
        untraced.chronology_snapshot().unwrap()
    );
    assert_eq!(traced.events(), untraced.events());
    assert_eq!(
        traced.logical().unwrap().events(),
        untraced.logical().unwrap().events()
    );
}

#[test]
fn ready_context_invalid_bank_is_identical_with_tracing_off_and_on() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes =
        hp2_test_data::wad_chunk("T1I0M001.WAD", hp2_potter_static_world::wad::TAG_SPSX).unwrap();
    let resources = SpsxSoundResources::parse(&bytes).unwrap();
    let table = resources.relocation_table(1).unwrap();
    let unknown = sound_request::LogicalRecordId::new(999);
    let mut outcomes = Vec::new();
    for trace in [false, true] {
        let (mut service, _) = original_service_with_trace(trace);
        let request = service
            .logical_request(Some(unknown), SoundResourceId::new(262))
            .unwrap();
        let status = service.logical_status(&request, Some(&table));
        let start = service.execute_logical_request(&table, request);
        assert!(matches!(
            &status,
            Err(sound_service::SoundServiceError::Request(
                sound_request::SoundRequestError::UnknownRecord(record)
            )) if *record == unknown
        ));
        assert!(matches!(
            &start,
            Err(sound_service::SoundServiceError::Request(
                sound_request::SoundRequestError::UnknownRecord(record)
            )) if *record == unknown
        ));
        outcomes.push((
            service.chronology_snapshot().unwrap(),
            service.events().to_vec(),
            service.logical().unwrap().events().to_vec(),
            status,
            start,
        ));
    }
    assert_eq!(outcomes[0], outcomes[1]);
}

const SCALE_DRIVER: u32 = 0x000A_709C;

fn scale_input(numerator: u32, divisor: u32) -> sound_service::SoundScaleInput {
    sound_service::SoundScaleInput {
        attached_driver: SCALE_DRIVER,
        driver_index: 0,
        numerator,
        divisor,
    }
}

fn scale_event_json(case: &str, event: &sound_service::SoundChronologyEvent) -> String {
    let object = event.object.map_or_else(
        || "null".to_string(),
        |object| format!("\"logical:{}\"", object.index()),
    );
    let record = event.record.map_or_else(
        || "null".to_string(),
        |record| format!("\"voice:{}\"", record.index()),
    );
    format!(
        concat!(
            "{{\"schema\":\"hp2.task032c.sound-scale/1\",\"case\":\"{}\",\"sequence\":{},",
            "\"stage\":\"{}\",\"object\":{},\"record\":{},\"pc\":{},\"payload\":{},",
            "\"time\":{{\"component\":\"caller_stepped\",\"host_clock\":null,\"original_event\":null,",
            "\"original_cycles\":null,\"relation\":null}},\"state\":{{\"before\":{},\"after\":{}}}}}"
        ),
        case,
        event.sequence,
        event.stage,
        object,
        record,
        optional(event.pc),
        payload_json(&event.payload),
        snapshot_json(&event.before),
        snapshot_json(&event.after)
    )
}

fn run_scale_success(trace: bool, emit: bool) -> SoundService {
    let (mut service, bank) = original_service_with_trace(trace);
    let outcome = service
        .execute_scale_wrapper(scale_input(127, 128), &[SCALE_DRIVER])
        .unwrap();
    assert!(matches!(
        outcome,
        sound_service::SoundScaleOutcome::Applied { scale: 127, ref records }
            if records.len() == 1
                && records[0].record == bank
                && records[0].command_inserted == Some(true)
    ));
    let final_state = service.chronology_snapshot().unwrap();
    assert_eq!(final_state.driver.volume_scale, 127);
    let logical = final_state.logical.as_ref().unwrap();
    assert_eq!(logical.pending_opcode, 9);
    assert_eq!(logical.pending_record, Some(bank));
    assert_eq!(logical.pending_value_04, Some(0x80));
    assert_eq!(logical.queue.active().len(), 1);
    assert_eq!(logical.queue.active()[0].command.opcode, 9);
    assert_eq!(logical.queue.active()[0].command.record, Some(bank));
    assert_eq!(logical.queue.active()[0].relative_delay, 0);
    if trace {
        let events = service.chronology();
        assert_eq!(
            events.iter().map(|event| event.stage).collect::<Vec<_>>(),
            ["scale", "producer", "queue"]
        );
        assert_eq!(events[0].pc, Some(0x52254));
        assert_eq!(events[0].after, events[1].before);
        assert_eq!(events[1].after, events[2].before);
        assert_eq!(events[2].pc, Some(0x4D418));
        assert!(matches!(
            events[2].payload,
            SoundChronologyPayload::QueueInsert {
                inserted: true,
                call_pc: 0x52298,
                ..
            }
        ));
        if emit {
            for event in events {
                println!("HP2S032 {}", scale_event_json("success", event));
            }
        }
    } else {
        assert!(service.chronology().is_empty());
    }
    service
}

#[test]
fn scale_success_is_source_ordered_and_tracing_pure() {
    let traced = run_scale_success(true, true);
    let untraced = run_scale_success(false, false);
    assert_eq!(
        traced.chronology_snapshot().unwrap(),
        untraced.chronology_snapshot().unwrap()
    );
    assert_eq!(traced.events(), untraced.events());
    assert_eq!(
        traced.logical().unwrap().events(),
        untraced.logical().unwrap().events()
    );
}

fn run_scale_failure(trace: bool, emit: bool) -> (SoundService, sound_service::SoundServiceError) {
    let (mut service, bank) = original_service_with_trace(trace);
    service
        .logical_mut()
        .unwrap()
        .record_mut(bank)
        .unwrap()
        .volume_select = None;
    let error = service
        .execute_scale_wrapper(scale_input(127, 128), &[SCALE_DRIVER])
        .unwrap_err();
    assert_eq!(
        error,
        sound_service::SoundServiceError::Request(
            sound_request::SoundRequestError::MissingRecordField {
                record: bank,
                offset: 0x3B,
                pc: 0x5228C,
            }
        )
    );
    let final_state = service.chronology_snapshot().unwrap();
    assert_eq!(final_state.driver.volume_scale, 127);
    let logical = final_state.logical.as_ref().unwrap();
    assert_eq!(logical.pending_opcode, 9);
    assert_eq!(logical.pending_record, Some(bank));
    assert_eq!(logical.pending_value_04, Some(0x33));
    assert!(logical.queue.active().is_empty());
    if trace {
        let events = service.chronology();
        assert_eq!(
            events.iter().map(|event| event.stage).collect::<Vec<_>>(),
            ["scale", "producer", "scale_error"]
        );
        assert_eq!(events[0].after, events[1].before);
        assert_eq!(events[1].after, events[2].before);
        assert_eq!(events[2].before, events[2].after);
        assert_eq!(events[2].pc, Some(0x5228C));
        assert!(matches!(
            &events[2].payload,
            SoundChronologyPayload::ScaleError { error: traced } if traced == &error
        ));
        if emit {
            for event in events {
                println!("HP2S032 {}", scale_event_json("missing_volume", event));
            }
        }
    } else {
        assert!(service.chronology().is_empty());
    }
    (service, error)
}

#[test]
fn scale_missing_volume_failure_prefix_is_traced_and_tracing_pure() {
    let (traced, traced_error) = run_scale_failure(true, true);
    let (untraced, untraced_error) = run_scale_failure(false, false);
    assert_eq!(traced_error, untraced_error);
    assert_eq!(
        traced.chronology_snapshot().unwrap(),
        untraced.chronology_snapshot().unwrap()
    );
    assert_eq!(traced.events(), untraced.events());
    assert_eq!(
        traced.logical().unwrap().events(),
        untraced.logical().unwrap().events()
    );
}

#[test]
fn scale_null_and_divide_by_zero_are_identical_with_tracing_off_and_on() {
    let mut null_runs = Vec::new();
    let mut divide_runs = Vec::new();
    for trace in [false, true] {
        let (mut null, _) = original_service_with_trace(trace);
        assert_eq!(
            null.execute_scale_wrapper(scale_input(127, 128), &[0]),
            Ok(sound_service::SoundScaleOutcome::Suppressed)
        );
        assert!(null.chronology().is_empty());
        null_runs.push((
            null.chronology_snapshot().unwrap(),
            null.events().to_vec(),
            null.logical().unwrap().events().to_vec(),
        ));

        let (mut divide, _) = original_service_with_trace(trace);
        assert_eq!(
            divide.execute_scale_wrapper(scale_input(127, 0), &[]),
            Err(sound_service::SoundServiceError::ScaleDivideByZero)
        );
        assert!(divide.chronology().is_empty());
        divide_runs.push((
            divide.chronology_snapshot().unwrap(),
            divide.events().to_vec(),
            divide.logical().unwrap().events().to_vec(),
        ));
    }
    assert_eq!(null_runs[0], null_runs[1]);
    assert_eq!(divide_runs[0], divide_runs[1]);
}

fn table_handle_json(handle: Option<sound_service::SoundDriverHandle>) -> String {
    handle.map_or_else(
        || "null".to_string(),
        |handle| {
            format!(
                "{{\"epoch\":{},\"slot\":{},\"address\":{}}}",
                handle.epoch(),
                handle.slot(),
                handle.address()
            )
        },
    )
}

fn table_snapshot_json(snapshot: &sound_service::SoundDriverTableSnapshot) -> String {
    let drivers = snapshot
        .drivers
        .iter()
        .map(|slot| {
            format!(
                concat!(
                    "{{\"address\":{},\"command_address\":{},\"record_address\":{},",
                    "\"mode\":{},\"record_count\":{},\"volume_scale\":{},\"minimum_delay\":{},",
                    "\"producer_available\":{},\"attached\":{}}}"
                ),
                slot.address,
                optional(slot.command_address),
                optional(slot.record_address),
                optional(slot.mode),
                optional(slot.record_count),
                optional(slot.volume_scale),
                optional(slot.minimum_delay),
                slot.producer_available,
                slot.attached,
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let six = snapshot
        .six_pointers
        .iter()
        .map(|slot| {
            let cleared = slot.cleared_bytes.map_or_else(
                || "null".to_string(),
                |bytes| {
                    let hex = bytes
                        .iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<Vec<_>>()
                        .join("");
                    format!("\"{hex}\"")
                },
            );
            format!(
                "{{\"address\":{},\"cleared_bytes\":{}}}",
                slot.address, cleared
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"epoch\":{},\"incomplete\":{},\"drivers\":[{}],\"six_pointers\":[{}],\"attached\":{}}}",
        snapshot.epoch,
        snapshot.incomplete,
        drivers,
        six,
        table_handle_json(snapshot.attached)
    )
}

fn table_event_json(case: &str, event: &sound_service::SoundDriverTableEvent) -> String {
    let error = event.error.as_ref().map_or_else(
        || "null".to_string(),
        |error| format!("{{\"error\":{}}}", error_json(error)),
    );
    format!(
        concat!(
            "{{\"schema\":\"hp2.task033c.sound-table/1\",\"case\":\"{}\",\"sequence\":{},",
            "\"stage\":\"{}\",\"pc\":{},\"error\":{},",
            "\"time\":{{\"component\":\"caller_stepped\",\"host_clock\":null,\"original_event\":null,",
            "\"original_cycles\":null,\"relation\":null}},\"state\":{{\"before\":{},\"after\":{}}}}}"
        ),
        case,
        event.sequence,
        event.stage,
        event.pc,
        error,
        table_snapshot_json(&event.before),
        table_snapshot_json(&event.after)
    )
}

fn table_input() -> sound_service::SoundDriverTableInput {
    sound_service::SoundDriverTableInput {
        context_ready: true,
        clocks: [
            sound_init::ClockInit {
                clock: 0x100,
                increment: 60,
            },
            sound_init::ClockInit {
                clock: 0x200,
                increment: 61,
            },
            sound_init::ClockInit {
                clock: 0x300,
                increment: 62,
            },
        ],
        previous_callbacks: [
            Some(sound_init::CallbackNodeId::new(10)),
            Some(sound_init::CallbackNodeId::new(11)),
            Some(sound_init::CallbackNodeId::new(12)),
        ],
        mode1_callbacks: [0x400, 0x500],
    }
}

type TableChronologyRun = (
    sound_service::SoundDriverTable,
    Vec<sound_init::DriverAllocationRequest>,
    Vec<(u32, usize)>,
    Option<sound_service::SoundServiceError>,
);

fn run_table_chronology(trace: bool, emit: bool, fail_clear: Option<usize>) -> TableChronologyRun {
    let case = if fail_clear.is_some() {
        "partial_clear"
    } else {
        "success"
    };
    let mut table = sound_service::SoundDriverTable::new();
    if trace {
        table.enable_trace();
    }
    if emit {
        println!(
            concat!(
                "HP2S033I {{\"schema\":\"hp2.task033c.sound-input/1\",\"case\":\"{}\",",
                "\"input\":{{\"context_ready\":true,\"clocks\":[[256,60],[512,61],[768,62]],",
                "\"previous_callbacks\":[10,11,12],\"mode1_callbacks\":[1024,1280],",
                "\"allocator\":\"sequential_1000\",\"clear_failure\":{}}}}}"
            ),
            case,
            fail_clear.map_or_else(|| "null".to_string(), |value| value.to_string())
        );
    }
    let mut requests = Vec::new();
    let mut clears = Vec::new();
    let result = table.initialize(
        table_input(),
        &mut |request| {
            requests.push(request);
            requests.len() as u32 * 0x1000
        },
        &mut |address, bytes| {
            clears.push((address, bytes));
            if fail_clear == Some(clears.len()) {
                Err(sound_init::SoundInitError::Malformed(
                    "controlled six-pointer clear failure",
                ))
            } else {
                Ok(())
            }
        },
    );
    let error = result.err();
    if emit {
        for event in table.events() {
            println!("HP2S033T {}", table_event_json(case, event));
        }
    }
    (table, requests, clears, error)
}

#[test]
fn driver_table_chronology_is_complete_and_tracing_pure_for_success_and_failure() {
    let success = run_table_chronology(true, true, None);
    let untraced = run_table_chronology(false, false, None);
    assert_eq!(success.0.snapshot(), untraced.0.snapshot());
    assert_eq!(success.1, untraced.1);
    assert_eq!(success.2, untraced.2);
    assert_eq!(success.3, None);
    assert!(untraced.0.events().is_empty());
    assert_eq!(success.0.events().len(), 21);
    let expected_pcs = [
        vec![0x52414, 0x52430, 0x52444],
        (0..6).flat_map(|_| [0x52374, 0x52380]).collect(),
        vec![0x523A8, 0x523B4, 0x523C4, 0x523D0, 0x523DC, 0x523E4],
    ]
    .concat();
    assert_eq!(
        success
            .0
            .events()
            .iter()
            .map(|event| event.pc)
            .collect::<Vec<_>>(),
        expected_pcs
    );
    for (index, event) in success.0.events().iter().enumerate() {
        assert_eq!(event.sequence, index);
        if let Some(previous) = index.checked_sub(1) {
            assert_eq!(success.0.events()[previous].after, event.before);
        }
    }

    let failure = run_table_chronology(true, true, Some(5));
    let failure_untraced = run_table_chronology(false, false, Some(5));
    assert_eq!(failure.0.snapshot(), failure_untraced.0.snapshot());
    assert_eq!(failure.1, failure_untraced.1);
    assert_eq!(failure.2, failure_untraced.2);
    assert_eq!(failure.3, failure_untraced.3);
    assert!(failure_untraced.0.events().is_empty());
    assert_eq!(failure.0.events().len(), 9);
    assert_eq!(failure.0.events().last().unwrap().error, failure.3);
    assert_eq!(
        failure.0.events().last().unwrap().after,
        failure.0.snapshot()
    );

    let mut reinit = success.0;
    let old = reinit.handle(0).unwrap().unwrap();
    let mut allocations = 0x1_0000u32;
    reinit
        .initialize(
            table_input(),
            &mut |_| {
                let result = allocations;
                allocations += 0x1000;
                result
            },
            &mut |_, _| Ok(()),
        )
        .unwrap();
    assert_eq!(reinit.events().len(), 42);
    assert_eq!(reinit.events()[21].stage, "reinit");
    assert_eq!(reinit.events()[21].before.epoch, 1);
    assert_eq!(reinit.events()[21].after.epoch, 2);
    assert!(matches!(
        reinit.construction(old),
        Err(sound_service::SoundServiceError::StaleDriver {
            current_epoch: 2,
            ..
        })
    ));
}
