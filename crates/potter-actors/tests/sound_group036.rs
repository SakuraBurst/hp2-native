//! Focused source-order store tests for task-036 logical sound group construction.

use hp2_potter_actors::sound_request::{
    LOGICAL_RATE_DIVISOR, LogicalDriverConfig, LogicalGroupLayout, LogicalGroupStore,
    LogicalRecordId, SoundRequestError, SoundRequestEvent, SoundRequestProducer,
};
use hp2_potter_actors::sound_stream::SampleDataId;

const DRIVER: u32 = 0x8001_0000;
const RECORDS: u32 = 0x8002_0000;

fn layout() -> LogicalGroupLayout {
    LogicalGroupLayout {
        driver_address: DRIVER,
        record_array_address: RECORDS,
    }
}

fn address(layout: LogicalGroupLayout, index: u32) -> u32 {
    layout
        .record_array_address
        .wrapping_add(index.wrapping_mul(0x4C))
}

fn store(pc: u32, address: u32, width: u8, value: u32) -> LogicalGroupStore {
    LogicalGroupStore {
        pc,
        address,
        width,
        value,
    }
}

fn record_stores(
    layout: LogicalGroupLayout,
    record: u32,
    logical_slot: u32,
    count: u32,
    bank: u32,
) -> Vec<LogicalGroupStore> {
    let base = address(layout, record);
    [
        (0x0005_0E10, 0x38, 2, logical_slot),
        (0x0005_0E1C, 0x3E, 1, 1),
        (0x0005_0E24, 0x24, 4, LOGICAL_RATE_DIVISOR),
        (0x0005_0E2C, 0x3B, 1, 0x80),
        (0x0005_0E34, 0x40, 2, 1),
        (0x0005_0E3C, 0x20, 4, 0x1000),
        (0x0005_0E44, 0x08, 4, layout.driver_address),
        (0x0005_0E48, 0x0C, 4, address(layout, bank)),
        (0x0005_0E4C, 0x3D, 1, count as u8 as u32),
        (0x0005_0E50, 0x1C, 4, 0),
        (0x0005_0E54, 0x30, 4, 0x7F),
        (0x0005_0E58, 0x34, 4, 0x7F),
        (0x0005_0E5C, 0x3A, 1, 0),
        (0x0005_0E60, 0x28, 4, 0x80),
        (0x0005_0E68, 0x2C, 4, 0x80),
    ]
    .into_iter()
    .map(|(pc, offset, width, value)| store(pc, base.wrapping_add(offset), width, value))
    .collect()
}

fn expected_first(layout: LogicalGroupLayout, count: u32) -> Vec<LogicalGroupStore> {
    let mut stores = vec![
        store(
            0x0004_D2C0,
            address(layout, 0).wrapping_add(4),
            4,
            layout.driver_address.wrapping_add(0x10),
        ),
        store(
            0x0004_D2DC,
            layout.driver_address.wrapping_add(0x10),
            4,
            address(layout, 0),
        ),
        store(
            0x0004_D284,
            address(layout, 1).wrapping_add(4),
            4,
            layout.driver_address.wrapping_add(0x18),
        ),
        store(0x0004_D288, address(layout, 1), 4, 0),
        store(
            0x0004_D2A4,
            layout.driver_address.wrapping_add(0x18),
            4,
            address(layout, 1),
        ),
    ];
    stores.extend(record_stores(layout, 1, 0, count, 1));
    stores
}

fn expected_second(layout: LogicalGroupLayout, count: u32) -> Vec<LogicalGroupStore> {
    let mut stores = vec![
        store(0x0004_D2DC, layout.driver_address.wrapping_add(0x10), 4, 0),
        store(
            0x0004_D284,
            address(layout, 0).wrapping_add(4),
            4,
            layout.driver_address.wrapping_add(0x18),
        ),
        store(0x0004_D288, address(layout, 0), 4, address(layout, 1)),
        store(
            0x0004_D29C,
            address(layout, 1).wrapping_add(4),
            4,
            address(layout, 0),
        ),
        store(
            0x0004_D2A4,
            layout.driver_address.wrapping_add(0x18),
            4,
            address(layout, 0),
        ),
    ];
    stores.extend(record_stores(layout, 0, 1, count, 1));
    stores
}

