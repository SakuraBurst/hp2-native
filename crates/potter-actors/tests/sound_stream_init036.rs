//! Focused source, ordering, partial-state and failure checks for A19.

#![allow(dead_code)]

#[path = "../src/sound_init.rs"]
mod sound_init;
#[path = "../src/sound_stream_init.rs"]
mod sound_stream_init;

use std::collections::VecDeque;

use sound_init::{SoundAllocatorState, SoundInitAllocator};
use sound_stream_init::{
    MAX_STREAM_SLOTS, SPU_ALLOCATOR_DESCRIPTOR, STREAM_SLOT_BYTES, STREAM_SLOT_WORDS,
    SoundInitStreamService, SoundInitStreamServiceError, StreamInitError, StreamInitOutcome,
    StreamInitService, StreamInitStage, StreamInitState, StreamSlot, StreamSpuAllocator,
    StreamStore, stream_array_request_bytes,
};

const CONTEXT: u32 = 0x1000;
const ARRAY: u32 = 0x2000;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Array(u32),
    Cpu(u32, u32),
    Spu(u32, u32),
}

#[derive(Default)]
struct MockService {
    calls: Vec<Call>,
    array: Option<Result<u32, &'static str>>,
    cpu: VecDeque<Result<u32, &'static str>>,
    spu: VecDeque<Result<u32, &'static str>>,
}

impl MockService {
    fn new(array: Result<u32, &'static str>) -> Self {
        Self {
            array: Some(array),
            ..Self::default()
        }
    }

    fn cpu(mut self, values: impl IntoIterator<Item = Result<u32, &'static str>>) -> Self {
        self.cpu = values.into_iter().collect();
        self
    }

    fn spu(mut self, values: impl IntoIterator<Item = Result<u32, &'static str>>) -> Self {
        self.spu = values.into_iter().collect();
        self
    }
}

impl StreamInitService for MockService {
    type Error = &'static str;

    fn allocate_107ec(&mut self, bytes: u32) -> Result<u32, Self::Error> {
        self.calls.push(Call::Array(bytes));
        self.array.take().unwrap()
    }

    fn allocate_1086c(&mut self, bytes: u32, alignment: u32) -> Result<u32, Self::Error> {
        self.calls.push(Call::Cpu(bytes, alignment));
        self.cpu.pop_front().unwrap()
    }

    fn allocate_4c6bc(&mut self, descriptor: u32, bytes: u32) -> Result<u32, Self::Error> {
        self.calls.push(Call::Spu(descriptor, bytes));
        self.spu.pop_front().unwrap()
    }
}

fn store(pc: u32, address: u32, value: u32) -> StreamStore {
    StreamStore {
        pc,
        address,
        width: 4,
        value,
    }
}

fn context_stores(array: u32) -> Vec<StreamStore> {
    vec![
        store(0x4FFF8, CONTEXT + 0x98, 0),
        store(0x5001C, CONTEXT + 0x98, array),
    ]
}

fn initial_slot_stores(base: u32, index: u32) -> Vec<StreamStore> {
    vec![
        store(0x50044, base + 4, index),
        store(0x50054, base + 8, 0),
        store(0x50064, base, 0),
        store(0x50074, base + 0x4C, 0x8000),
        store(0x50088, base + 0x50, 0x4000),
    ]
}

fn complete_slot_stores(base: u32, index: u32, cpu: u32, spu: u32) -> Vec<StreamStore> {
    let mut stores = initial_slot_stores(base, index);
    stores.push(store(0x500B4, base + 0x54, cpu));
    stores.push(store(0x500D8, base + 0x58, spu));
    stores
}

#[test]
fn raw_source_anchors_cover_calculation_calls_and_delay_slots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        (0x4FFD4, 0x8F820FFC),
        (0x4FFF4, 0x1240003C),
        (0x4FFF8, 0xAC400098),
        (0x4FFFC, 0x00122040),
        (0x50000, 0x00922021),
        (0x50004, 0x00042080),
        (0x50008, 0x00922021),
        (0x5000C, 0x0C0041FB),
        (0x50010, 0x000420C0),
        (0x50018, 0x10400033),
        (0x5001C, 0xAC620098),
        (0x50020, 0x12400031),
        (0x50044, 0xAC510004),
        (0x50054, 0xAC400008),
        (0x5005C, 0x34048000),
        (0x50064, 0xAC400000),
        (0x5006C, 0x24050040),
        (0x50074, 0xAC53004C),
        (0x50084, 0x0C00421B),
        (0x50088, 0xAC620050),
        (0x50090, 0x10600015),
        (0x50094, 0x34058000),
        (0x50098, 0x8F820FFC),
        (0x5009C, 0x3C040008),
        (0x500A0, 0x2484D918),
        (0x500B0, 0x0C0131AF),
        (0x500B4, 0xAC430054),
        (0x500BC, 0x1060000A),
        (0x500C0, 0x26310001),
        (0x500D8, 0xAC430058),
        (0x500DC, 0x0232102B),
        (0x500E0, 0x1440FFD3),
        (0x500E4, 0x26100068),
        (0x500FC, 0x03E00008),
        (0x50100, 0x27BD0028),
    ];
    let game = hp2_test_data::us_gam().unwrap();
    for (pc, expected_word) in expected {
        let offset = pc - 0xF800;
        let actual = u32::from_le_bytes(game[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected_word, "raw source word at {pc:#010x}");
    }
    eprintln!("HP2A019_RAW anchors={}", expected.len());
}

