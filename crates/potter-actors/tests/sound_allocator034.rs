//! Focused raw and differential tests for the bounded task-034 sound cursor owner.

use hp2_potter_actors::sound_init::{
    SoundAllocatorCheckpoint, SoundAllocatorEvent, SoundAllocatorState, SoundInitAllocator,
    SoundRollbackOutcome,
};

fn state(min: u32, max: u32, cursor: u32) -> SoundAllocatorState {
    SoundAllocatorState { min, max, cursor }
}

fn allocator(min: u32, max: u32, cursor: u32) -> SoundInitAllocator {
    SoundInitAllocator::new(state(min, max, cursor))
}

fn checkpoint(cursor: u32) -> SoundAllocatorCheckpoint {
    allocator(0, u32::MAX, cursor).checkpoint()
}

fn restored(
    checkpoint: SoundAllocatorCheckpoint,
    old_cursor: u32,
    new_cursor: u32,
) -> SoundRollbackOutcome {
    SoundRollbackOutcome::Restored {
        checkpoint,
        old_cursor,
        new_cursor,
    }
}

fn ignored(checkpoint: SoundAllocatorCheckpoint, old_cursor: u32) -> SoundRollbackOutcome {
    SoundRollbackOutcome::IgnoredOutOfBounds {
        checkpoint,
        old_cursor,
        new_cursor: old_cursor,
    }
}

#[test]
fn raw_allocator_words_match_us_gam() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        0x8CA20008, 0x00000000, 0x00442021, 0x03E00008, 0xACA40008, 0x8C820008, 0x03E00008,
        0x00000000, 0x8CA20000, 0x00000000, 0x0082102B, 0x14400007, 0x00000000, 0x8CA20004,
        0x00000000, 0x0044102B, 0x14400002, 0x00000000, 0xACA40008, 0x03E00008, 0x00000000,
        0x27BDFFE8, 0x24820003, 0x2404FFFC, 0x3C050008, 0x24A5DD14, 0xAFBF0010, 0x0C0041E6,
        0x00442024, 0x8FBF0010, 0x00000000, 0x03E00008, 0x27BD0018, 0x27BDFFE8, 0x3C040008,
        0x2484DD14, 0xAFBF0010, 0x0C0041EB, 0x00000000, 0x8FBF0010, 0x00000000, 0x03E00008,
        0x27BD0018, 0x27BDFFE8, 0x3C050008, 0x24A5DD14, 0xAFBF0010, 0x0C0041EE, 0x00000000,
        0x8FBF0010, 0x00000000, 0x03E00008, 0x27BD0018,
    ];
    let game = hp2_test_data::us_gam().unwrap();
    for (index, expected_word) in expected.into_iter().enumerate() {
        let pc = 0x10798 + index * 4;
        let offset = pc - 0xF800;
        let actual = u32::from_le_bytes(game[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected_word, "raw allocator word at {pc:#010x}");
    }
    eprintln!("HP2S034_ALLOCATOR raw_words={}", expected.len());
}

#[test]
fn allocation_alignment_return_and_wrapping_match_independent_cases() {
    let alignment_cases = [
        (0, 0, 0),
        (1, 4, 4),
        (3, 4, 4),
        (4, 4, 4),
        (0xFFFF_FFFC, 0xFFFF_FFFC, 0xFFFF_FFFC),
        (0xFFFF_FFFD, 0, 0),
        (0xFFFF_FFFE, 0, 0),
        (0xFFFF_FFFF, 0, 0),
    ];
    for (bytes, expected_aligned, expected_next) in alignment_cases {
        let mut owner = allocator(0x1000, 0x2000, 0);
        assert_eq!(owner.allocate_aligned(bytes), 0, "bytes {bytes:#010x}");
        assert_eq!(owner.state().cursor, expected_next, "bytes {bytes:#010x}");
        let mut events = Vec::new();
        let mut observed = allocator(0x1000, 0x2000, 0);
        assert_eq!(
            observed.allocate_aligned_observed(bytes, 0x5087C, &mut |event| events.push(event)),
            0
        );
        let [
            SoundAllocatorEvent::Allocation {
                requested_bytes,
                aligned_bytes,
                ..
            },
        ] = events.as_slice()
        else {
            panic!("expected one allocation event");
        };
        assert_eq!(
            (*requested_bytes, *aligned_bytes),
            (bytes, expected_aligned)
        );
    }

    let cursor_cases: [(u32, u32, u32, u32); 5] = [
        (0, 1, 4, 4),
        (0x8000_0000, 4, 4, 0x8000_0004),
        (0xFFFF_FFFF, 4, 4, 3),
        (0xFFFF_FFFC, 1, 4, 0),
        (0x8000_0000, 0xFFFF_FFFF, 0, 0x8000_0000),
    ];
    for (cursor, bytes, expected_aligned, expected_cursor) in cursor_cases {
        let independent_cursor =
            ((u64::from(cursor) + u64::from(expected_aligned)) & 0xFFFF_FFFF) as u32;
        assert_eq!(independent_cursor, expected_cursor);
        let mut owner = allocator(0x1000, 0x1000, cursor);
        assert_eq!(owner.allocate_aligned(bytes), cursor);
        assert_eq!(owner.state(), state(0x1000, 0x1000, expected_cursor));
    }
    eprintln!(
        "HP2S034_ALLOCATOR alignment_cases={} cursor_cases={}",
        alignment_cases.len(),
        cursor_cases.len()
    );
}

