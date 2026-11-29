//! Focused source and failure-prefix tests for the allocator-owned driver constructor.

use hp2_potter_actors::sound_init::{
    CallbackNodeId, ClockInit, DriverCallback, DriverConstruction, DriverConstructionEvent,
    DriverConstructionPrefix, DriverInitArgs, DriverNullConstruction, DriverNullReason,
    DriverPrefixStage, DriverRecordLink, DriverStoreTarget, OwnedDriverConstruction,
    OwnedDriverConstructionError, OwnedDriverInputs, SoundAllocatorState, SoundInitAllocator,
    SoundRollbackOutcome,
};

fn args(mode: u32, count: u32, mode1_callback: u32) -> DriverInitArgs {
    DriverInitArgs {
        mode,
        record_count: count,
        context_ready: true,
        clock: ClockInit {
            clock: 0x1234,
            increment: 60,
        },
        previous_callback: Some(CallbackNodeId::new(7)),
        mode1_callback,
    }
}

fn input(args: DriverInitArgs) -> OwnedDriverInputs {
    OwnedDriverInputs {
        args,
        context_address: 0xC000,
    }
}

fn allocator(min: u32, max: u32, cursor: u32) -> SoundInitAllocator {
    SoundInitAllocator::new(SoundAllocatorState { min, max, cursor })
}

fn expect_null(outcome: OwnedDriverConstruction) -> DriverNullConstruction {
    let OwnedDriverConstruction::Null(null) = outcome else {
        panic!("expected original null");
    };
    null
}

fn restored(
    checkpoint: &DriverConstructionPrefix,
    old_cursor: u32,
    new_cursor: u32,
) -> SoundRollbackOutcome {
    SoundRollbackOutcome::Restored {
        checkpoint: checkpoint.checkpoint,
        old_cursor,
        new_cursor,
    }
}

#[test]
fn raw_anchors_and_success_store_order_preserve_typed_records() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let game = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x50864, 0x0C004207),
        (0x50868, 0xAFB00010),
        (0x50888, 0x12200069),
        (0x508AC, 0x1040004B),
        (0x508E4, 0x1080003D),
        (0x50924, 0xA200003A),
        (0x50928, 0xA216003E),
        (0x50944, 0x0C0134A0),
        (0x50948, 0xAE020020),
        (0x4D284, 0xAC850004),
        (0x4D288, 0xAC820000),
        (0x4D2A4, 0xACA40000),
        (0x509D4, 0x14400005),
        (0x509D8, 0x3C020005),
        (0x509EC, 0x2442FDE8),
        (0x509F0, 0xAE22000C),
        (0x50A04, 0xA7801760),
        (0x50A08, 0xAF80176C),
        (0x50A18, 0x0C013506),
        (0x50A2C, 0x02201021),
    ] {
        let offset = pc - 0xF800;
        let actual = u32::from_le_bytes(game[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected, "raw source word {pc:#x}");
    }

    let mut owner = allocator(0, u32::MAX, 0x1000);
    let mut events = Vec::new();
    let outcome = DriverConstruction::allocate_owned_observed(
        input(args(0, 1, 0)),
        &mut owner,
        &mut |event| events.push(event),
    )
    .unwrap();
    let OwnedDriverConstruction::Complete(allocation) = outcome else {
        panic!("expected complete allocation");
    };
    assert_eq!(allocation.construction.records().len(), 1);
    let record = allocation.construction.records()[0];
    assert_eq!((record.word_10, record.word_14, record.word_18), (0, 0, 0));
    assert_eq!(record.next, Some(DriverRecordLink::Null));
    assert_eq!(record.previous, Some(DriverRecordLink::FreeListSentinel));
    assert!(allocation.construction.pool().pending_zero());
    assert_eq!(allocation.construction.pool().high_water(), 1);
    assert_eq!(allocation.construction.pool().active_len(), 0);
    assert_eq!(
        allocation.construction.callback().callback,
        DriverCallback::CommandDispatch
    );

    let stores: Vec<(u32, u8)> = events
        .iter()
        .filter_map(|event| match event {
            DriverConstructionEvent::Store { pc, width, .. } => Some((*pc, *width)),
            _ => None,
        })
        .collect();
    let expected_pcs = [
        0x508EC, 0x508F0, 0x508F4, 0x508F8, 0x50924, 0x50928, 0x5092C, 0x50930, 0x50934, 0x50938,
        0x5093C, 0x50940, 0x50948, 0x4D284, 0x4D288, 0x4D2A4, 0x50968, 0x50974, 0x50980, 0x5098C,
        0x50990, 0x50994, 0x509A0, 0x509A8, 0x509F0, 0x50A04, 0x50A08,
    ];
    assert_eq!(stores.len(), expected_pcs.len());
    for ((pc, width), expected_pc) in stores.iter().zip(expected_pcs) {
        assert_eq!(*pc, expected_pc);
        let expected_width = if *pc == 0x50A04 {
            2
        } else if *pc == 0x50924 || *pc == 0x50928 {
            1
        } else {
            4
        };
        assert_eq!(*width, expected_width, "store width at {pc:#x}");
    }
    let pitch = stores.iter().position(|(pc, _)| *pc == 0x50948).unwrap();
    let first_list_store = stores.iter().position(|(pc, _)| *pc == 0x4D284).unwrap();
    assert!(
        pitch < first_list_store,
        "50948 is the JAL 50944 delay slot and must precede callee stores"
    );
    assert!(events.iter().any(|event| matches!(
        event,
        DriverConstructionEvent::Store {
            target: DriverStoreTarget::Driver { offset: 0x08 },
            value: 0xC000,
            ..
        }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        DriverConstructionEvent::QueueOffer {
            pc: 0x50A18,
            delay: 60
        }
    )));
    assert!(!events.iter().any(|event| matches!(
        event,
        DriverConstructionEvent::Store {
            pc: 0x4D418 | 0x50A18,
            ..
        }
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        DriverConstructionEvent::Store {
            pc: 0x50A08,
            target: DriverStoreTarget::PendingCommand { offset: 12 },
            width: 4,
            ..
        }
    )));
    eprintln!(
        "HP2S034_OWNED raw_anchors=20 success_stores={}",
        stores.len()
    );
}