#[test]
fn count_zero_still_clears_context_in_branch_delay_slot() {
    let mut state = StreamInitState::new();
    let mut service = MockService::default();
    let report = state.construct(CONTEXT, 0, &mut service).unwrap();
    assert_eq!(report.completed_slots, 0);
    assert_eq!(report.outcome, StreamInitOutcome::AllComplete);
    assert_eq!(report.stores, vec![store(0x4FFF8, CONTEXT + 0x98, 0)]);
    assert_eq!(state.context_98(), Some(0));
    assert!(state.slots().is_empty());
    assert!(service.calls.is_empty());
}

#[test]
fn null_array_stores_returned_null_in_delay_slot_and_stops() {
    let mut state = StreamInitState::new();
    let mut service = MockService::new(Ok(0));
    let report = state.construct(CONTEXT, 2, &mut service).unwrap();
    assert_eq!(report.completed_slots, 0);
    assert_eq!(
        report.outcome,
        StreamInitOutcome::EarlyNull(StreamInitStage::SlotArray)
    );
    assert_eq!(report.stores, context_stores(0));
    assert_eq!(state.context_98(), Some(0));
    assert!(state.slots().is_empty());
    assert_eq!(service.calls, vec![Call::Array(2 * STREAM_SLOT_BYTES)]);
}

#[test]
fn null_cpu_returns_before_54_and_spu_call() {
    let mut state = StreamInitState::new();
    let mut service = MockService::new(Ok(ARRAY)).cpu([Ok(0)]);
    let report = state.construct(CONTEXT, 1, &mut service).unwrap();
    let mut expected = context_stores(ARRAY);
    expected.extend(initial_slot_stores(ARRAY, 0));
    assert_eq!(report.stores, expected);
    assert_eq!(report.completed_slots, 0);
    assert_eq!(
        report.outcome,
        StreamInitOutcome::EarlyNull(StreamInitStage::CpuBuffer { slot: 0 })
    );
    assert_eq!(state.slots()[0].word(0x54).unwrap(), None);
    assert_eq!(state.slots()[0].word(0x58).unwrap(), None);
    assert_eq!(
        service.calls,
        vec![Call::Array(0x68), Call::Cpu(0x8000, 0x40)]
    );
}

#[test]
fn null_spu_retains_54_delay_store_but_not_58() {
    let mut state = StreamInitState::new();
    let mut service = MockService::new(Ok(ARRAY)).cpu([Ok(0x3000)]).spu([Ok(0)]);
    let report = state.construct(CONTEXT, 1, &mut service).unwrap();
    let mut expected = context_stores(ARRAY);
    expected.extend(initial_slot_stores(ARRAY, 0));
    expected.push(store(0x500B4, ARRAY + 0x54, 0x3000));
    assert_eq!(report.stores, expected);
    assert_eq!(report.completed_slots, 0);
    assert_eq!(
        report.outcome,
        StreamInitOutcome::EarlyNull(StreamInitStage::SpuBuffer { slot: 0 })
    );
    assert_eq!(state.slots()[0].word(0x54).unwrap(), Some(0x3000));
    assert_eq!(state.slots()[0].word(0x58).unwrap(), None);
    assert_eq!(
        service.calls,
        vec![
            Call::Array(0x68),
            Call::Cpu(0x8000, 0x40),
            Call::Spu(SPU_ALLOCATOR_DESCRIPTOR, 0x8000),
        ]
    );
}

