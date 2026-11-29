#![allow(clippy::unwrap_used)]

use std::cell::RefCell;

#[path = "../../../crates/potter-actors/src/sound_buffer.rs"]
mod sound_buffer;

use sound_buffer::{
    BufferContext, BufferContextInput, BufferError, BufferId, EXPECTED_659DC, ReleaseOutcome,
    RequestError, RequestOutcome, Store, request_4cc7c,
};

fn context_with_flags(mode: u32, serial: u32, flags: [Option<u32>; 3]) -> BufferContext {
    context_with_flags_at(0x1000, mode, serial, flags)
}

fn context_with_flags_at(
    base: u32,
    mode: u32,
    serial: u32,
    flags: [Option<u32>; 3],
) -> BufferContext {
    let mut input = BufferContextInput::new(base, mode, serial);
    for (record, flags) in input.records.iter_mut().zip(flags) {
        if let Some(flags) = flags {
            record.set_word(4, flags).unwrap();
            assert_eq!(record.word(4), Ok(Some(flags)));
        }
    }
    BufferContext::new(input).unwrap()
}

fn allocate(context: &mut BufferContext) -> BufferId {
    let mut read = || EXPECTED_659DC;
    let mut critical = |_, _: &mut u32, _| Ok::<u32, &'static str>(1);
    match request_4cc7c(
        Some(context),
        0x1111_2222,
        0x3333_4444,
        1,
        &mut read,
        &mut critical,
        |_| {},
    )
    .unwrap()
    {
        RequestOutcome::Allocated(id) => id,
        other => panic!("unexpected allocation result: {other:?}"),
    }
}

#[test]
fn null_context_and_mode_gate_have_no_fake_null_or_side_effects() {
    assert!(matches!(
        BufferContext::new(BufferContextInput::new(0, 1, 0)),
        Err(BufferError::NullContext)
    ));

    let mut read = || panic!("null context must not call 659DC");
    let mut critical = |_, _: &mut u32, _| {
        panic!("null context must not call 6292C");
        #[allow(unreachable_code)]
        Ok::<u32, &'static str>(0)
    };
    assert_eq!(
        request_4cc7c(None, 1, 2, 1, &mut read, &mut critical, |_| panic!(
            "null context must not store"
        ),),
        Err(RequestError::MissingContext)
    );

    let mut context = context_with_flags(0, 9, [None, None, None]);
    let mut read_calls = 0;
    let mut critical_calls = 0;
    let mut stores = Vec::new();
    let outcome = request_4cc7c(
        Some(&mut context),
        0x1234,
        0x5678,
        1,
        &mut || {
            read_calls += 1;
            EXPECTED_659DC
        },
        &mut |_, _, _| {
            critical_calls += 1;
            Ok::<u32, &'static str>(1)
        },
        |store| stores.push(store),
    )
    .unwrap();
    assert_eq!(outcome, RequestOutcome::ModeDisabled);
    assert_eq!(outcome.guest_bits(), u32::MAX);
    assert_eq!((read_calls, critical_calls), (0, 0));
    assert!(stores.is_empty());
    assert_eq!(context.guest_base(), 0x1000);
    assert_eq!(context.mode(), 0);
    assert_eq!(sound_buffer::MODE_OFFSET, 0x9C);
    assert_eq!(context.serial_counter(), 9);
    assert_eq!(context.record_words(0).unwrap(), [None; 9]);
}

