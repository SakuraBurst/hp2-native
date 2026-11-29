//! Focused source, ownership, ordering and failure checks for B22.

use hp2_potter_actors::sound_context_init::{
    COMMAND_BLOCK_COUNT, COMMAND_BLOCK_WORDS, CONTEXT_WORDS, ContextInitAccessError,
    ContextInitError, ContextInitEvent, ContextInitInput, ContextInitOutcome, ContextInitService,
    ContextInitState, ContextStoreTarget,
};
use hp2_potter_actors::sound_init::{SoundAllocatorEvent, SoundAllocatorState, SoundInitAllocator};
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorError, SpuAllocatorInput, SpuAllocatorSnapshot,
};
use hp2_potter_actors::sound_stream_init::{
    SoundInitStreamService, StreamInitOutcome, StreamInitService, StreamInitStage,
};

const SOURCE_US_GAM_SHA256: &str =
    "958fcb959f73c08f88fd8bc66a973cfa7dd10543df62d3110b4413bc2531d51f";

fn input(count: u32) -> ContextInitInput {
    ContextInitInput {
        existing_context: 0,
        word_00: 24,
        word_04: 0x4444_4444,
        word_08: 0x8888_8888,
        word_0c: count,
    }
}

fn allocator(cursor: u32) -> SoundInitAllocator {
    SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: u32::MAX,
        cursor,
    })
}