#[test]
fn two_slots_preserve_exact_order_arguments_and_unknown_words() {
    let mut state = StreamInitState::new();
    let mut service = MockService::new(Ok(ARRAY))
        .cpu([Ok(0x3000), Ok(0x5000)])
        .spu([Ok(0x4000), Ok(0x6000)]);
    let report = state.construct(CONTEXT, 2, &mut service).unwrap();
    let mut expected = context_stores(ARRAY);
    expected.extend(complete_slot_stores(ARRAY, 0, 0x3000, 0x4000));
    expected.extend(complete_slot_stores(
        ARRAY + STREAM_SLOT_BYTES,
        1,
        0x5000,
        0x6000,
    ));
    assert_eq!(report.stores, expected);
    assert_eq!(report.completed_slots, 2);
    assert_eq!(report.outcome, StreamInitOutcome::AllComplete);
    assert_eq!(
        service.calls,
        vec![
            Call::Array(0xD0),
            Call::Cpu(0x8000, 0x40),
            Call::Spu(0x7D918, 0x8000),
            Call::Cpu(0x8000, 0x40),
            Call::Spu(0x7D918, 0x8000),
        ]
    );
    let written = [0x00, 0x04, 0x08, 0x4C, 0x50, 0x54, 0x58];
    for (index, slot) in state.slots().iter().enumerate() {
        for word_index in 0..STREAM_SLOT_WORDS {
            let offset = u32::try_from(word_index * 4).unwrap();
            let known = slot.words()[word_index].is_some();
            assert_eq!(
                known,
                written.contains(&offset),
                "slot {index}, offset {offset:#x}"
            );
        }
        assert_eq!(slot.word(0x5C).unwrap(), None, "serial must stay unknown");
        assert_eq!(slot.word(0x04).unwrap(), Some(index as u32));
    }
    eprintln!(
        "HP2A019_FULL slots={} stores={} calls={}",
        report.completed_slots,
        report.stores.len(),
        service.calls.len()
    );
}

#[test]
fn array_service_failure_retains_only_the_initial_clear() {
    let mut state = StreamInitState::new();
    let mut service = MockService::new(Err("array failure"));
    let failure = state.construct(CONTEXT, 1, &mut service).unwrap_err();
    assert_eq!(
        failure.error,
        StreamInitError::Service {
            stage: StreamInitStage::SlotArray,
            source: "array failure",
        }
    );
    assert_eq!(failure.prefix.completed_slots, 0);
    assert_eq!(
        failure.prefix.stores,
        vec![store(0x4FFF8, CONTEXT + 0x98, 0)]
    );
    assert_eq!(state.context_98(), Some(0));
    assert!(state.slots().is_empty());
}

#[test]
fn cpu_failure_after_one_slot_retains_prefix_and_does_not_write_54() {
    let mut state = StreamInitState::new();
    let mut service = MockService::new(Ok(ARRAY))
        .cpu([Ok(0x3000), Err("cpu failure")])
        .spu([Ok(0x4000)]);
    let failure = state.construct(CONTEXT, 2, &mut service).unwrap_err();
    let mut expected = context_stores(ARRAY);
    expected.extend(complete_slot_stores(ARRAY, 0, 0x3000, 0x4000));
    expected.extend(initial_slot_stores(ARRAY + 0x68, 1));
    assert_eq!(failure.prefix.stores, expected);
    assert_eq!(failure.prefix.completed_slots, 1);
    assert_eq!(
        failure.error,
        StreamInitError::Service {
            stage: StreamInitStage::CpuBuffer { slot: 1 },
            source: "cpu failure",
        }
    );
    assert_eq!(state.slots()[0].word(0x58).unwrap(), Some(0x4000));
    assert_eq!(state.slots()[1].word(0x50).unwrap(), Some(0x4000));
    assert_eq!(state.slots()[1].word(0x54).unwrap(), None);
    assert_eq!(state.slots()[1].word(0x58).unwrap(), None);
    assert_eq!(state.slots()[1].word(0x5C).unwrap(), None);
}

#[test]
fn spu_failure_after_one_slot_retains_54_and_no_fake_completion() {
    let mut state = StreamInitState::new();
    let mut service = MockService::new(Ok(ARRAY))
        .cpu([Ok(0x3000), Ok(0x5000)])
        .spu([Ok(0x4000), Err("spu failure")]);
    let failure = state.construct(CONTEXT, 2, &mut service).unwrap_err();
    let mut expected = context_stores(ARRAY);
    expected.extend(complete_slot_stores(ARRAY, 0, 0x3000, 0x4000));
    expected.extend(initial_slot_stores(ARRAY + 0x68, 1));
    expected.push(store(0x500B4, ARRAY + 0x68 + 0x54, 0x5000));
    assert_eq!(failure.prefix.stores, expected);
    assert_eq!(failure.prefix.completed_slots, 1);
    assert_eq!(
        failure.error,
        StreamInitError::Service {
            stage: StreamInitStage::SpuBuffer { slot: 1 },
            source: "spu failure",
        }
    );
    assert_eq!(state.slots()[1].word(0x54).unwrap(), Some(0x5000));
    assert_eq!(state.slots()[1].word(0x58).unwrap(), None);
}