#[test]
fn rollback_uses_unsigned_inclusive_bounds_and_preserves_bounds() {
    let min = 0x1000;
    let max = 0x2000;
    for value in [min, max] {
        let point = checkpoint(value);
        let mut owner = allocator(min, max, 0x1800);
        assert_eq!(owner.rollback(point), restored(point, 0x1800, value));
        assert_eq!(owner.state(), state(min, max, value));
    }
    for value in [min - 1, max + 1] {
        let point = checkpoint(value);
        let mut owner = allocator(min, max, 0x1800);
        assert_eq!(owner.rollback(point), ignored(point, 0x1800));
        assert_eq!(owner.state(), state(min, max, 0x1800));
    }

    let reversed = checkpoint(0x1800);
    let mut owner = allocator(max, min, 0x1800);
    assert_eq!(owner.rollback(reversed), ignored(reversed, 0x1800));
    assert_eq!(owner.state(), state(max, min, 0x1800));

    let high = checkpoint(0xF000_0000);
    let mut owner = allocator(0x8000_0000, 0xF000_0000, 0x8000_0000);
    assert_eq!(
        owner.rollback(high),
        restored(high, 0x8000_0000, 0xF000_0000)
    );
    let below_high = checkpoint(0x7FFF_FFFF);
    assert_eq!(owner.rollback(below_high), ignored(below_high, 0xF000_0000));
    eprintln!("HP2S034_ALLOCATOR rollback_bound_cases=7");
}

#[test]
fn repeated_checkpoint_and_rollback_preserve_original_store_semantics() {
    let mut owner = allocator(0x100, 0x200, 0x150);
    let initial = owner.state();
    let first = owner.checkpoint();
    let second = owner.checkpoint();
    assert_eq!(first, second);
    assert_eq!(first.cursor(), 0x150);
    assert_eq!(owner.state(), initial);

    assert_eq!(owner.allocate_aligned(4), 0x150);
    assert_eq!(owner.rollback(first), restored(first, 0x154, 0x150));
    assert_eq!(owner.rollback(first), restored(first, 0x150, 0x150));
    assert_eq!(owner.state(), initial);

    let mut events = Vec::new();
    assert_eq!(
        owner.rollback_observed(first, 0x509DC, &mut |event| events.push(event)),
        restored(first, 0x150, 0x150)
    );
    assert!(matches!(
        events.as_slice(),
        [
            SoundAllocatorEvent::RollbackStore { .. },
            SoundAllocatorEvent::RollbackOutcome { .. }
        ]
    ));
    eprintln!("HP2S034_ALLOCATOR repeated_checkpoints=2 repeated_restores=3");
}

