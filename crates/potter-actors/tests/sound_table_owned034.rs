//! Focused owned sound-table epochs, clear prefixes and constructor integration tests.

use hp2_potter_actors::sound_init::{
    CallbackNodeId, ClockInit, DriverCallback, DriverConstructionEvent, DriverPrefixStage,
    OwnedDriverConstructionError, SoundAllocatorEvent, SoundAllocatorState, SoundInitAllocator,
    SoundInitError, SoundRollbackOutcome,
};
use hp2_potter_actors::sound_service::{
    OwnedSoundDriverTableInput, SoundDriverTable, SoundDriverTableInput,
    SoundDriverTableObservation, SoundRecordConfig, SoundResourceId, SoundScaleInput, SoundService,
    SoundServiceConfig, SoundServiceError,
};
use hp2_potter_actors::sound_state::OwnerState;
use hp2_potter_actors::sound_stream::{StreamContext, StreamDriver};

fn input() -> OwnedSoundDriverTableInput {
    OwnedSoundDriverTableInput {
        table: SoundDriverTableInput {
            context_ready: true,
            clocks: [
                ClockInit {
                    clock: 0x100,
                    increment: 60,
                },
                ClockInit {
                    clock: 0x200,
                    increment: 61,
                },
                ClockInit {
                    clock: 0x300,
                    increment: 62,
                },
            ],
            previous_callbacks: [
                Some(CallbackNodeId::new(10)),
                Some(CallbackNodeId::new(11)),
                Some(CallbackNodeId::new(12)),
            ],
            mode1_callbacks: [1, 1],
        },
        context_address: 0xC000,
    }
}

fn allocator(min: u32, max: u32, cursor: u32) -> SoundInitAllocator {
    SoundInitAllocator::new(SoundAllocatorState { min, max, cursor })
}

fn initialize(
    table: &mut SoundDriverTable,
    owner: &mut SoundInitAllocator,
    input: OwnedSoundDriverTableInput,
) -> Vec<SoundDriverTableObservation> {
    let mut events = Vec::new();
    table
        .initialize_owned_observed(input, owner, &mut |_, _| Ok(()), &mut |event| {
            events.push(event);
        })
        .unwrap();
    events
}

fn initialized() -> SoundDriverTable {
    let mut table = SoundDriverTable::new();
    let mut owner = allocator(0, u32::MAX, 0x1000);
    initialize(&mut table, &mut owner, input());
    table
}

#[test]
fn raw_table_and_pending_command_offsets_match() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let game = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x4D338, 0xAE400004),
        (0x50A08, 0xAF80176C),
        (0x5236C, 0x0C0041FB),
        (0x52374, 0xAE020000),
        (0x52380, 0x0C0195EF),
        (0x523B4, 0xAF8210DC),
        (0x523D0, 0xAF8210E0),
        (0x523E4, 0xAF8210E4),
        (0x52430, 0x0C0195EF),
        (0x52444, 0x0C0195EF),
    ] {
        let offset = pc - 0xF800;
        let actual = u32::from_le_bytes(game[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected, "raw table word {pc:#x}");
    }
    eprintln!("HP2S034_TABLE raw_anchors=10");
}