#[test]
fn wrapping_request_survives_host_bound_error_without_allocation() {
    assert_eq!(stream_array_request_bytes(u32::MAX), 0xFFFF_FF98);
    assert_eq!(stream_array_request_bytes(0x0400_0000), 0xA000_0000);
    let mut state = StreamInitState::new();
    let mut service = MockService::default();
    let failure = state
        .construct(CONTEXT, u32::MAX, &mut service)
        .unwrap_err();
    assert_eq!(
        failure.error,
        StreamInitError::CountLimitExceeded {
            count: u32::MAX,
            maximum: MAX_STREAM_SLOTS,
            requested_bytes: 0xFFFF_FF98,
        }
    );
    assert!(failure.prefix.stores.is_empty());
    assert_eq!(state.context_98(), None);
    assert!(service.calls.is_empty());
}

#[derive(Default)]
struct SpuStub {
    calls: Vec<Call>,
    results: VecDeque<Result<u32, &'static str>>,
}

impl StreamSpuAllocator for SpuStub {
    type Error = &'static str;

    fn allocate_4c6bc(&mut self, descriptor: u32, bytes: u32) -> Result<u32, Self::Error> {
        self.calls.push(Call::Spu(descriptor, bytes));
        self.results.pop_front().unwrap()
    }
}

#[test]
fn real_sound_allocator_adapter_preserves_1086c_alignment_and_cursor_requests() {
    let mut allocator = SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: u32::MAX,
        cursor: 0x1004,
    });
    let mut spu = SpuStub {
        results: [Ok(0x4000), Ok(0x6000)].into_iter().collect(),
        ..SpuStub::default()
    };
    let mut state = StreamInitState::new();
    let report = {
        let mut service = SoundInitStreamService::new(&mut allocator, &mut spu);
        state.construct(CONTEXT, 2, &mut service).unwrap()
    };
    assert_eq!(report.outcome, StreamInitOutcome::AllComplete);
    assert_eq!(state.context_98(), Some(0x1004));
    assert_eq!(state.slots()[0].word(0x54).unwrap(), Some(0x1100));
    assert_eq!(state.slots()[1].word(0x54).unwrap(), Some(0x9140));
    assert_eq!(state.slots()[0].word(0x58).unwrap(), Some(0x4000));
    assert_eq!(state.slots()[1].word(0x58).unwrap(), Some(0x6000));
    assert_eq!(allocator.state().cursor, 0x11154);
    assert_eq!(
        spu.calls,
        vec![Call::Spu(0x7D918, 0x8000), Call::Spu(0x7D918, 0x8000),]
    );

    let mut aligned_allocator = SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: u32::MAX,
        cursor: 0x1000,
    });
    let mut aligned_spu = SpuStub::default();
    {
        let mut aligned_service =
            SoundInitStreamService::new(&mut aligned_allocator, &mut aligned_spu);
        assert_eq!(
            aligned_service.allocate_1086c(0x8000, 0x40).unwrap(),
            0x1040,
            "1086C advances to the next boundary even when already aligned"
        );
        assert_eq!(
            aligned_service.allocate_1086c(0x8000, 3).unwrap_err(),
            SoundInitStreamServiceError::UnsupportedAlignment { alignment: 3 }
        );
    }
    assert_eq!(aligned_allocator.state().cursor, 0x9040);
}

#[test]
fn slot_payload_can_be_moved_without_a_second_mutable_owner() {
    let mut state = StreamInitState::new();
    let mut service = MockService::new(Ok(ARRAY))
        .cpu([Ok(0x3000)])
        .spu([Ok(0x4000)]);
    state.construct(CONTEXT, 1, &mut service).unwrap();
    let (context_98, slots): (Option<u32>, Vec<StreamSlot>) = state.into_parts();
    assert_eq!(context_98, Some(ARRAY));
    assert_eq!(slots.len(), 1);
    assert_eq!(slots[0].word(0x58).unwrap(), Some(0x4000));
    assert_eq!(
        slots[0].word(0x68).unwrap_err(),
        StreamInitError::InvalidSlotOffset { offset: 0x68 }
    );
}