fn spu() -> SpuAllocator {
    SpuAllocator::new(SpuAllocatorInput {
        guest_base: 0x7D918,
        snapshot: SpuAllocatorSnapshot {
            min: 0xAAAA,
            max: 0xBBBB,
            cursor: 0xCCCC,
            limit: 0xDDDD,
        },
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServiceMode {
    Noop,
    Fail62,
    Fail4D,
    Component4D,
}

struct MockService {
    mode: ServiceMode,
    calls_62: usize,
    calls_4d: usize,
}

impl MockService {
    fn new(mode: ServiceMode) -> Self {
        Self {
            mode,
            calls_62: 0,
            calls_4d: 0,
        }
    }
}

impl ContextInitService for MockService {
    type Error = &'static str;

    fn service_62a7c(&mut self, input: &ContextInitInput) -> Result<(), Self::Error> {
        self.calls_62 += 1;
        assert_eq!(input.word_00, 24);
        if self.mode == ServiceMode::Fail62 {
            Err("mock 62A7C failure")
        } else {
            Ok(())
        }
    }

    fn service_4d5c0(
        &mut self,
        context: &mut ContextInitState,
        input: &ContextInitInput,
        allocator: &mut SoundInitAllocator,
        _spu: &mut SpuAllocator,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), Self::Error> {
        self.calls_4d += 1;
        match self.mode {
            ServiceMode::Fail4D => return Err("mock 4D5C0 failure"),
            ServiceMode::Component4D => {}
            _ => return Ok(()),
        }

        // Explicit component mock only: these source-identified operations are not a 4D5C0 port.
        assert_eq!(input.word_00, 24);
        for (pc, offset) in [
            (0x4D604, 0x00),
            (0x4D608, 0x04),
            (0x4D60C, 0x40),
            (0x4D610, 0x0C),
            (0x4D614, 0x08),
            (0x4D618, 0x14),
            (0x4D61C, 0x10),
            (0x4D620, 0x1C),
            (0x4D624, 0x18),
        ] {
            context.store_context_word(pc, offset, 0, observe).unwrap();
        }
        let records = allocator.allocate_aligned_observed(
            input.word_00.wrapping_mul(0x54),
            0x4D638,
            &mut |event| {
                observe(ContextInitEvent::Allocator(event));
            },
        );
        assert_ne!(records, 0);
        context
            .store_context_word(0x4D69C, 0x54, 0x303, observe)
            .unwrap();
        context
            .store_context_word(0x4D6AC, 0x6C, 0, observe)
            .unwrap();
        context
            .store_context_word(0x4D6B4, 0x68, 0, observe)
            .unwrap();
        let commands = allocator.allocate_aligned_observed(0x700, 0x4D6B8, &mut |event| {
            observe(ContextInitEvent::Allocator(event));
        });
        assert_ne!(commands, 0);
        for (pc, offset, value) in [
            (0x4D6D4, 0x38, commands),
            (0x4D6D8, 0x3C, commands),
            (0x4D6DC, 0x34, 0),
            (0x4D6E0, 0x30, 0),
        ] {
            context
                .store_context_word(pc, offset, value, observe)
                .unwrap();
        }
        Ok(())
    }
}

#[test]
fn raw_source_anchors_cover_every_word_50104_through_50234() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        (0x50104, 0x8F820FFC),
        (0x50108, 0x27BDFFE8),
        (0x5010C, 0xAFB00010),
        (0x50110, 0x00808021),
        (0x50114, 0x14400044),
        (0x50118, 0xAFBF0014),
        (0x5011C, 0x0C018A9F),
        (0x50120, 0x00000000),
        (0x50124, 0x0C0041FB),
        (0x50128, 0x24040170),
        (0x5012C, 0x24031000),
        (0x50130, 0xAC4300C0),
        (0x50134, 0xAC4300B8),
        (0x50138, 0xAC4000BC),
        (0x5013C, 0xAC400090),
        (0x50140, 0x8E030008),
        (0x50144, 0x00000000),
        (0x50148, 0xAC4300A0),
        (0x5014C, 0x8E030004),
        (0x50150, 0x00002821),
        (0x50154, 0xAC43009C),
        (0x50158, 0x8E03000C),
        (0x5015C, 0x00402021),
        (0x50160, 0xAF840FFC),
        (0x50164, 0xAC8000B4),
        (0x50168, 0xAC830094),
        (0x5016C, 0xAC8000E0),
        (0x50170, 0x24A50001),
        (0x50174, 0x2CA20003),
        (0x50178, 0x1440FFFC),
        (0x5017C, 0x24840024),
        (0x50180, 0x0C0041FB),
        (0x50184, 0x24040700),
        (0x50188, 0x00002821),
        (0x5018C, 0x2408003F),
        (0x50190, 0x00403821),
        (0x50194, 0x00E02021),
        (0x50198, 0x2406001C),
        (0x5019C, 0x8F820FFC),
        (0x501A0, 0x24030001),
        (0x501A4, 0xAC470168),
        (0x501A8, 0xAC47016C),
        (0x501AC, 0xAC4000CC),
        (0x501B0, 0xAC4000C8),
        (0x501B4, 0xAC4000D4),
        (0x501B8, 0xAC4000D8),
        (0x501BC, 0xAC4300C4),
        (0x501C0, 0x00E01021),
        (0x501C4, 0xAC800018),
        (0x501C8, 0x10A80002),
        (0x501CC, 0xAC800004),
        (0x501D0, 0x00461021),
        (0x501D4, 0xAC820000),
        (0x501D8, 0x2484001C),
        (0x501DC, 0x24A50001),
        (0x501E0, 0x2CA20040),
        (0x501E4, 0x1440FFF6),
        (0x501E8, 0x24C6001C),
        (0x501EC, 0x3C040008),
        (0x501F0, 0x2484D918),
        (0x501F4, 0x24051010),
        (0x501F8, 0x0C0131A8),
        (0x501FC, 0x3C060008),
        (0x50200, 0x8F840FFC),
        (0x50204, 0x0C013570),
        (0x50208, 0x02002821),
        (0x5020C, 0x8E04000C),
        (0x50210, 0x0C013FF5),
        (0x50214, 0x00000000),
        (0x50218, 0x8F830FFC),
        (0x5021C, 0x2402003C),
        (0x50220, 0xAC6200AC),
        (0x50224, 0xAC6000A8),
        (0x50228, 0x8FBF0014),
        (0x5022C, 0x8FB00010),
        (0x50230, 0x03E00008),
        (0x50234, 0x27BD0018),
    ];

    let game = hp2_test_data::us_gam().unwrap();
    assert_eq!(game.len(), 452_608);
    assert_eq!(SOURCE_US_GAM_SHA256.len(), 64);
    for (pc, expected_word) in expected {
        let offset = pc - 0xF800;
        let actual = u32::from_le_bytes(game[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected_word, "raw source word at {pc:#010x}");
    }
    eprintln!(
        "HP2B22_RAW words={} us_gam_sha256={SOURCE_US_GAM_SHA256}",
        expected.len()
    );
}

#[test]
fn nonnull_entry_skips_62a7c_and_every_allocation() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0x1234);
    let mut spu = spu();
    let mut service = MockService::new(ServiceMode::Noop);
    let report = state
        .construct_with_service(
            ContextInitInput {
                existing_context: 0xCAFE_BABE,
                ..input(2)
            },
            &mut allocator,
            &mut spu,
            &mut service,
        )
        .unwrap();
    assert_eq!(
        report.outcome,
        ContextInitOutcome::SkippedExisting {
            existing_context: 0xCAFE_BABE
        }
    );
    assert!(report.events.is_empty());
    assert!(report.stream.is_none());
    assert_eq!(state.global_context(), 0xCAFE_BABE);
    assert_eq!(state.context_base(), None);
    assert_eq!(allocator.state().cursor, 0x1234);
    assert_eq!(spu.snapshot().cursor, 0xCCCC);
    assert_eq!((service.calls_62, service.calls_4d), (0, 0));
}