#[test]
fn one_epoch_has_real_stage_counts_and_reinit_rejects_stale_handle() {
    let mut table = SoundDriverTable::new();
    table.enable_trace();
    let mut owner = allocator(0, u32::MAX, 0x1000);
    let observations = initialize(&mut table, &mut owner, input());
    let snapshot = table.snapshot();
    assert!(!snapshot.incomplete);
    assert_eq!(snapshot.epoch, 1);
    assert_eq!(table.guest_words(), [0x1060, 0x6EC4, 0x86A8]);
    assert_eq!(
        snapshot.drivers.map(|slot| (
            slot.command_address,
            slot.record_address,
            slot.record_count,
            slot.minimum_delay,
        )),
        [
            (Some(0x10C4), Some(0x48C4), Some(128), Some(60)),
            (Some(0x6F28), Some(0x7D28), Some(32), Some(61)),
            (Some(0x870C), Some(0x8E0C), Some(16), Some(62)),
        ]
    );
    assert!(
        snapshot
            .six_pointers
            .iter()
            .all(|slot| slot.cleared_bytes == Some([0; 16]))
    );
    assert_eq!(table.events().len(), 21);
    assert_eq!(
        observations.len(),
        table.events().len()
            + observations
                .iter()
                .filter(|event| !matches!(event, SoundDriverTableObservation::Table(_)))
                .count()
    );
    let six_allocations = observations
        .iter()
        .filter(|event| {
            matches!(
                event,
                SoundDriverTableObservation::AllocatorSix(SoundAllocatorEvent::Allocation { .. })
            )
        })
        .count();
    assert_eq!(six_allocations, 6);
    let driver_allocations = observations
        .iter()
        .filter(|event| {
            matches!(
                event,
                SoundDriverTableObservation::Driver {
                    event: DriverConstructionEvent::Allocator(
                        SoundAllocatorEvent::Allocation { .. }
                    ),
                    ..
                }
            )
        })
        .count();
    assert_eq!(driver_allocations, 9);
    let table_events = observations
        .iter()
        .filter(|event| matches!(event, SoundDriverTableObservation::Table(_)))
        .count();
    assert_eq!(table_events, 21);
    let allocation = observations
        .iter()
        .position(|event| matches!(event, SoundDriverTableObservation::AllocatorSix(_)))
        .unwrap();
    let store = observations
        .iter()
        .position(|event| {
            matches!(
                event,
                SoundDriverTableObservation::Table(event) if event.stage == "six_pointer_store"
            )
        })
        .unwrap();
    let clear = observations
        .iter()
        .position(|event| {
            matches!(
                event,
                SoundDriverTableObservation::Table(event) if event.stage == "six_pointer_clear"
            )
        })
        .unwrap();
    assert!(allocation < store && store < clear);
    assert!(!observations.iter().any(|event| matches!(
        event,
        SoundDriverTableObservation::Driver {
            event: DriverConstructionEvent::Store { pc: 0x4D418, .. },
            ..
        }
    )));

    let stale = table.handle(0).unwrap().unwrap();
    let old_address = stale.address();
    initialize(&mut table, &mut owner, input());
    let current = table.handle(0).unwrap().unwrap();
    assert_ne!(old_address, current.address());
    assert!(matches!(
        table.construction(stale),
        Err(SoundServiceError::StaleDriver { .. })
    ));
    eprintln!(
        "HP2S034_TABLE epoch_stages=21 six_allocations=6 driver_allocations=9 reinit_epochs=2"
    );
}