#[test]
fn observed_constructor_interleaves_real_allocator_and_partial_spu_prefix() {
    use sound_init::SoundAllocatorEvent;
    use std::cell::RefCell;

    #[derive(Debug, PartialEq, Eq)]
    enum Event {
        Store(StreamStore),
        Allocate {
            caller: u32,
            bytes: u32,
            returned: u32,
        },
        Spu {
            descriptor: u32,
            bytes: u32,
        },
    }
    struct ObservedSpu<'a> {
        events: &'a RefCell<Vec<Event>>,
        fail: bool,
    }
    impl StreamSpuAllocator for ObservedSpu<'_> {
        type Error = &'static str;
        fn allocate_4c6bc(&mut self, descriptor: u32, bytes: u32) -> Result<u32, Self::Error> {
            self.events
                .borrow_mut()
                .push(Event::Spu { descriptor, bytes });
            if self.fail {
                Err("unavailable")
            } else {
                Ok(0x101000)
            }
        }
    }
    for fail in [false, true] {
        let events = RefCell::new(Vec::new());
        let mut allocator = SoundInitAllocator::new(SoundAllocatorState {
            min: 0x1000,
            max: 0x20000,
            cursor: 0x1000,
        });
        let mut spu = ObservedSpu {
            events: &events,
            fail,
        };
        let mut allocation_observer = |event| match event {
            SoundAllocatorEvent::Allocation {
                caller_pc,
                requested_bytes,
                returned_cursor,
                ..
            } => events.borrow_mut().push(Event::Allocate {
                caller: caller_pc,
                bytes: requested_bytes,
                returned: returned_cursor,
            }),
            other => panic!("unexpected allocator event {other:?}"),
        };
        let mut state = StreamInitState::new();
        let result = {
            let mut service = SoundInitStreamService::new_observed(
                &mut allocator,
                &mut spu,
                &mut allocation_observer,
            );
            state.construct_observed(CONTEXT, 1, &mut service, |store| {
                events.borrow_mut().push(Event::Store(store))
            })
        };
        let mut expected = vec![
            Event::Store(store(0x4FFF8, CONTEXT + 0x98, 0)),
            Event::Allocate {
                caller: 0x5000C,
                bytes: 0x68,
                returned: 0x1000,
            },
            Event::Store(store(0x5001C, CONTEXT + 0x98, 0x1000)),
        ];
        expected.extend(initial_slot_stores(0x1000, 0).into_iter().map(Event::Store));
        expected.push(Event::Allocate {
            caller: 0x50084,
            bytes: 0x8040,
            returned: 0x1068,
        });
        expected.push(Event::Store(store(0x500B4, 0x1054, 0x1080)));
        expected.push(Event::Spu {
            descriptor: 0x7D918,
            bytes: 0x8000,
        });
        if fail {
            let failure = result.unwrap_err();
            assert_eq!(failure.prefix.stores.len(), 8);
            assert_eq!(state.slots()[0].word(0x58).unwrap(), None);
        } else {
            assert_eq!(result.unwrap().completed_slots, 1);
            expected.push(Event::Store(store(0x500D8, 0x1058, 0x101000)));
        }
        assert_eq!(*events.borrow(), expected);
        assert_eq!(allocator.state().cursor, 0x90A8);
    }
}

#[test]
fn invalid_context_and_array_preserve_exact_completed_prefix() {
    for base in [0, CONTEXT + 1] {
        let mut state = StreamInitState::new();
        let mut service = MockService::default();
        let failure = state.construct(base, 0, &mut service).unwrap_err();
        let expected = if base == 0 {
            StreamInitError::NullContext { pc: 0x4FFF8 }
        } else {
            StreamInitError::MisalignedStore {
                pc: 0x4FFF8,
                address: base + 0x98,
            }
        };
        assert_eq!(failure.error, expected);
        assert!(failure.prefix.stores.is_empty());
        assert_eq!(state.context_98(), None);
        assert!(service.calls.is_empty());
        assert_eq!(
            state.construct(CONTEXT, 0, &mut service).unwrap_err().error,
            StreamInitError::AlreadyStarted
        );
    }
    let mut state = StreamInitState::new();
    let mut service = MockService::new(Ok(ARRAY + 1));
    let failure = state.construct(CONTEXT, 2, &mut service).unwrap_err();
    assert_eq!(
        failure.error,
        StreamInitError::MisalignedStore {
            pc: 0x50044,
            address: ARRAY + 5
        }
    );
    assert_eq!(failure.prefix.stores, context_stores(ARRAY + 1));
    assert_eq!(failure.prefix.completed_slots, 0);
    assert_eq!(state.context_98(), Some(ARRAY + 1));
    assert_eq!(state.slots().len(), 2);
    assert!(
        state
            .slots()
            .iter()
            .all(|slot| slot.words().iter().all(Option::is_none))
    );
    assert_eq!(service.calls, vec![Call::Array(0xD0)]);
}