#[test]
fn allocation_uses_first_zero_flags_and_emits_exact_store_order() {
    let mut input = BufferContextInput::new(0x1000, 1, 7);
    input.records[0].set_word(4, 2).unwrap();
    input.records[0].set_word(0, 0xDEAD_BEEF).unwrap();
    input.records[1].set_word(4, 0).unwrap();
    let mut context = BufferContext::new(input).unwrap();
    let mut stores = Vec::new();
    let mut critical_calls = 0;
    let outcome = request_4cc7c(
        Some(&mut context),
        0xAABB_CCDD,
        0x1122_3344,
        1,
        &mut || EXPECTED_659DC,
        &mut |_, _, _| {
            critical_calls += 1;
            Ok::<u32, &'static str>(1)
        },
        |store| stores.push(store),
    )
    .unwrap();
    let RequestOutcome::Allocated(id) = outcome else {
        panic!("record one must be allocated");
    };
    assert_eq!(id.slot(), 1);
    assert_eq!(id.guest_address(), 0x1100);
    assert_eq!(id.serial(), 7);
    assert_eq!(outcome.guest_bits(), 0x1100);
    assert_eq!(critical_calls, 0);
    assert_eq!(context.serial_counter(), 8);

    let expected = [
        (0x4CCFC, 0x111C, 0xAABB_CCDD),
        (0x4CD00, 0x1118, 0x1122_3344),
        (0x4CD04, 0x1114, 0),
        (0x4CD08, 0x1108, 0),
        (0x4CD0C, 0x110C, 0),
        (0x4CD10, 0x1110, 0),
        (0x4CD18, 0x1104, 1),
        (0x4CD24, 0x1120, 7),
        (0x4CD38, 0x10C4, 8),
    ];
    assert_eq!(stores.len(), expected.len());
    for (store, (pc, address, value)) in stores.iter().zip(expected) {
        assert_eq!(
            *store,
            Store {
                pc,
                address,
                width: 4,
                value,
            }
        );
    }

    let busy = context.record_words(0).unwrap();
    assert_eq!(busy[0], Some(0xDEAD_BEEF));
    assert_eq!(busy[1], Some(2));
    assert!(busy[2..].iter().all(Option::is_none));
    let selected = context.record_words(1).unwrap();
    assert_eq!(selected[0], None);
    assert_eq!(context.record_words(2).unwrap(), [None; 9]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Store(Store),
    Read659Dc,
    Critical {
        a0: u32,
        temporary: u32,
        a2: u32,
        returned: u32,
    },
}

#[test]
fn critical_loop_preserves_order_arguments_and_mutable_stack_word() {
    let mut context = context_with_flags(1, 0x20, [Some(0), None, None]);
    let events = RefCell::new(Vec::new());
    let mut read = || {
        events.borrow_mut().push(Event::Read659Dc);
        0
    };
    let mut critical = |a0, temporary: &mut u32, a2| {
        let (returned, next) = match *temporary {
            EXPECTED_659DC => (0, 0x1111),
            0x1111 => (0, 0x2222),
            0x2222 => (9, 0x3333),
            other => panic!("unexpected stack temporary {other:#X}"),
        };
        events.borrow_mut().push(Event::Critical {
            a0,
            temporary: *temporary,
            a2,
            returned,
        });
        *temporary = next;
        Ok::<u32, &'static str>(returned)
    };
    let outcome = request_4cc7c(
        Some(&mut context),
        1,
        2,
        3,
        &mut read,
        &mut critical,
        |store| events.borrow_mut().push(Event::Store(store)),
    )
    .unwrap();
    assert!(matches!(outcome, RequestOutcome::Allocated(_)));

    let events = events.into_inner();
    assert_eq!(events.len(), 13);
    assert!(
        events[..9]
            .iter()
            .all(|event| matches!(event, Event::Store(_)))
    );
    assert_eq!(events[9], Event::Read659Dc);
    assert_eq!(
        &events[10..],
        &[
            Event::Critical {
                a0: 0x0E,
                temporary: EXPECTED_659DC,
                a2: 0,
                returned: 0,
            },
            Event::Critical {
                a0: 0x0E,
                temporary: 0x1111,
                a2: 0,
                returned: 0,
            },
            Event::Critical {
                a0: 0x0E,
                temporary: 0x2222,
                a2: 0,
                returned: 9,
            },
        ]
    );
}

#[test]
fn service_failure_and_budget_exhaustion_keep_the_completed_prefix() {
    let mut context = context_with_flags(1, 3, [Some(0), None, None]);
    let mut stores = Vec::new();
    let error = request_4cc7c(
        Some(&mut context),
        0x10,
        0x20,
        4,
        &mut || 0,
        &mut |a0, temporary, a2| {
            assert_eq!((a0, a2), (0x0E, 0));
            *temporary = 0x55;
            Err::<u32, _>("critical failed")
        },
        |store| stores.push(store),
    )
    .unwrap_err();
    let RequestError::CriticalService {
        buffer,
        attempts,
        temporary_word,
        error,
    } = error
    else {
        panic!("wrong service failure");
    };
    assert_eq!(attempts, 1);
    assert_eq!(temporary_word, 0x55);
    assert_eq!(error, "critical failed");
    assert_eq!(buffer.serial(), 3);
    assert_eq!(stores.len(), 9);
    assert_eq!(context.serial_counter(), 4);
    assert_eq!(context.record_words(0).unwrap()[1], Some(1));
    assert_eq!(context.record_words(0).unwrap()[8], Some(3));

    let mut context = context_with_flags(1, 8, [Some(0), None, None]);
    let mut calls = 0;
    let mut stores = Vec::new();
    let error = request_4cc7c(
        Some(&mut context),
        0,
        0,
        2,
        &mut || 0,
        &mut |_, temporary, _| {
            calls += 1;
            *temporary = temporary.wrapping_add(1);
            Ok::<u32, &'static str>(0)
        },
        |store| stores.push(store),
    )
    .unwrap_err();
    assert_eq!(calls, 2);
    assert!(matches!(
        error,
        RequestError::LoopBudgetExhausted {
            attempts: 2,
            temporary_word: 0xA2,
            ..
        }
    ));
    assert_eq!(stores.len(), 9);
    assert_eq!(context.serial_counter(), 9);
}

#[test]
fn busy_scan_requires_whole_zero_word_and_missing_flags_are_typed() {
    let mut context = context_with_flags(1, 0, [Some(2), Some(1), Some(0x8000_0000)]);
    let mut stores = Vec::new();
    let outcome = request_4cc7c(
        Some(&mut context),
        0,
        0,
        1,
        &mut || panic!("exhaustion must not read 659DC"),
        &mut |_, _: &mut u32, _| -> Result<u32, &'static str> {
            panic!("exhaustion must not call 6292C")
        },
        |store| stores.push(store),
    )
    .unwrap();
    assert_eq!(outcome, RequestOutcome::Exhausted);
    assert_eq!(outcome.guest_bits(), 0);
    assert!(stores.is_empty());

    let mut context = context_with_flags(1, 0, [Some(1), None, Some(0)]);
    let mut stores = Vec::new();
    assert_eq!(
        request_4cc7c(
            Some(&mut context),
            0,
            0,
            1,
            &mut || EXPECTED_659DC,
            &mut |_, _, _| Ok::<u32, &'static str>(1),
            |store| stores.push(store),
        ),
        Err(RequestError::MissingRecordWord { slot: 1, offset: 4 })
    );
    assert!(stores.is_empty());
}