fn construct_observed(
    producer: &mut SoundRequestProducer,
    count: u32,
    layout: LogicalGroupLayout,
) -> Result<(Option<LogicalRecordId>, Vec<LogicalGroupStore>), SoundRequestError> {
    let mut stores = Vec::new();
    let result = producer.construct_group_observed(count, layout, |store| stores.push(store))?;
    Ok((result, stores))
}

#[test]
fn one_and_two_record_groups_emit_every_list_and_record_store_in_source_order() {
    let mut one = SoundRequestProducer::fresh(2).unwrap();
    let (bank, one_stores) = construct_observed(&mut one, 1, layout()).unwrap();
    assert_eq!(bank, Some(LogicalRecordId::new(1)));
    assert_eq!(one_stores, expected_first(layout(), 1));
    assert_eq!(one.free(), &[LogicalRecordId::new(0)]);
    assert_eq!(one.allocated_head(), Some(LogicalRecordId::new(1)));
    let first = one.record(LogicalRecordId::new(1)).unwrap();
    assert_eq!(first.previous, None);
    assert_eq!(first.next, None);
    assert_eq!(one.record(LogicalRecordId::new(0)).unwrap().previous, None);

    let mut two = SoundRequestProducer::fresh(2).unwrap();
    let (bank, mut two_stores) = construct_observed(&mut two, 2, layout()).unwrap();
    assert_eq!(bank, Some(LogicalRecordId::new(1)));
    let mut expected = expected_first(layout(), 2);
    expected.extend(expected_second(layout(), 2));
    assert_eq!(two_stores, expected);
    assert!(two.free().is_empty());
    assert_eq!(two.allocated_head(), Some(LogicalRecordId::new(0)));
    let second = two.record(LogicalRecordId::new(0)).unwrap();
    assert_eq!(second.previous, None);
    assert_eq!(second.next, Some(LogicalRecordId::new(1)));
    assert_eq!(
        two.record(LogicalRecordId::new(1)).unwrap().previous,
        Some(LogicalRecordId::new(0))
    );
    assert_eq!(two.events().len(), 2);
    two_stores.clear();
}

#[test]
fn silent_and_observed_apis_share_native_state_and_event_counts() {
    let mut silent = SoundRequestProducer::fresh(2).unwrap();
    let mut observed = SoundRequestProducer::fresh(2).unwrap();
    assert_eq!(
        silent.construct_group(2).unwrap(),
        Some(LogicalRecordId::new(1))
    );
    let (bank, stores) = construct_observed(&mut observed, 2, layout()).unwrap();
    assert_eq!(bank, Some(LogicalRecordId::new(1)));
    assert_eq!(stores.len(), 40);
    assert_eq!(silent, observed);
}

#[test]
fn null_context_zero_count_and_empty_free_list_do_not_initialize_records() {
    let mut config = LogicalDriverConfig::fresh(2).unwrap();
    config.context_ready = false;
    let mut null_context = SoundRequestProducer::new(config).unwrap();
    let before = null_context.clone();
    let (result, stores) = construct_observed(&mut null_context, 2, layout()).unwrap();
    assert_eq!(result, None);
    assert!(stores.is_empty());
    assert_eq!(null_context, before);

    let mut zero = SoundRequestProducer::fresh(2).unwrap();
    let before = zero.clone();
    let (result, stores) = construct_observed(&mut zero, 0, layout()).unwrap();
    assert_eq!(result, Some(LogicalRecordId::new(1)));
    assert!(stores.is_empty());
    assert_eq!(zero, before);

    let mut empty = SoundRequestProducer::fresh(1).unwrap();
    assert_eq!(
        empty.construct_group(1).unwrap(),
        Some(LogicalRecordId::new(0))
    );
    let before = empty.clone();
    let (result, stores) = construct_observed(&mut empty, 1, layout()).unwrap();
    assert_eq!(result, None);
    assert!(stores.is_empty());
    assert_eq!(empty, before);
}