#[test]
fn missing_default_service_is_typed_before_allocation() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0x1000);
    let failure = state
        .construct(input(0), &mut allocator, &mut spu())
        .unwrap_err();
    assert_eq!(
        failure.error,
        ContextInitError::Service62A7C(
            hp2_potter_actors::sound_context_init::MissingContextInitServiceError { pc: 0x5011C }
        )
    );
    assert!(failure.prefix.events.is_empty());
    assert_eq!(allocator.state().cursor, 0x1000);
    assert_eq!(state.context_base(), None);
}

#[test]
fn mocked_62a7c_failure_precedes_allocation() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0x1000);
    let mut service = MockService::new(ServiceMode::Fail62);
    let failure = state
        .construct_with_service(input(0), &mut allocator, &mut spu(), &mut service)
        .unwrap_err();
    assert_eq!(
        failure.error,
        ContextInitError::Service62A7C("mock 62A7C failure")
    );
    assert!(failure.prefix.events.is_empty());
    assert_eq!(allocator.state().cursor, 0x1000);
    assert_eq!((service.calls_62, service.calls_4d), (1, 0));
}

#[test]
fn null_context_preserves_cursor_store_and_has_no_50130() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0);
    let mut service = MockService::new(ServiceMode::Noop);
    let failure = state
        .construct_with_service(input(0), &mut allocator, &mut spu(), &mut service)
        .unwrap_err();
    assert_eq!(failure.error, ContextInitError::NullContextAllocation);
    assert_eq!(failure.prefix.events.len(), 1);
    assert!(matches!(
        failure.prefix.events[0],
        ContextInitEvent::Allocator(SoundAllocatorEvent::Allocation {
            caller_pc: 0x50124,
            requested_bytes: 0x170,
            returned_cursor: 0,
            ..
        })
    ));
    assert_eq!(allocator.state().cursor, 0x170);
    assert_eq!(state.context_base(), Some(0));
    assert!(state.context().words().iter().all(Option::is_none));
    assert!(state.commands().is_empty());
}

#[test]
fn null_command_preserves_outer_168_through_c4_before_error() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0u32.wrapping_sub(0x170));
    let mut service = MockService::new(ServiceMode::Noop);
    let failure = state
        .construct_with_service(input(0), &mut allocator, &mut spu(), &mut service)
        .unwrap_err();
    assert_eq!(failure.error, ContextInitError::NullCommandAllocation);
    assert_eq!(failure.prefix.events.len(), 21);
    assert!(state.commands().is_empty());
    for (offset, value) in [
        (0x168, 0),
        (0x16C, 0),
        (0xCC, 0),
        (0xC8, 0),
        (0xD4, 0),
        (0xD8, 0),
        (0xC4, 1),
    ] {
        assert_eq!(state.context_word(offset).unwrap(), Some(value));
    }
    assert_eq!(allocator.state().cursor, 0x700);
    assert!(failure.prefix.events.iter().all(|event| !matches!(
        event,
        ContextInitEvent::Store(store) if store.pc == 0x501C4
    )));
}