#[test]
fn serial_wrap_and_reallocation_reject_stale_handles() {
    let mut context = context_with_flags(1, u32::MAX, [Some(0), None, None]);
    let first = allocate(&mut context);
    assert_eq!(first.serial(), u32::MAX);
    assert_eq!(context.serial_counter(), 0);
    assert_eq!(context.serial_4cc68(None), Ok(0));
    assert_eq!(context.serial_4cc68(Some(first)), Ok(u32::MAX));

    let mut stores = Vec::new();
    assert_eq!(
        context.release_4cd80(Some(first), |store| stores.push(store)),
        Ok(ReleaseOutcome::Released)
    );
    assert_eq!(
        stores,
        [
            Store {
                pc: 0x4CDA0,
                address: first.guest_address() + 4,
                width: 4,
                value: 0,
            },
            Store {
                pc: 0x4CDA4,
                address: first.guest_address() + 0x20,
                width: 4,
                value: 0,
            },
        ]
    );
    assert_eq!(
        context.serial_4cc68(Some(first)),
        Err(BufferError::StaleBuffer { id: first })
    );
    assert!(matches!(
        context.release_4cd80(Some(first), |_| {}),
        Err(BufferError::StaleBuffer { .. })
    ));
    let words = context.record_words(0).unwrap();
    assert_eq!(words[0], None);
    assert_eq!(words[1], Some(0));
    assert_eq!(words[6], Some(0x3333_4444));
    assert_eq!(words[7], Some(0x1111_2222));
    assert_eq!(words[8], Some(0));

    let second = allocate(&mut context);
    assert_eq!(second.guest_address(), first.guest_address());
    assert_eq!(second.serial(), 0);
    assert_ne!(second.epoch(), first.epoch());
    assert_eq!(
        context.serial_4cc68(Some(first)),
        Err(BufferError::StaleBuffer { id: first })
    );
    assert_eq!(context.serial_4cc68(Some(second)), Ok(0));
}