#[test]
fn exhaustion_preserves_the_complete_partial_group_and_store_prefix() {
    let mut producer = SoundRequestProducer::fresh(2).unwrap();
    let (result, stores) = construct_observed(&mut producer, 3, layout()).unwrap();
    assert_eq!(result, None);
    let mut expected = expected_first(layout(), 3);
    expected.extend(expected_second(layout(), 3));
    assert_eq!(stores, expected);
    assert!(producer.free().is_empty());
    assert_eq!(producer.allocated_head(), Some(LogicalRecordId::new(0)));
    assert_eq!(producer.events().len(), 2);
    let bank = producer.record(LogicalRecordId::new(1)).unwrap();
    assert_eq!(bank.logical_slot, 0);
    assert_eq!(bank.capacity, 3);
    assert_eq!(bank.owner, Some(LogicalRecordId::new(1)));
    let last = producer.record(LogicalRecordId::new(0)).unwrap();
    assert_eq!(last.logical_slot, 1);
    assert_eq!(last.capacity, 3);
    assert_eq!(last.owner, Some(LogicalRecordId::new(1)));
    assert_eq!(last.retry, None);
    assert_eq!(last.stream_flag, None);
    assert_eq!(last.sample, None);
    assert!(!last.sample_known);
    assert_eq!(last.stream_slot_18, None);
    assert!(!last.stream_slot_known);
}

#[test]
fn residual_mode1_sample_and_retry_fields_survive_group_construction() {
    let mut producer = SoundRequestProducer::fresh(1).unwrap();
    let id = LogicalRecordId::new(0);
    {
        let record = producer.record_mut(id).unwrap();
        record.stream_slot_known = true;
        record.sample = Some(SampleDataId::new(7));
        record.sample_known = true;
        record.retry = Some(9);
        record.stream_flag = Some(1);
        record.stream_offset_48 = Some(0x1234_5678);
    }
    let (result, stores) = construct_observed(&mut producer, 1, layout()).unwrap();
    assert_eq!(result, Some(id));
    assert_eq!(stores.len(), 19);
    let record = producer.record(id).unwrap();
    assert_eq!(record.stream_slot_18, None);
    assert!(record.stream_slot_known);
    assert_eq!(record.sample, Some(SampleDataId::new(7)));
    assert!(record.sample_known);
    assert_eq!(record.retry, Some(9));
    assert_eq!(record.stream_flag, Some(1));
    assert_eq!(record.stream_offset_48, Some(0x1234_5678));
}

#[test]
fn capped_wrapper_differs_from_uncapped_core_only_above_32() {
    let mut capped = SoundRequestProducer::fresh(32).unwrap();
    assert_eq!(
        capped.construct_group_capped(33).unwrap(),
        Some(LogicalRecordId::new(31))
    );
    assert_eq!(capped.events().len(), 32);
    assert!(capped.free().is_empty());

    let mut core = SoundRequestProducer::fresh(32).unwrap();
    assert_eq!(core.construct_group(33).unwrap(), None);
    assert_eq!(core.events().len(), 32);
    assert!(core.free().is_empty());
}

#[test]
fn fresh_32_group_one_constructs_record_31_and_leaves_record_30_free() {
    let mut producer = SoundRequestProducer::fresh(32).unwrap();
    let mut stores = Vec::new();
    let bank = producer
        .construct_group_capped_observed(1, layout(), |store| stores.push(store))
        .unwrap()
        .unwrap();
    assert_eq!(bank, LogicalRecordId::new(31));
    assert_eq!(producer.free().first(), Some(&LogicalRecordId::new(30)));
    assert_eq!(
        producer.record_guest_address(layout(), bank).unwrap(),
        RECORDS + 31 * 0x4C
    );
    assert_eq!(stores.len(), 20);
    assert_eq!(stores.last().unwrap().pc, 0x0005_0E68);
    assert_eq!(producer.record(bank).unwrap().logical_slot, 0);
}

