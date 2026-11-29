#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use hp2_potter_actors::actor_bootstrap::ObjectId;
use hp2_potter_actors::effect_nodes::Store;
use hp2_potter_actors::interaction_state::InteractionState;
use hp2_potter_actors::level_state::{INITIAL_GLOBAL_WORDS, InitialMemory};
use hp2_potter_actors::progress_history::{
    ActualEvent, ActualSite, ByteRead, CURRENT_BEGIN, CurrentAccessWidth, CurrentWrite,
    HistoryBinding, HistoryError, MemoryEventKind, PendingHistory, RESET_RANGES, RESET_STORE_PC,
};

const EPOCH: u64 = 71;

fn binding(generation: u64) -> HistoryBinding {
    HistoryBinding {
        epoch: EPOCH,
        actor: ObjectId(145),
        record_offset: 0xB96A0,
        generation,
    }
}

fn observe_reset(pending: &mut PendingHistory) {
    observe_reset_with(pending, |address| address as u8 ^ 0xA5);
}

fn observe_reset_with(pending: &mut PendingHistory, before: impl Fn(u32) -> u8) {
    for range in RESET_RANGES {
        for address in range.begin..range.end {
            pending
                .observe_completed_reset(range.call_pc, address, before(address))
                .unwrap();
        }
    }
}

fn installed() -> PendingHistory {
    let mut pending = PendingHistory::new(EPOCH);
    observe_reset(&mut pending);
    pending
}

fn memory() -> InitialMemory {
    InitialMemory::new(
        [0xA5A5_A5A5; INITIAL_GLOBAL_WORDS],
        [0x5A5A_5A5A; INITIAL_GLOBAL_WORDS],
    )
}

#[test]
fn pending_reset_has_no_actor_and_moves_exact_events_without_replay() {
    let mut pending = PendingHistory::new(EPOCH);
    assert_eq!(pending.epoch(), EPOCH);
    assert!(pending.actual_events().is_empty());
    observe_reset(&mut pending);
    assert_eq!(pending.actual_events().len(), 1383);
    for range in RESET_RANGES {
        for address in [range.begin, range.end - 1] {
            let event = pending
                .actual_events()
                .iter()
                .find_map(|event| match event {
                    ActualEvent::Memory(memory)
                        if memory.kind == MemoryEventKind::Reset && memory.address == address =>
                    {
                        Some(memory)
                    }
                    _ => None,
                })
                .unwrap();
            assert_eq!(event.epoch, EPOCH);
            assert_eq!(event.binding, None);
            assert_eq!(event.script_pc, None);
            assert_eq!(event.script_word, None);
            assert_eq!(event.native_pc, RESET_STORE_PC);
            assert_eq!(event.reset_call_pc, Some(range.call_pc));
            assert_eq!(event.width, 1);
            assert_eq!(event.before[0], Some(address as u8 ^ 0xA5));
            assert_eq!(event.after[0], 0);
        }
    }
    let observed = pending.actual_events().to_vec();
    let mut history = pending.into_history(&[binding(1)]).unwrap();
    assert_eq!(history.actual_events(), observed);
    assert_eq!(history.actual_binding(ObjectId(145)), Some(binding(1)));

    let mut memory = memory();
    let count = history.actual_events().len();
    assert_eq!(
        history.apply_actual_reset(EPOCH, &mut memory),
        Err(HistoryError::ResetAlreadyApplied { epoch: EPOCH })
    );
    assert_eq!(history.actual_events().len(), count);
    assert_eq!(memory.read_current_u8(RESET_RANGES[0].begin), Ok(0xA5));
}

#[test]
fn duplicate_out_of_order_partial_empty_and_wrong_epoch_are_rejected() {
    let mut duplicate = PendingHistory::new(EPOCH);
    let first = RESET_RANGES[0];
    duplicate
        .observe_completed_reset(first.call_pc, first.begin, 0x44)
        .unwrap();
    let count = duplicate.actual_events().len();
    assert!(matches!(
        duplicate.observe_completed_reset(first.call_pc, first.begin, 0x44),
        Err(HistoryError::ResetObservation { .. })
    ));
    assert!(matches!(
        duplicate.observe_completed_reset(RESET_RANGES[1].call_pc, first.begin + 1, 0),
        Err(HistoryError::ResetObservation { .. })
    ));
    assert!(matches!(
        duplicate.observe_completed_reset(first.call_pc, RESET_RANGES[1].begin, 0),
        Err(HistoryError::ResetObservation { .. })
    ));
    assert_eq!(duplicate.actual_events().len(), count);
    assert!(matches!(
        duplicate.into_history(&[binding(1)]),
        Err(HistoryError::IncompleteReset {
            epoch: EPOCH,
            observed_ranges: 0,
            expected_ranges: 3,
        })
    ));

    assert_eq!(
        installed().into_history(&[]).err(),
        Some(HistoryError::EmptyBindings)
    );
    assert_eq!(
        installed()
            .into_history(&[HistoryBinding {
                epoch: EPOCH + 1,
                ..binding(1)
            }])
            .err(),
        Some(HistoryError::Epoch {
            expected: EPOCH,
            actual: EPOCH + 1,
        })
    );
    assert_eq!(
        installed().into_history(&[binding(0)]).err(),
        Some(HistoryError::InvalidGeneration {
            actor: ObjectId(145),
            generation: 0,
        })
    );
}