#[test]
fn absent_context_takes_checkpoint_without_allocation_or_rollback() {
    let mut owner = allocator(0, u32::MAX, 0x1000);
    let mut events = Vec::new();
    let mut absent = args(0, 2, 0);
    absent.context_ready = false;
    let result = DriverConstruction::allocate_owned_observed(
        OwnedDriverInputs {
            args: absent,
            context_address: 0,
        },
        &mut owner,
        &mut |event| events.push(event),
    )
    .unwrap();
    let null = expect_null(result);
    assert_eq!(null.reason, DriverNullReason::ContextAbsent);
    assert_eq!(null.rollback, None);
    assert_eq!(null.prefix.stage, DriverPrefixStage::CheckpointOnly);
    assert!(null.prefix.pool.is_none());
    assert_eq!(owner.state().cursor, 0x1000);
    assert_eq!(events.len(), 1);

    let mut owner = allocator(0, u32::MAX, 0x1000);
    let result = DriverConstruction::allocate_owned(
        OwnedDriverInputs {
            args: args(0, 2, 0),
            context_address: 0,
        },
        &mut owner,
    );
    assert!(matches!(result, Err(OwnedDriverConstructionError::Init(_))));
    assert_eq!(owner.state().cursor, 0x1000);
}

#[test]
fn natural_first_zero_returns_without_rollback() {
    let mut owner = allocator(0, u32::MAX, 0);
    let null =
        expect_null(DriverConstruction::allocate_owned(input(args(0, 2, 0)), &mut owner).unwrap());
    assert_eq!(null.reason, DriverNullReason::Allocation(0x5087C));
    assert_eq!(null.rollback, None);
    assert_eq!(null.prefix.stage, DriverPrefixStage::CheckpointOnly);
    assert!(null.prefix.pool.is_none());
    assert!(null.prefix.driver.word_14.is_none());
    assert_eq!(owner.state().cursor, 0x64);
}

#[test]
fn natural_second_zero_restores_checkpoint_and_keeps_only_driver_prefix() {
    let mut owner = allocator(0, u32::MAX, 0xFFFF_FF9C);
    let null =
        expect_null(DriverConstruction::allocate_owned(input(args(0, 2, 0)), &mut owner).unwrap());
    assert_eq!(null.reason, DriverNullReason::Allocation(0x508A4));
    assert_eq!(null.prefix.driver_address, 0xFFFF_FF9C);
    assert_eq!(null.prefix.command_address, 0);
    assert_eq!(null.prefix.stage, DriverPrefixStage::DriverAllocated);
    assert!(null.prefix.pool.is_none());
    assert_eq!(
        null.rollback,
        Some(restored(&null.prefix, 0xE0, 0xFFFF_FF9C))
    );
    assert_eq!(owner.state().cursor, 0xFFFF_FF9C);
}