#[test]
fn invalid_layout_and_unknown_record_are_rejected_without_mutation() {
    let invalid = [
        LogicalGroupLayout {
            driver_address: 0,
            record_array_address: RECORDS,
        },
        LogicalGroupLayout {
            driver_address: DRIVER,
            record_array_address: 0,
        },
        LogicalGroupLayout {
            driver_address: DRIVER + 1,
            record_array_address: RECORDS,
        },
        LogicalGroupLayout {
            driver_address: DRIVER,
            record_array_address: RECORDS + 2,
        },
    ];
    for layout in invalid {
        let mut producer = SoundRequestProducer::fresh(2).unwrap();
        let before = producer.clone();
        let mut stores = Vec::new();
        assert!(matches!(
            producer.construct_group_observed(1, layout, |store| stores.push(store)),
            Err(SoundRequestError::InvalidGroupLayout(_))
        ));
        assert!(stores.is_empty());
        assert_eq!(producer, before);
    }

    let producer = SoundRequestProducer::fresh(1).unwrap();
    assert_eq!(
        producer.record_guest_address(layout(), LogicalRecordId::new(1)),
        Err(SoundRequestError::UnknownRecord(LogicalRecordId::new(1)))
    );
}

#[test]
fn guest_diagnostic_addresses_wrap_without_changing_native_identity() {
    let wrapping = LogicalGroupLayout {
        driver_address: 0xFFFF_FFF0,
        record_array_address: 0xFFFF_FFF0,
    };
    let mut producer = SoundRequestProducer::fresh(2).unwrap();
    let (result, stores) = construct_observed(&mut producer, 1, wrapping).unwrap();
    assert_eq!(result, Some(LogicalRecordId::new(1)));
    assert_eq!(
        producer
            .record_guest_address(wrapping, result.unwrap())
            .unwrap(),
        0x3C
    );
    assert_eq!(stores, expected_first(wrapping, 1));
    assert_eq!(stores[0].address, 0xFFFF_FFF4);
    assert_eq!(stores[0].value, 0);
    assert_eq!(stores[2].value, 8);
}

#[test]
fn corrupt_second_free_head_retains_the_first_record_completed_prefix() {
    let mut producer = SoundRequestProducer::fresh(2).unwrap();
    producer.record_mut(LogicalRecordId::new(0)).unwrap().next = Some(LogicalRecordId::new(1));
    let mut stores = Vec::new();
    assert_eq!(
        producer.construct_group_observed(2, layout(), |store| stores.push(store)),
        Err(SoundRequestError::InvalidList(
            "free head does not describe the driver list"
        ))
    );
    assert_eq!(stores, expected_first(layout(), 2));
    assert_eq!(producer.events().len(), 1);
    assert_eq!(producer.free(), &[LogicalRecordId::new(0)]);
    assert_eq!(producer.allocated_head(), Some(LogicalRecordId::new(1)));
    assert_eq!(
        producer.record(LogicalRecordId::new(1)).unwrap().capacity,
        2
    );
    assert_eq!(
        producer.record(LogicalRecordId::new(0)).unwrap().capacity,
        0
    );
}

#[test]
fn group_events_retain_original_values() {
    let mut producer = SoundRequestProducer::fresh(2).unwrap();
    let (_, _) = construct_observed(&mut producer, 2, layout()).unwrap();
    assert_eq!(
        producer.events(),
        &[
            SoundRequestEvent::GroupRecordInitialized {
                record: LogicalRecordId::new(1),
                bank: LogicalRecordId::new(1),
                logical_slot: 0,
                capacity: 2,
            },
            SoundRequestEvent::GroupRecordInitialized {
                record: LogicalRecordId::new(0),
                bank: LogicalRecordId::new(1),
                logical_slot: 1,
                capacity: 2,
            },
        ]
    );
}