#[test]
fn foreign_equal_address_and_release_mode_gates_do_not_alias_ownership() {
    let mut first = context_with_flags(1, 0, [Some(0), None, None]);
    let mut second = context_with_flags(1, 0, [Some(0), None, None]);
    let first_id = allocate(&mut first);
    let second_id = allocate(&mut second);
    assert_eq!(first_id.guest_address(), second_id.guest_address());
    assert_eq!(first.owner(), first_id.owner());
    assert_eq!(second.owner(), second_id.owner());
    assert_ne!(first_id.owner(), second_id.owner());
    assert_eq!(
        first.serial_4cc68(Some(second_id)),
        Err(BufferError::ForeignBuffer { id: second_id })
    );
    let mut stores = Vec::new();
    assert_eq!(
        first.release_4cd80(Some(second_id), |store| stores.push(store)),
        Err(BufferError::ForeignBuffer { id: second_id })
    );
    assert!(stores.is_empty());
    assert_eq!(first.serial_4cc68(Some(first_id)), Ok(0));

    let mut disabled = context_with_flags(0, 0, [None, None, None]);
    assert_eq!(
        disabled.release_4cd80(Some(second_id), |_| panic!("mode gate stored")),
        Ok(ReleaseOutcome::Ignored)
    );
    assert_eq!(
        disabled.release_4cd80(None, |_| panic!("null release stored")),
        Ok(ReleaseOutcome::Ignored)
    );
    assert_eq!(
        second.release_4cd80(None, |_| panic!("null release stored")),
        Ok(ReleaseOutcome::Ignored)
    );
}

#[test]
fn transferred_record_bytes_preserve_partial_validity_and_context_alignment() {
    let mut bytes = [None; 36];
    bytes[0] = Some(0xA5);
    bytes[3] = Some(0x5A);
    let record = sound_buffer::BufferRecordInput::from_bytes(bytes);
    assert_eq!(record.bytes(), &bytes);
    assert_eq!(record.word(0), Ok(None));
    let mut input = BufferContextInput::new(0x1000, 1, 7);
    input.records[0] = record;
    let context = BufferContext::new(input).unwrap();
    assert_eq!(context.record_bytes(0).unwrap(), &bytes);
    assert_eq!(context.record_words(0).unwrap()[0], None);
    assert_eq!(
        context.record_bytes(3),
        Err(BufferError::InvalidSlot { slot: 3 })
    );
    assert!(matches!(
        BufferContext::new(BufferContextInput::new(0x1001, 1, 7)),
        Err(BufferError::MisalignedContext { address: 0x1001 })
    ));
}

#[test]
fn raw_pointer_read_observes_current_serial_after_release_without_accepting_stale_handle() {
    let mut context = context_with_flags(1, 23, [Some(0), Some(0), Some(0)]);
    let id = allocate(&mut context);
    assert_eq!(
        context.word_at_address(id.guest_address(), 0x20),
        Ok(Some(23))
    );
    context.release_4cd80(Some(id), |_| {}).unwrap();
    assert_eq!(
        context.word_at_address(id.guest_address(), 0x20),
        Ok(Some(0))
    );
    assert!(matches!(
        context.serial_4cc68(Some(id)),
        Err(BufferError::StaleBuffer { .. })
    ));
    let address = id.guest_address() + 4;
    assert_eq!(
        context.word_at_address(address, 0x20),
        Err(BufferError::ForeignAddress { address })
    );
    assert_eq!(
        context.word_at_address(id.guest_address(), 1),
        Err(BufferError::InvalidWordOffset { offset: 1 })
    );
}