#[test]
fn observed_events_have_exact_pcs_states_and_completed_store_prefix() {
    let initial = state(0x1000, 0x2000, 0x1100);
    let mut owner = SoundInitAllocator::new(initial);
    let mut events = Vec::new();
    let point = owner.checkpoint_observed(0x50864, &mut |event| events.push(event));
    assert_eq!(
        events,
        [SoundAllocatorEvent::Checkpoint {
            source_pc: 0x1081C,
            caller_pc: 0x50864,
            before: initial,
            after: initial,
            checkpoint: point,
        }]
    );

    events.clear();
    assert_eq!(
        owner.allocate_aligned_observed(1, 0x5087C, &mut |event| events.push(event)),
        0x1100
    );
    let allocated = state(0x1000, 0x2000, 0x1104);
    assert_eq!(
        events,
        [SoundAllocatorEvent::Allocation {
            source_pc: 0x107A8,
            caller_pc: 0x5087C,
            requested_bytes: 1,
            aligned_bytes: 4,
            before: initial,
            after: allocated,
            returned_cursor: 0x1100,
        }]
    );

    events.clear();
    let outcome = owner.rollback_observed(point, 0x509DC, &mut |event| events.push(event));
    assert_eq!(outcome, restored(point, 0x1104, 0x1100));
    assert_eq!(
        events,
        [
            SoundAllocatorEvent::RollbackStore {
                source_pc: 0x107E0,
                caller_pc: 0x509DC,
                before: allocated,
                after: initial,
                checkpoint: point,
            },
            SoundAllocatorEvent::RollbackOutcome {
                source_pc: 0x10844,
                caller_pc: 0x509DC,
                before: allocated,
                after: initial,
                outcome,
            },
        ]
    );

    let rejected = checkpoint(0x0FFF);
    events.clear();
    let outcome = owner.rollback_observed(rejected, 0x509DC, &mut |event| events.push(event));
    assert_eq!(outcome, ignored(rejected, 0x1100));
    assert_eq!(
        events,
        [SoundAllocatorEvent::RollbackOutcome {
            source_pc: 0x10844,
            caller_pc: 0x509DC,
            before: initial,
            after: initial,
            outcome,
        }]
    );
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, SoundAllocatorEvent::RollbackStore { .. }))
    );
    eprintln!("HP2S034_ALLOCATOR accepted_rollback_events=2 ignored_rollback_events=1");
}

#[test]
fn observed_and_silent_wrappers_have_identical_outcomes() {
    let bytes = [
        0,
        1,
        3,
        4,
        0xFFFF_FFFC,
        0xFFFF_FFFD,
        0xFFFF_FFFE,
        0xFFFF_FFFF,
    ];
    let initial = state(0, 0xFFFF_FFFF, 0x8000_0000);
    let mut silent = SoundInitAllocator::new(initial);
    let mut observed = SoundInitAllocator::new(initial);
    let silent_point = silent.checkpoint();
    let mut events = Vec::new();
    let observed_point = observed.checkpoint_observed(0x50864, &mut |event| events.push(event));
    assert_eq!(silent_point, observed_point);

    for value in bytes {
        let silent_return = silent.allocate_aligned(value);
        let observed_return = observed.allocate_aligned_observed(value, 0x5087C, &mut |event| {
            events.push(event);
        });
        assert_eq!(silent_return, observed_return);
        assert_eq!(silent.state(), observed.state());
    }
    let silent_outcome = silent.rollback(silent_point);
    let observed_outcome = observed.rollback_observed(observed_point, 0x509DC, &mut |event| {
        events.push(event);
    });
    assert_eq!(silent_outcome, observed_outcome);
    assert_eq!(silent.state(), observed.state());
    assert_eq!(silent.state(), initial);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, SoundAllocatorEvent::Allocation { .. }))
            .count(),
        bytes.len()
    );
    eprintln!(
        "HP2S034_ALLOCATOR purity_allocations={} observed_events={}",
        bytes.len(),
        events.len()
    );
}

#[test]
fn native_startup_clear_applies_only_to_virgin_allocations_never_rollback_or_wrapping() {
    let state = SoundAllocatorState {
        min: 0,
        max: 0x200000,
        cursor: 0x9579C,
    };
    let mut a = SoundInitAllocator::new_cleared_native_epoch(state);
    let before = a.checkpoint();
    let p = a.allocate_aligned(0x4C);
    assert!(a.allocation_was_cleared(p, 0x4C));
    assert!(!a.allocation_was_cleared(p - 1, 4));
    assert!(!a.allocation_was_cleared(p, 0x50));
    a.rollback(before);
    assert!(!a.allocation_was_cleared(p, 0x4C));
    assert_eq!(a.allocate_aligned(0x4C), p);
    assert!(!a.allocation_was_cleared(p, 0x4C));
    assert!(a.allocate_aligned(0x4C) > p);
    assert!(a.allocation_was_cleared(p + 0x4C, 0x4C));
    let mut component = SoundInitAllocator::new(state);
    component.allocate_aligned(0x4C);
    assert!(!component.allocation_was_cleared(p, 0x4C));
    for cursor in [0xFFFF, 0x1FFE00, 0xFFFF_FFFC] {
        let mut a =
            SoundInitAllocator::new_cleared_native_epoch(SoundAllocatorState { cursor, ..state });
        a.allocate_aligned(0x4C);
        assert!(!a.allocation_was_cleared(cursor, 0x4C));
    }
}