#[test]
fn exact_64_command_links_stores_and_unknown_words_with_merged_98() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0x1000);
    let mut service = MockService::new(ServiceMode::Noop);
    let report = state
        .construct_with_service(input(0), &mut allocator, &mut spu(), &mut service)
        .unwrap();
    assert_eq!(report.outcome, ContextInitOutcome::Constructed);
    assert_eq!(state.commands().len(), COMMAND_BLOCK_COUNT);
    for (index, block) in state.commands().iter().enumerate() {
        let base = 0x1170 + index as u32 * 0x1C;
        let next = if index == 63 { 0x1170 } else { base + 0x1C };
        assert_eq!(block.guest_base(), base);
        assert_eq!(block.word(0).unwrap(), Some(next));
        assert_eq!(block.word(4).unwrap(), Some(0));
        assert_eq!(block.word(0x18).unwrap(), Some(0));
        for word in 0..COMMAND_BLOCK_WORDS {
            let known = matches!(word, 0 | 1 | 6);
            assert_eq!(
                block.words()[word].is_some(),
                known,
                "block {index} word {word}"
            );
        }
    }
    let known_context = [
        0xC0, 0xB8, 0xBC, 0x90, 0xA0, 0x9C, 0xB4, 0x94, 0xE0, 0x104, 0x128, 0x168, 0x16C, 0xCC,
        0xC8, 0xD4, 0xD8, 0xC4, 0xAC, 0xA8,
    ];
    for index in 0..CONTEXT_WORDS {
        let offset = index as u32 * 4;
        assert_eq!(
            state.context().words()[index].is_some(),
            known_context.contains(&offset),
            "raw context offset {offset:#x}"
        );
    }
    assert_eq!(state.context_word(0x98).unwrap(), Some(0));
    assert_eq!(state.stream().context_98(), Some(0));
    assert_eq!(state.context().word(0x98).unwrap(), None);
    assert_eq!(report.events.len(), 220);
    assert_eq!(report.stream.unwrap().stores.len(), 1);

    let before = state.context_word(0x98).unwrap();
    let mut observed = 0;
    assert_eq!(
        state.store_context_word(0x4D5C0, 0x98, 0xDEAD, &mut |_| observed += 1),
        Err(ContextInitAccessError::StreamOwnedContextWord { offset: 0x98 })
    );
    assert_eq!(observed, 0);
    assert_eq!(state.context_word(0x98).unwrap(), before);
    assert_eq!(state.context().word(0x98).unwrap(), None);
}

#[test]
fn service_4d5c0_failure_retains_prefix_without_stream_or_clocks_and_retry_is_inert() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0x1000);
    let mut service = MockService::new(ServiceMode::Fail4D);
    let failure = state
        .construct_with_service(input(0), &mut allocator, &mut spu(), &mut service)
        .unwrap_err();
    assert_eq!(
        failure.error,
        ContextInitError::Service4D5C0("mock 4D5C0 failure")
    );
    assert!(format!("{failure}").contains("sound context service 4D5C0 failed"));
    assert_eq!(failure.prefix.events.len(), 217);
    assert_eq!(state.context_word(0xAC).unwrap(), None);
    assert_eq!(state.context_word(0xA8).unwrap(), None);
    assert_eq!(state.stream().context_98(), None);
    assert_eq!((service.calls_62, service.calls_4d), (1, 1));

    let cursor = allocator.state().cursor;
    let mut observed = 0;
    let retry = state
        .construct_with_service_observed(input(0), &mut allocator, &mut spu(), &mut service, |_| {
            observed += 1;
        })
        .unwrap_err();
    assert_eq!(retry.error, ContextInitError::AlreadyStarted);
    assert!(retry.prefix.events.is_empty());
    assert_eq!(observed, 0);
    assert_eq!(allocator.state().cursor, cursor);
    assert_eq!((service.calls_62, service.calls_4d), (1, 1));
}