#[test]
fn natural_third_zero_keeps_command_pool_without_records_or_zero_offer() {
    let mut owner = allocator(0, u32::MAX, 0xFFFF_FEBC);
    let mut events = Vec::new();
    let null = expect_null(
        DriverConstruction::allocate_owned_observed(
            input(args(0, 2, 0)),
            &mut owner,
            &mut |event| {
                events.push(event);
            },
        )
        .unwrap(),
    );
    assert_eq!(null.reason, DriverNullReason::Allocation(0x508D8));
    assert_eq!(null.prefix.stage, DriverPrefixStage::CommandPoolInitialized);
    let pool = null.prefix.pool.as_ref().unwrap();
    assert_eq!(pool.capacity(), 8);
    assert_eq!(pool.free_len(), 8);
    assert_eq!(pool.active_len(), 0);
    assert_eq!(pool.high_water(), 0);
    assert!(!pool.pending_zero());
    assert!(null.prefix.records.is_empty());
    assert!(null.prefix.driver.word_14.is_none());
    assert_eq!(
        null.rollback,
        Some(restored(&null.prefix, 0x98, 0xFFFF_FEBC))
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, DriverConstructionEvent::QueueOffer { .. }))
    );
}

#[test]
fn mode1_zero_preserves_full_prefix_and_ignored_bounds_also_returns_null() {
    let mut owner = allocator(0, 0x1000, 0x1000);
    let null =
        expect_null(DriverConstruction::allocate_owned(input(args(1, 2, 0)), &mut owner).unwrap());
    assert_eq!(null.reason, DriverNullReason::Mode1Callback);
    assert_eq!(null.prefix.stage, DriverPrefixStage::RecordsInitialized);
    assert_eq!(null.prefix.records.len(), 2);
    assert_eq!(null.prefix.record_order.len(), 2);
    assert!(null.prefix.driver.callback_0c.is_none());
    assert_eq!(null.prefix.driver.context_08, Some(0xC000));
    assert_eq!(null.prefix.driver.minimum_delay_58, Some(60));
    assert_eq!(null.prefix.driver.deadline_54, Some(0x1234));
    let first = &null.prefix.records[0];
    let second = &null.prefix.records[1];
    assert_eq!(
        (first.word_10, first.word_14, first.word_18),
        (Some(0), Some(0), Some(0))
    );
    assert_eq!(first.next, Some(DriverRecordLink::Null));
    assert!(matches!(
        first.previous,
        Some(DriverRecordLink::Record(record)) if record.index() == 1
    ));
    assert!(matches!(
        second.next,
        Some(DriverRecordLink::Record(record)) if record.index() == 0
    ));
    assert_eq!(second.previous, Some(DriverRecordLink::FreeListSentinel));
    assert_eq!(null.rollback, Some(restored(&null.prefix, 0x11DC, 0x1000)));
    let pool = null.prefix.pool.as_ref().unwrap();
    assert_eq!(pool.high_water(), 0);
    assert!(!pool.pending_zero());

    let mut owner = allocator(0, 0, 0x1000);
    let null =
        expect_null(DriverConstruction::allocate_owned(input(args(1, 1, 0)), &mut owner).unwrap());
    assert_eq!(
        null.rollback,
        Some(SoundRollbackOutcome::IgnoredOutOfBounds {
            checkpoint: null.prefix.checkpoint,
            old_cursor: 0x1120,
            new_cursor: 0x1120,
        })
    );
    assert_eq!(owner.state().cursor, 0x1120);
}

#[test]
fn mode1_high_bit_success_and_tracing_purity_preserve_callback_and_records() {
    for returned in [1, 0x8000_0000, u32::MAX] {
        let mut silent_owner = allocator(0, u32::MAX, 0x1000);
        let mut observed_owner = allocator(0, u32::MAX, 0x1000);
        let silent =
            DriverConstruction::allocate_owned(input(args(1, 2, returned)), &mut silent_owner)
                .unwrap();
        let mut events = Vec::new();
        let observed = DriverConstruction::allocate_owned_observed(
            input(args(1, 2, returned)),
            &mut observed_owner,
            &mut |event| events.push(event),
        )
        .unwrap();
        assert_eq!(silent, observed);
        assert_eq!(silent_owner.state(), observed_owner.state());
        let OwnedDriverConstruction::Complete(allocation) = observed else {
            panic!("expected success");
        };
        assert_eq!(
            allocation.construction.callback().callback,
            DriverCallback::Mode1(0x4FDE8)
        );
        assert!(allocation.construction.pool().pending_zero());
        assert!(events.iter().any(|event| matches!(
            event,
            DriverConstructionEvent::Store {
                pc: 0x509F0,
                value: 0x4FDE8,
                ..
            }
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            DriverConstructionEvent::Mode1Gate { return_value, .. } if *return_value == returned
        )));
    }
    eprintln!("HP2S034_OWNED mode1_success_cases=3");
}