#[test]
fn loader_full_and_subword_writes_keep_provenance_across_install() {
    let mut pending = PendingHistory::new(EPOCH);
    let address = 0x84540;
    pending
        .observe_completed_current(
            Store {
                pc: 0x40001,
                address,
                width: 4,
                value: 0x0002_0180,
            },
            [Some(0x11), Some(0x22), Some(0x33), Some(0x44)],
        )
        .unwrap();
    observe_reset(&mut pending);
    pending
        .observe_completed_current(
            Store {
                pc: 0x40002,
                address,
                width: 2,
                value: 0x0180,
            },
            [Some(0), Some(0), None, None],
        )
        .unwrap();
    pending
        .observe_completed_current(
            Store {
                pc: 0x40003,
                address: address + 2,
                width: 1,
                value: 4,
            },
            [Some(0), None, None, None],
        )
        .unwrap();
    let observed = pending.actual_events().to_vec();
    let writes: Vec<_> = observed
        .iter()
        .filter_map(|event| match event {
            ActualEvent::Memory(memory) if memory.kind == MemoryEventKind::Write => Some(memory),
            _ => None,
        })
        .collect();
    assert_eq!(writes.len(), 3);
    assert_eq!(writes[0].native_pc, 0x40001);
    assert_eq!(writes[0].width, 4);
    assert_eq!(writes[0].masks, [0xFF; 4]);
    assert_eq!(
        writes[0].before,
        [Some(0x11), Some(0x22), Some(0x33), Some(0x44)]
    );
    assert_eq!(writes[0].after, [0x80, 1, 2, 0]);
    assert_eq!(writes[1].native_pc, 0x40002);
    assert_eq!(writes[1].width, 2);
    assert_eq!(writes[1].masks, [0xFF, 0xFF, 0, 0]);
    assert_eq!(writes[1].before, [Some(0), Some(0), None, None]);
    assert_eq!(writes[1].after, [0x80, 1, 0, 0]);
    assert_eq!(writes[2].native_pc, 0x40003);
    assert_eq!(writes[2].width, 1);
    assert_eq!(writes[2].after, [4, 0, 0, 0]);
    assert!(writes.iter().all(|write| {
        write.binding.is_none() && write.script_pc.is_none() && write.script_word.is_none()
    }));

    let mut history = pending.into_history(&[binding(1)]).unwrap();
    assert_eq!(history.actual_events(), observed);
    let mut interaction = InteractionState::new(100);
    interaction.write_fixed(100 << 12, 1 << 12).unwrap();
    interaction.write_fixed(101 << 12, 4 << 12).unwrap();
    for (index, expected) in [(100, 1 << 12), (101, 4 << 12)] {
        assert_eq!(
            history
                .read_actual_byte(
                    ByteRead {
                        binding: binding(1),
                        script_pc: 0x5000 + index as u32,
                        script_word: 0x173,
                        index,
                    },
                    &interaction,
                )
                .unwrap(),
            expected
        );
    }
}

#[test]
fn dynamic_retire_reregister_and_stale_writes_use_full_generation() {
    let mut history = installed().into_history(&[binding(1)]).unwrap();
    let historical_events = history.actual_events().len();
    assert_eq!(
        history.register_actual_binding(binding(2)),
        Err(HistoryError::DuplicateActor {
            actor: ObjectId(145)
        })
    );
    assert_eq!(
        history.register_actual_binding(HistoryBinding {
            epoch: EPOCH + 1,
            ..binding(2)
        }),
        Err(HistoryError::Epoch {
            expected: EPOCH,
            actual: EPOCH + 1,
        })
    );
    assert_eq!(
        history.retire_actual_binding(binding(2)),
        Err(HistoryError::Generation {
            actor: ObjectId(145),
            expected: 1,
            actual: 2,
        })
    );
    history.retire_actual_binding(binding(1)).unwrap();
    assert_eq!(history.actual_binding(ObjectId(145)), None);
    assert_eq!(history.actual_events().len(), historical_events);
    assert_eq!(
        history.register_actual_binding(binding(1)),
        Err(HistoryError::NonIncreasingGeneration {
            actor: ObjectId(145),
            previous: 1,
            actual: 1,
        })
    );
    history.register_actual_binding(binding(2)).unwrap();
    assert_eq!(history.actual_binding(ObjectId(145)), Some(binding(2)));

    let mut memory = memory();
    let write = CurrentWrite {
        binding: binding(1),
        site: ActualSite {
            script_pc: 0x6000,
            script_word: 0x40,
            native_pc: 0x6004,
        },
        address: CURRENT_BEGIN,
        width: CurrentAccessWidth::Word,
        value: 0x1122_3344,
        writer_condition: true,
    };
    assert_eq!(
        history.write_actual_current(write, &mut memory),
        Err(HistoryError::Generation {
            actor: ObjectId(145),
            expected: 2,
            actual: 1,
        })
    );
    assert_eq!(history.actual_events().len(), historical_events);
    assert_eq!(memory.read_current_u32(CURRENT_BEGIN), Ok(0xA5A5_A5A5));
    history
        .write_actual_current(
            CurrentWrite {
                binding: binding(2),
                ..write
            },
            &mut memory,
        )
        .unwrap();
    assert_eq!(memory.read_current_u32(CURRENT_BEGIN), Ok(0x1122_3344));
    assert_eq!(history.actual_events().len(), historical_events + 1);
}

#[test]
fn completed_current_rejects_invalid_span_before_observation() {
    let mut pending = PendingHistory::new(EPOCH);
    assert!(matches!(
        pending.observe_completed_current(
            Store {
                pc: 0x7000,
                address: CURRENT_BEGIN - 1,
                width: 2,
                value: 1,
            },
            [None; 4],
        ),
        Err(HistoryError::CurrentAddress { .. })
    ));
    assert!(matches!(
        pending.observe_completed_current(
            Store {
                pc: 0x7000,
                address: CURRENT_BEGIN + 1,
                width: 4,
                value: 1,
            },
            [None; 4],
        ),
        Err(HistoryError::CurrentAddress { .. })
    ));
    assert!(pending.actual_events().is_empty());
}