#[test]
fn every_clear_failure_preserves_exact_prefix_and_denies_handles() {
    for failure in 1..=8usize {
        for trace in [false, true] {
            let mut table = initialized();
            if trace {
                table.enable_trace();
            }
            let old_six = table.snapshot().six_pointers;
            let old_drivers = table.guest_words();
            let mut owner = allocator(0, u32::MAX, 0x2000);
            let mut clears = 0;
            let error = table
                .initialize_owned(input(), &mut owner, &mut |_, _| {
                    clears += 1;
                    if clears == failure {
                        Err(SoundInitError::Malformed("controlled clear failure"))
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err();
            assert_eq!(
                error,
                SoundServiceError::Init(SoundInitError::Malformed("controlled clear failure"))
            );
            let snapshot = table.snapshot();
            assert!(snapshot.incomplete);
            assert!(matches!(
                table.handle(0),
                Err(SoundServiceError::DriverTableInitializationIncomplete)
            ));
            match failure {
                1 => {
                    assert_eq!(table.guest_words(), old_drivers);
                    assert_eq!(snapshot.six_pointers, old_six);
                }
                2 => {
                    assert_eq!(table.guest_words(), [0; 3]);
                    assert_eq!(snapshot.six_pointers, old_six);
                }
                _ => {
                    let completed = failure - 3;
                    assert_eq!(table.guest_words(), [0; 3]);
                    for (index, slot) in snapshot.six_pointers.iter().enumerate() {
                        if index < completed {
                            assert_eq!(slot.cleared_bytes, Some([0; 16]));
                        } else if index == completed {
                            assert_ne!(slot.address, 0);
                            assert_eq!(slot.cleared_bytes, None);
                        } else {
                            assert_eq!(slot.address, 0);
                            assert_eq!(slot.cleared_bytes, None);
                        }
                    }
                }
            }
            if trace {
                let last = table.events().last().unwrap();
                assert_eq!(last.after, snapshot);
                assert_eq!(last.before, last.after, "failed clear mutated table state");
            }
        }
    }
    eprintln!("HP2S034_TABLE clear_failure_cases=16");
}

#[test]
fn wrapping_second_and_third_null_still_complete_all_three_stores() {
    let mut second = SoundDriverTable::new();
    let mut owner = allocator(0, u32::MAX, 0xFFFF_FF3C);
    initialize(&mut second, &mut owner, input());
    let snapshot = second.snapshot();
    assert!(!snapshot.incomplete);
    assert_eq!(snapshot.drivers[0].address, 0);
    let failure = snapshot.failures[0].as_ref().unwrap();
    assert_eq!(failure.prefix.driver_address, 0xFFFF_FF9C);
    assert_eq!(failure.prefix.command_address, 0);
    assert!(matches!(
        failure.rollback,
        Some(SoundRollbackOutcome::Restored { .. })
    ));

    let mut third = SoundDriverTable::new();
    let mut owner = allocator(0, u32::MAX, 0xFFFF_C73C);
    initialize(&mut third, &mut owner, input());
    let snapshot = third.snapshot();
    assert!(!snapshot.incomplete);
    let failure = snapshot.failures[0].as_ref().unwrap();
    assert_eq!(failure.prefix.command_address, 0xFFFF_C800);
    assert_eq!(failure.prefix.record_address, 0);
    assert_eq!(failure.prefix.pool.as_ref().unwrap().capacity(), 512);
    assert!(matches!(
        failure.rollback,
        Some(SoundRollbackOutcome::Restored { .. })
    ));
    eprintln!("HP2S034_TABLE wrapping_null_cases=2");
}

#[test]
fn mode1_zero_high_bit_ignored_rollback_and_absent_context_are_not_fake_exhaustion() {
    let mut table = SoundDriverTable::new();
    let mut owner = allocator(0, u32::MAX, 0x1000);
    let mut altered = input();
    altered.table.mode1_callbacks = [0, 0x8000_0000];
    initialize(&mut table, &mut owner, altered);
    let snapshot = table.snapshot();
    assert!(!snapshot.incomplete);
    let failure = snapshot.failures[1].as_ref().unwrap();
    assert_eq!(failure.prefix.records.len(), 32);
    assert!(matches!(
        failure.rollback,
        Some(SoundRollbackOutcome::Restored { .. })
    ));
    let slot2 = table
        .construction(table.handle(2).unwrap().unwrap())
        .unwrap();
    assert_eq!(slot2.callback().callback, DriverCallback::Mode1(0x4FDE8));

    let mut ignored = SoundDriverTable::new();
    let mut owner = allocator(0, 0, 0x1000);
    let mut altered = input();
    altered.table.mode1_callbacks = [0, 1];
    initialize(&mut ignored, &mut owner, altered);
    let failure = ignored.snapshot().failures[1].clone().unwrap();
    assert!(matches!(
        failure.rollback,
        Some(SoundRollbackOutcome::IgnoredOutOfBounds { .. })
    ));
    assert!(!ignored.snapshot().incomplete);

    let mut absent = SoundDriverTable::new();
    let mut owner = allocator(0, u32::MAX, 0x1000);
    let mut altered = input();
    altered.table.context_ready = false;
    altered.context_address = 0;
    let observations = initialize(&mut absent, &mut owner, altered);
    assert_eq!(absent.guest_words(), [0; 3]);
    assert!(!absent.snapshot().incomplete);
    for slot in 0..3 {
        assert_eq!(absent.handle(slot).unwrap(), None);
        let failure = absent.snapshot().failures[slot].clone().unwrap();
        assert_eq!(failure.prefix.stage, DriverPrefixStage::CheckpointOnly);
        assert_eq!(failure.rollback, None);
    }
    let allocations = observations
        .iter()
        .filter(|event| {
            matches!(
                event,
                SoundDriverTableObservation::Driver {
                    event: DriverConstructionEvent::Allocator(
                        SoundAllocatorEvent::Allocation { .. }
                    ),
                    ..
                }
            )
        })
        .count();
    assert_eq!(allocations, 0);
}

#[test]
fn pending_constructor_stops_before_driver_store_and_keeps_error_prefix() {
    let mut table = SoundDriverTable::new();
    table.enable_trace();
    let mut owner = allocator(0, u32::MAX, 1);
    let error = table
        .initialize_owned(input(), &mut owner, &mut |_, _| Ok(()))
        .unwrap_err();
    let SoundServiceError::OwnedDriver(OwnedDriverConstructionError::RollbackRequired {
        pc,
        prefix,
    }) = error
    else {
        panic!("expected owned pending error");
    };
    assert_eq!(pc, 0x4D338);
    assert_eq!(prefix.stage, DriverPrefixStage::CommandAllocated);
    assert!(table.snapshot().incomplete);
    assert_eq!(table.guest_words(), [0; 3]);
    assert!(
        table
            .events()
            .iter()
            .all(|event| event.stage != "driver_store")
    );
    assert!(matches!(
        table.handle(0),
        Err(SoundServiceError::DriverTableInitializationIncomplete)
    ));
}

fn service_config() -> SoundServiceConfig {
    SoundServiceConfig {
        driver: StreamDriver {
            mode_4c: 0,
            minimum_delay: 60,
            volume_scale: 0x80,
        },
        context: StreamContext {
            mask_2c: 0,
            stream_ready_80: 1,
            flags_90: 0,
            mode_a4: 2,
            balance_control_bc: 0,
            volume_scale_c0: 0x1000,
        },
        context_queue_34: 0,
        context_event_7c: 0,
        records: vec![SoundRecordConfig {
            command_byte: 0x55,
            channel_count: 1,
            owner_voice: Some(0),
        }],
        constructed_records: Vec::new(),
        initial_samples: Vec::new(),
        nodes: Vec::new(),
        owner: OwnerState {
            slot: 0,
            handle: 1,
            voice_mask: 0,
        },
        logical_current: None,
    }
}

#[test]
fn owned_scale_rejects_foreign_slot_identity() {
    let table = initialized();
    let attached = table.handle(0).unwrap().unwrap();
    let foreign = table.handle(1).unwrap().unwrap();
    let (mut service, attached) = (
        SoundService::new_with_driver_table(service_config(), table, attached).unwrap(),
        attached,
    );
    let before = service.clone();
    assert_eq!(
        service.execute_owned_scale_wrapper(
            SoundScaleInput {
                attached_driver: foreign.address(),
                driver_index: 1,
                numerator: 127,
                divisor: 128,
            },
            attached,
        ),
        Err(SoundServiceError::ScaleDriverMismatch {
            selected: foreign.address(),
            attached: attached.address(),
        })
    );
    assert_eq!(service, before);
    assert_eq!(SoundResourceId::new(1).value(), 1);
}

#[test]
fn owned_trace_off_and_on_have_identical_epoch_and_observation_order() {
    let mut silent = SoundDriverTable::new();
    let mut traced = SoundDriverTable::new();
    traced.enable_trace();
    let mut silent_owner = allocator(0, u32::MAX, 0x1000);
    let mut traced_owner = allocator(0, u32::MAX, 0x1000);
    let silent_observations = initialize(&mut silent, &mut silent_owner, input());
    let traced_observations = initialize(&mut traced, &mut traced_owner, input());
    assert_eq!(silent.snapshot(), traced.snapshot());
    assert_eq!(silent_owner.state(), traced_owner.state());
    assert_eq!(silent_observations, traced_observations);
    assert!(silent.events().is_empty());
    assert_eq!(traced.events().len(), 21);
    eprintln!("HP2S034_TABLE trace_purity_stages=21");
}