#[test]
fn real_two_slot_cpu_spu_allocators_and_component_4d5c0_have_exact_chronology() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0x1000);
    let mut spu = spu();
    let mut service = MockService::new(ServiceMode::Component4D);
    let mut observed = Vec::new();
    let report = state
        .construct_with_service_observed(
            input(2),
            &mut allocator,
            &mut spu,
            &mut service,
            |event| observed.push(event),
        )
        .unwrap();
    assert_eq!(observed, report.events);
    assert_eq!(report.events.len(), 258);
    assert_eq!(state.context_word(0x98).unwrap(), Some(0x2750));
    assert_eq!(state.context().word(0x98).unwrap(), None);
    assert_eq!(state.context_word(0x38).unwrap(), Some(0x2050));
    assert_eq!(state.context_word(0x3C).unwrap(), Some(0x2050));
    assert_eq!(state.context_word(0x54).unwrap(), Some(0x303));
    assert_eq!(state.context_word(0xAC).unwrap(), Some(60));
    assert_eq!(state.context_word(0xA8).unwrap(), Some(0));
    assert_eq!(allocator.state().cursor, 0x128A0);
    assert_eq!(
        spu.snapshot(),
        SpuAllocatorSnapshot {
            min: 0x1010,
            max: 0x80000,
            cursor: 0x11010,
            limit: 0x80000,
        }
    );

    let allocation_callers: Vec<u32> = report
        .events
        .iter()
        .filter_map(|event| match event {
            ContextInitEvent::Allocator(SoundAllocatorEvent::Allocation { caller_pc, .. }) => {
                Some(*caller_pc)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        allocation_callers,
        [
            0x50124, 0x50180, 0x4D638, 0x4D6B8, 0x5000C, 0x50084, 0x50084
        ]
    );
    let spu_pcs: Vec<u32> = report
        .events
        .iter()
        .filter_map(|event| match event {
            ContextInitEvent::SpuAllocator(store) => Some(store.pc),
            _ => None,
        })
        .collect();
    assert_eq!(
        spu_pcs,
        [0x4C6A0, 0x4C6A8, 0x4C6B0, 0x4C6B8, 0x4C6E4, 0x4C6E4]
    );
    let stream_pcs: Vec<u32> = report
        .events
        .iter()
        .filter_map(|event| match event {
            ContextInitEvent::Stream(store) => Some(store.pc),
            _ => None,
        })
        .collect();
    assert_eq!(
        stream_pcs,
        [
            0x4FFF8, 0x5001C, 0x50044, 0x50054, 0x50064, 0x50074, 0x50088, 0x500B4, 0x500D8,
            0x50044, 0x50054, 0x50064, 0x50074, 0x50088, 0x500B4, 0x500D8,
        ]
    );
    let stream = report.stream.unwrap();
    assert_eq!(stream.completed_slots, 2);
    assert_eq!(stream.outcome, StreamInitOutcome::AllComplete);
    assert_eq!(state.stream().slots()[0].word(0x54).unwrap(), Some(0x2840));
    assert_eq!(state.stream().slots()[0].word(0x58).unwrap(), Some(0x1010));
    assert_eq!(state.stream().slots()[1].word(0x54).unwrap(), Some(0xA880));
    assert_eq!(state.stream().slots()[1].word(0x58).unwrap(), Some(0x9010));
    assert!(report.events.iter().any(|event| matches!(
        event,
        ContextInitEvent::Store(store)
            if store.pc == 0x50160 && store.target == ContextStoreTarget::GlobalContext
    )));
    eprintln!(
        "HP2B22_FULL events={} allocator_events={} spu_events={} stream_stores={} commands={}",
        report.events.len(),
        allocation_callers.len(),
        spu_pcs.len(),
        stream_pcs.len(),
        state.commands().len()
    );

    let parts = state.into_parts();
    assert_eq!(parts.stream_array, Some(0x2750));
    assert_eq!(parts.stream_slots.len(), 2);
    assert_eq!(parts.context.word(0x98).unwrap(), None);
    assert_eq!(parts.context.word(0xAC).unwrap(), Some(60));
}

#[test]
fn stream_early_null_is_normal_and_outer_clocks_are_still_written() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0u32.wrapping_sub(0x870));
    let mut service = MockService::new(ServiceMode::Noop);
    let report = state
        .construct_with_service(input(1), &mut allocator, &mut spu(), &mut service)
        .unwrap();
    assert_eq!(
        report.stream.unwrap().outcome,
        StreamInitOutcome::EarlyNull(StreamInitStage::SlotArray)
    );
    assert_eq!(state.context_word(0x98).unwrap(), Some(0));
    assert_eq!(state.context_word(0xAC).unwrap(), Some(60));
    assert_eq!(state.context_word(0xA8).unwrap(), Some(0));
}

#[test]
fn typed_stream_error_stops_clocks() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0x1000);
    let mut service = MockService::new(ServiceMode::Noop);
    let failure = state
        .construct_with_service(input(4097), &mut allocator, &mut spu(), &mut service)
        .unwrap_err();
    assert!(matches!(failure.error, ContextInitError::Stream(_)));
    assert_eq!(state.context_word(0x98).unwrap(), None);
    assert_eq!(state.context_word(0xAC).unwrap(), None);
    assert_eq!(state.context_word(0xA8).unwrap(), None);
}