#[test]
fn representation_failure_is_pending_with_prefix_not_normal_null() {
    let mut owner = allocator(0, u32::MAX, 0x1000);
    let mut events = Vec::new();
    let result = DriverConstruction::allocate_owned_observed(
        input(args(0, u32::MAX, 0)),
        &mut owner,
        &mut |event| events.push(event),
    );
    let Err(OwnedDriverConstructionError::RollbackRequired { pc, prefix }) = result else {
        panic!("expected pending representation failure");
    };
    assert_eq!(pc, 0x508B8);
    assert_eq!(prefix.stage, DriverPrefixStage::CommandAllocated);
    assert_eq!(prefix.driver_address, 0x1000);
    assert_eq!(prefix.command_address, 0x1064);
    assert!(prefix.pool.is_none());
    assert!(prefix.records.is_empty());
    assert_eq!(
        owner.state().cursor,
        0x1000u32
            .wrapping_add(0x64)
            .wrapping_add(112u32.wrapping_mul(u32::MAX))
    );
    assert!(!events.iter().any(|event| matches!(
        event,
        DriverConstructionEvent::Allocator(
            hp2_potter_actors::sound_init::SoundAllocatorEvent::RollbackOutcome { .. }
        )
    )));
}

#[test]
fn unaligned_driver_or_command_is_pending_before_command_pool_access() {
    let mut owner = allocator(0, u32::MAX, 1);
    let mut events = Vec::new();
    let result = DriverConstruction::allocate_owned_observed(
        input(args(0, 2, 0)),
        &mut owner,
        &mut |event| events.push(event),
    );
    let Err(OwnedDriverConstructionError::RollbackRequired { pc, prefix }) = result else {
        panic!("expected unaligned driver pending");
    };
    assert_eq!(pc, 0x4D338);
    assert_eq!(prefix.stage, DriverPrefixStage::CommandAllocated);
    assert_eq!(prefix.driver_address, 1);
    assert_eq!(prefix.command_address, 0x65);
    assert_eq!(prefix.record_address, 0);
    assert!(prefix.pool.is_none());
    assert!(prefix.records.is_empty());
    let allocations = events
        .iter()
        .filter(|event| {
            matches!(
                event,
                DriverConstructionEvent::Allocator(
                    hp2_potter_actors::sound_init::SoundAllocatorEvent::Allocation { .. }
                )
            )
        })
        .count();
    assert_eq!(allocations, 2);
    assert!(events.iter().all(|event| !matches!(
        event,
        DriverConstructionEvent::CommandPoolInitialized { .. }
            | DriverConstructionEvent::Complete { .. }
    )));
}

#[test]
fn unaligned_context_keeps_records_and_context_store_before_pending_load() {
    let mut owner = allocator(0, u32::MAX, 0x1000);
    let mut events = Vec::new();
    let result = DriverConstruction::allocate_owned_observed(
        OwnedDriverInputs {
            args: args(0, 2, 0),
            context_address: 0xC001,
        },
        &mut owner,
        &mut |event| events.push(event),
    );
    let Err(OwnedDriverConstructionError::RollbackRequired { pc, prefix }) = result else {
        panic!("expected unaligned context pending");
    };
    assert_eq!(pc, 0x50970);
    assert_eq!(prefix.stage, DriverPrefixStage::RecordLoopCompleted);
    assert_eq!(prefix.records.len(), 2);
    assert_eq!(prefix.driver.context_08, Some(0xC001));
    assert!(prefix.driver.minimum_delay_58.is_none());
    assert!(prefix.driver.callback_0c.is_none());
    assert_eq!(owner.state().cursor, 0x11DC);
    assert!(events.iter().any(|event| matches!(
        event,
        DriverConstructionEvent::Store {
            pc: 0x50968,
            value: 0xC001,
            ..
        }
    )));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, DriverConstructionEvent::Store { pc: 0x50974, .. }))
    );
}