#[test]
fn foreign_spu_descriptor_is_typed_before_4d5c0() {
    let mut state = ContextInitState::new();
    let mut allocator = allocator(0x1000);
    let mut bad_spu = SpuAllocator::new(SpuAllocatorInput {
        guest_base: 0x1234,
        snapshot: spu().snapshot(),
    });
    let mut service = MockService::new(ServiceMode::Noop);
    let failure = state
        .construct_with_service(input(0), &mut allocator, &mut bad_spu, &mut service)
        .unwrap_err();
    assert_eq!(
        failure.error,
        ContextInitError::SpuInitialize(SpuAllocatorError::ForeignDescriptor {
            expected: 0x1234,
            actual: 0x7D918,
        })
    );
    assert_eq!(service.calls_4d, 0);
}

#[test]
fn zero_old_cursor_1086c_returns_40_not_null() {
    let mut allocator = allocator(0);
    let mut spu = spu();
    let mut service = SoundInitStreamService::new(&mut allocator, &mut spu);
    assert_eq!(service.allocate_1086c(0x8000, 0x40).unwrap(), 0x40);
    assert_eq!(allocator.state().cursor, 0x8040);
}

#[test]
fn subword_stores_preserve_unknown_neighbors_and_stream_alias_guard() {
    let mut state = ContextInitState::new();
    state
        .construct_with_service(
            input(0),
            &mut allocator(0x1000),
            &mut spu(),
            &mut MockService::new(ServiceMode::Noop),
        )
        .unwrap();
    let mut stores = Vec::new();
    state
        .store_context_bits(0x4D6A4, 0x5A, 2, 0xFFFF3FFF, &mut |s| stores.push(s))
        .unwrap();
    assert_eq!(state.context().bits(0x5A, 2).unwrap(), Some(0x3FFF));
    assert_eq!(state.context_word(0x58).unwrap(), None);
    assert_eq!(state.context().bits(0x58, 2).unwrap(), None);
    let ContextInitEvent::Store(first) = stores[0] else {
        panic!("not store")
    };
    assert_eq!(
        (first.pc, first.width, first.previous, first.value),
        (0x4D6A4, 2, None, 0x3FFF)
    );
    state
        .store_context_bits(0x4D6A8, 0x58, 2, 0x3FFF, &mut |s| stores.push(s))
        .unwrap();
    assert_eq!(state.context_word(0x58).unwrap(), Some(0x3FFF3FFF));
    for (offset, width) in [(0x98, 1), (0x9A, 2), (0x98, 4)] {
        assert!(matches!(
            state.store_context_bits(0, offset, width, 0, &mut |_| panic!("alias store")),
            Err(ContextInitAccessError::StreamOwnedContextWord { .. })
        ));
    }
    for (offset, width) in [(0x59, 2), (0, 3), (0x170, 1), (u32::MAX, 4)] {
        assert!(
            state
                .store_context_bits(0, offset, width, 0, &mut |_| panic!("invalid store"))
                .is_err()
        );
    }
    assert_eq!(state.context_word(0x98).unwrap(), Some(0));
}

#[test]
fn misaligned_context_allocation_stops_before_first_store_and_global_publication() {
    let mut state = ContextInitState::new();
    let mut cpu = allocator(0x1001);
    let mut service = MockService::new(ServiceMode::Noop);
    let failure = state
        .construct_with_service(input(0), &mut cpu, &mut spu(), &mut service)
        .unwrap_err();
    assert_eq!(
        failure.error,
        ContextInitError::Access(ContextInitAccessError::MisalignedPointer {
            address: 0x10C1,
            width: 4
        })
    );
    assert_eq!(cpu.state().cursor, 0x1171);
    assert_eq!(state.global_context(), 0);
    assert!(state.context().words().iter().all(Option::is_none));
    assert_eq!((service.calls_62, service.calls_4d), (1, 0));
    assert_eq!(
        failure
            .prefix
            .events
            .iter()
            .filter(|e| matches!(e, ContextInitEvent::Allocator(_)))
            .count(),
        1
    );
    assert!(
        !failure
            .prefix
            .events
            .iter()
            .any(|e| matches!(e, ContextInitEvent::Store(_)))
    );
}
