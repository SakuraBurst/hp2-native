//! Focused source anchors, valid-bit, list and failure-prefix checks for `4D5C0`.

#![allow(dead_code)]

#[path = "../src/sound_init.rs"]
mod sound_init;
#[path = "../src/sound_voice_init.rs"]
mod sound_voice_init;

use hp2_potter_actors::sound_context_init;

use sound_init::{SoundAllocatorEvent, SoundAllocatorState, SoundInitAllocator};
use sound_voice_init::{
    COMMAND_COUNT, ContextAccess, SoundVoiceInit, VoiceInitError, VoiceInitEvent, VoiceInitService,
    VoiceInitStore, VoiceInitStoreTarget, VoiceServiceCall, VoiceServicePayload,
};

const CONTEXT: u32 = 0x1000;
const CONTEXT_BYTES: usize = 0x170;

struct MockContext {
    bytes: [Option<u8>; CONTEXT_BYTES],
    fail_pc: Option<u32>,
}

impl Default for MockContext {
    fn default() -> Self {
        Self {
            bytes: [None; CONTEXT_BYTES],
            fail_pc: None,
        }
    }
}

impl MockContext {
    fn word(&self, offset: usize) -> Option<u32> {
        let bytes = self.bytes.get(offset..offset + 4)?;
        let mut raw = [0u8; 4];
        for (index, byte) in bytes.iter().enumerate() {
            raw[index] = (*byte)?;
        }
        Some(u32::from_le_bytes(raw))
    }
}

impl ContextAccess for MockContext {
    type Error = &'static str;

    fn context_base(&self) -> u32 {
        CONTEXT
    }

    fn read_word(&self, offset: u32) -> Result<Option<u32>, Self::Error> {
        Ok(self.word(offset as usize))
    }

    fn store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(VoiceInitEvent),
    ) -> Result<(), Self::Error> {
        if self.fail_pc == Some(pc) {
            return Err("context store failure");
        }
        let offset = offset as usize;
        let previous = self.word(offset);
        for index in 0..usize::from(width) {
            self.bytes[offset + index] = Some((value >> (index * 8)) as u8);
        }
        observe(VoiceInitEvent::Store(VoiceInitStore {
            pc,
            target: VoiceInitStoreTarget::Context {
                offset: offset as u32,
            },
            address: CONTEXT.wrapping_add(offset as u32),
            width,
            previous,
            value,
        }));
        Ok(())
    }
}

#[derive(Default)]
struct MockService {
    calls: Vec<VoiceServiceCall>,
    payload_shapes: Vec<(usize, usize)>,
    fail_at: Option<usize>,
}

impl VoiceInitService for MockService {
    type Error = &'static str;

    fn call(
        &mut self,
        call: VoiceServiceCall,
        payload: VoiceServicePayload<'_>,
    ) -> Result<(), Self::Error> {
        let index = self.calls.len();
        self.calls.push(call);
        self.payload_shapes
            .push((payload.voices().len(), payload.commands().len()));
        if self.fail_at == Some(index) {
            Err("hardware failure")
        } else {
            Ok(())
        }
    }
}

fn allocator(cursor: u32) -> SoundInitAllocator {
    SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: u32::MAX,
        cursor,
    })
}

fn stores(events: &[VoiceInitEvent]) -> Vec<VoiceInitStore> {
    events
        .iter()
        .filter_map(|event| match event {
            VoiceInitEvent::Store(store) => Some(*store),
            _ => None,
        })
        .collect()
}

fn allocation_events(events: &[VoiceInitEvent]) -> Vec<(u32, u32, u32)> {
    events
        .iter()
        .filter_map(|event| match event {
            VoiceInitEvent::Allocator(SoundAllocatorEvent::Allocation {
                caller_pc,
                requested_bytes,
                returned_cursor,
                ..
            }) => Some((*caller_pc, *requested_bytes, *returned_cursor)),
            _ => None,
        })
        .collect()
}

#[test]
fn raw_source_anchors_cover_arguments_widths_loops_and_delay_slots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        (0x4D5E8, 0x8CB30000),
        (0x4D5F0, 0x0C01993B),
        (0x4D5F4, 0x34A5FFFF),
        (0x4D5F8, 0x0C0183AF),
        (0x4D5FC, 0x00002021),
        (0x4D604, 0xAE400000),
        (0x4D608, 0xAE400004),
        (0x4D60C, 0xAE400040),
        (0x4D610, 0xAE40000C),
        (0x4D614, 0xAE400008),
        (0x4D618, 0xAE400014),
        (0x4D61C, 0xAE400010),
        (0x4D620, 0xAE40001C),
        (0x4D624, 0xAE400018),
        (0x4D638, 0x0C0041FB),
        (0x4D63C, 0x00042080),
        (0x4D640, 0x1A600015),
        (0x4D644, 0x26440054),
        (0x4D658, 0x26040014),
        (0x4D65C, 0x02351004),
        (0x4D660, 0xAE000008),
        (0x4D664, 0xAE11000C),
        (0x4D668, 0xAE020014),
        (0x4D66C, 0x0C019A5B),
        (0x4D670, 0xAE140018),
        (0x4D678, 0x26450008),
        (0x4D67C, 0x0C0134A0),
        (0x4D680, 0xAE000018),
        (0x4D688, 0x0233102A),
        (0x4D68C, 0x1440FFF2),
        (0x4D690, 0x26100054),
        (0x4D69C, 0xAE420054),
        (0x4D6A4, 0xA642005A),
        (0x4D6A8, 0xA6420058),
        (0x4D6AC, 0xAE40006C),
        (0x4D6B0, 0x0C019853),
        (0x4D6B4, 0xAE400068),
        (0x4D6B8, 0x0C0041FB),
        (0x4D6BC, 0x24040700),
        (0x4D6D4, 0xAE450038),
        (0x4D6D8, 0xAE45003C),
        (0x4D6DC, 0xAE400034),
        (0x4D6E0, 0xAE400030),
        (0x4D6E8, 0xAC600018),
        (0x4D6EC, 0x12260002),
        (0x4D6F0, 0xAC600004),
        (0x4D6F4, 0x00441021),
        (0x4D6F8, 0xAC620000),
        (0x4D704, 0x2A220040),
        (0x4D708, 0x1440FFF6),
        (0x4D70C, 0x2484001C),
        (0x4D714, 0x0C0197E7),
        (0x4D718, 0x00802821),
        (0x4D71C, 0x0C0199EF),
        (0x4D720, 0x24040001),
        (0x4D724, 0x0C019B57),
        (0x4D728, 0x24040001),
        (0x4D734, 0x0C0131CE),
        (0x4D738, 0x24050001),
        (0x4D744, 0x0C019693),
        (0x4D748, 0xAE42007C),
        (0x4D754, 0x0C0199B3),
        (0x4D758, 0xAE40007C),
        (0x4D75C, 0xAE400020),
        (0x4D760, 0xAE400024),
        (0x4D764, 0xAE400028),
        (0x4D768, 0xAE40002C),
        (0x4D788, 0x03E00008),
        (0x4D78C, 0x27BD0030),
        (0x4D280, 0x8CA20000),
        (0x4D284, 0xAC850004),
        (0x4D288, 0xAC820000),
        (0x4D294, 0x10400002),
        (0x4D29C, 0xAC440004),
        (0x4D2A4, 0xACA40000),
    ];
    let game = hp2_test_data::us_gam().unwrap();
    for (pc, expected_word) in expected {
        let offset = pc - 0xF800;
        let actual = u32::from_le_bytes(game[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected_word, "raw source word at {pc:#010x}");
    }
    eprintln!("HP2SVI_RAW anchors={}", expected.len());
}

#[test]
fn success_constructs_24_voices_and_64_circular_commands() {
    let mut context = MockContext::default();
    let mut allocator = allocator(0x2000);
    let mut service = MockService::default();
    let report = SoundVoiceInit::construct(&mut context, 24, &mut allocator, &mut service).unwrap();
    assert_eq!(report.voice_base, 0x2000);
    assert_eq!(report.command_base, 0x27E0);
    assert_eq!(report.state.voices().len(), 24);
    assert_eq!(report.state.commands().len(), COMMAND_COUNT);
    assert_eq!(
        report.state.available(),
        &(0..24).rev().collect::<Vec<usize>>()
    );
    for (index, voice) in report.state.voices().iter().enumerate() {
        let base = 0x2000 + index as u32 * 0x54;
        assert_eq!(voice.guest_base(), base);
        assert_eq!(voice.word(8), Some(Some(0)));
        assert_eq!(voice.word(0x0C), Some(Some(index as u32)));
        assert_eq!(voice.word(0x14), Some(Some(1 << index)));
        assert_eq!(voice.word(0x18), Some(Some(0)));
        assert_eq!(
            voice.word(0x10),
            Some(None),
            "unwritten word must stay unknown"
        );
        let next = if index == 0 { 0 } else { base - 0x54 };
        let previous = if index == 23 {
            CONTEXT + 8
        } else {
            base + 0x54
        };
        assert_eq!(voice.word(0), Some(Some(next)));
        assert_eq!(voice.word(4), Some(Some(previous)));
    }
    for (index, command) in report.state.commands().iter().enumerate() {
        assert_eq!(command.word(0x18), Some(Some(0)));
        assert_eq!(command.word(4), Some(Some(0)));
        let expected_next = if index == 63 {
            report.command_base
        } else {
            report.state.commands()[index + 1].guest_base()
        };
        assert_eq!(command.word(0), Some(Some(expected_next)));
        assert_eq!(command.word(8), Some(None));
    }
    assert_eq!(context.word(0x38), Some(report.command_base));
    assert_eq!(context.word(0x3C), Some(report.command_base));
    assert_eq!(context.word(0x54), Some(0x303));
    assert_eq!(context.word(0x58), Some(0x3FFF3FFF));
    assert_eq!(context.word(0x7C), Some(0));
    assert_eq!(service.calls.len(), 33);
    assert_eq!(service.payload_shapes[2], (1, 0));
    assert_eq!(service.payload_shapes[26], (24, 0));
    assert_eq!(service.payload_shapes[27], (24, 64));
    assert_eq!(
        allocation_events(&report.events),
        vec![(0x4D638, 24 * 0x54, 0x2000), (0x4D6B8, 0x700, 0x27E0)]
    );
    assert_eq!(stores(&report.events).len(), 431);
    eprintln!(
        "HP2SVI_FULL voices=24 commands=64 stores={} calls={}",
        stores(&report.events).len(),
        service.calls.len()
    );
}

#[test]
fn zero_and_negative_counts_allocate_then_skip_voice_loop() {
    for (count, bytes) in [(0, 0), (u32::MAX, 0xFFFF_FFAC)] {
        let mut context = MockContext::default();
        let mut allocator = allocator(0x2000);
        let mut service = MockService::default();
        let report =
            SoundVoiceInit::construct(&mut context, count, &mut allocator, &mut service).unwrap();
        assert!(report.state.voices().is_empty());
        assert_eq!(report.state.commands().len(), 64);
        assert_eq!(
            allocation_events(&report.events)[0],
            (0x4D638, bytes, 0x2000)
        );
        assert!(
            !service
                .calls
                .iter()
                .any(|call| matches!(call, VoiceServiceCall::Voice6696C { .. }))
        );
        assert_eq!(context.word(0x54), Some(0x303));
    }
}

#[test]
fn null_voice_retains_initial_stores_and_allocation_without_fake_success() {
    let mut context = MockContext::default();
    let mut allocator = allocator(0);
    let mut service = MockService::default();
    let failure =
        SoundVoiceInit::construct(&mut context, 24, &mut allocator, &mut service).unwrap_err();
    assert_eq!(failure.error, VoiceInitError::NullVoiceAllocation);
    assert!(failure.state.voices().is_empty());
    assert!(failure.state.commands().is_empty());
    assert_eq!(stores(&failure.prefix.events).len(), 9);
    assert_eq!(
        allocation_events(&failure.prefix.events),
        vec![(0x4D638, 24 * 0x54, 0)]
    );
    assert_eq!(service.calls.len(), 2);
    assert_eq!(context.word(0x54), None);
}

#[test]
fn null_command_retains_voice_descriptor_and_four_context_stores() {
    let mut context = MockContext::default();
    let mut allocator = allocator(0xFFFF_FFAC);
    let mut service = MockService::default();
    let failure =
        SoundVoiceInit::construct(&mut context, 1, &mut allocator, &mut service).unwrap_err();
    assert_eq!(failure.error, VoiceInitError::NullCommandAllocation);
    assert_eq!(failure.state.voices().len(), 1);
    assert!(failure.state.commands().is_empty());
    assert_eq!(context.word(0x38), Some(0));
    assert_eq!(context.word(0x3C), Some(0));
    assert_eq!(context.word(0x34), Some(0));
    assert_eq!(context.word(0x30), Some(0));
    let completed = stores(&failure.prefix.events);
    assert_eq!(
        completed
            .iter()
            .rev()
            .take(4)
            .rev()
            .map(|store| store.pc)
            .collect::<Vec<_>>(),
        vec![0x4D6D4, 0x4D6D8, 0x4D6DC, 0x4D6E0]
    );
    assert!(
        !completed
            .iter()
            .any(|store| matches!(store.target, VoiceInitStoreTarget::Command { .. }))
    );
    assert_eq!(allocation_events(&failure.prefix.events).len(), 2);
}

#[test]
fn service_failures_preserve_three_distinct_source_prefixes() {
    let mut voice_context = MockContext::default();
    let mut voice_allocator = allocator(0x2000);
    let mut voice_service = MockService {
        fail_at: Some(2),
        ..MockService::default()
    };
    let failure = SoundVoiceInit::construct(
        &mut voice_context,
        1,
        &mut voice_allocator,
        &mut voice_service,
    )
    .unwrap_err();
    assert!(matches!(
        failure.error,
        VoiceInitError::Service {
            call: VoiceServiceCall::Voice6696C { index: 0, .. },
            source: "hardware failure"
        }
    ));
    assert_eq!(failure.state.voices()[0].word(0x18), Some(Some(0x3FFFF)));
    assert_eq!(failure.state.voices()[0].word(0), Some(None));
    assert_eq!(voice_context.word(8), Some(0));

    let mut descriptor_context = MockContext::default();
    let mut descriptor_allocator = allocator(0x2000);
    let mut descriptor_service = MockService {
        fail_at: Some(2),
        ..MockService::default()
    };
    let failure = SoundVoiceInit::construct(
        &mut descriptor_context,
        0,
        &mut descriptor_allocator,
        &mut descriptor_service,
    )
    .unwrap_err();
    assert!(matches!(
        failure.error,
        VoiceInitError::Service {
            call: VoiceServiceCall::Init6614C { .. },
            ..
        }
    ));
    assert_eq!(descriptor_context.word(0x58), Some(0x3FFF3FFF));
    assert_eq!(descriptor_context.word(0x68), Some(0));
    assert_eq!(allocation_events(&failure.prefix.events).len(), 1);

    let mut external_context = MockContext::default();
    let mut external_allocator = allocator(0x2000);
    let mut external_service = MockService {
        fail_at: Some(6),
        ..MockService::default()
    };
    let failure = SoundVoiceInit::construct(
        &mut external_context,
        0,
        &mut external_allocator,
        &mut external_service,
    )
    .unwrap_err();
    assert_eq!(
        failure.error,
        VoiceInitError::Service {
            call: VoiceServiceCall::Descriptor4C738 {
                descriptor: 0x7D918,
                argument: 1
            },
            source: "hardware failure",
        }
    );
    assert_eq!(failure.state.commands().len(), 64);
    assert_eq!(external_context.word(0x7C), None);
    assert_eq!(external_context.word(0x20), None);
    assert_eq!(external_context.word(0x24), None);
}

#[test]
fn halfword_failure_keeps_first_store_and_other_half_unknown() {
    let mut context = MockContext {
        fail_pc: Some(0x4D6A8),
        ..MockContext::default()
    };
    let mut allocator = allocator(0x2000);
    let mut service = MockService::default();
    let failure =
        SoundVoiceInit::construct(&mut context, 0, &mut allocator, &mut service).unwrap_err();
    assert_eq!(
        failure.error,
        VoiceInitError::Context("context store failure")
    );
    assert_eq!(context.bytes[0x5A], Some(0xFF));
    assert_eq!(context.bytes[0x5B], Some(0x3F));
    assert_eq!(context.bytes[0x58], None);
    assert_eq!(context.bytes[0x59], None);
    assert_eq!(context.word(0x58), None);
    assert!(
        !service
            .calls
            .iter()
            .any(|call| matches!(call, VoiceServiceCall::Init6614C { .. }))
    );
    let halfword_stores: Vec<_> = stores(&failure.prefix.events)
        .into_iter()
        .filter(|store| store.width == 2)
        .collect();
    assert_eq!(halfword_stores.len(), 1);
    assert_eq!(halfword_stores[0].pc, 0x4D6A4);
}

#[test]
fn delay_store_and_intrusive_helper_observer_chronology_is_exact() {
    let mut context = MockContext::default();
    let mut allocator = allocator(0x2000);
    let mut service = MockService::default();
    let report = SoundVoiceInit::construct(&mut context, 2, &mut allocator, &mut service).unwrap();
    let events = &report.events;
    let voice_call = events
        .iter()
        .position(|event| {
            *event
                == VoiceInitEvent::Service(VoiceServiceCall::Voice6696C {
                    index: 0,
                    address: 0x2014,
                })
        })
        .unwrap();
    assert_eq!(
        events[voice_call - 1],
        VoiceInitEvent::Store(VoiceInitStore {
            pc: 0x4D670,
            target: VoiceInitStoreTarget::Voice {
                index: 0,
                offset: 0x18
            },
            address: 0x2018,
            width: 4,
            previous: None,
            value: 0x3FFFF,
        })
    );
    let pcs: Vec<u32> = events[voice_call + 1..voice_call + 5]
        .iter()
        .filter_map(|event| match event {
            VoiceInitEvent::Store(store) => Some(store.pc),
            _ => None,
        })
        .collect();
    assert_eq!(pcs, vec![0x4D680, 0x4D284, 0x4D288, 0x4D2A4]);
    let second_old_prev = events
        .iter()
        .position(|event| {
            matches!(
                event,
                VoiceInitEvent::Store(VoiceInitStore {
                    pc: 0x4D29C,
                    target: VoiceInitStoreTarget::Voice {
                        index: 0,
                        offset: 4
                    },
                    value: 0x2054,
                    ..
                })
            )
        })
        .unwrap();
    assert!(second_old_prev > voice_call);

    let mask_store = events
        .iter()
        .position(|event| {
            matches!(
                event,
                VoiceInitEvent::Store(VoiceInitStore {
                    pc: 0x4D748,
                    value: 0x1F,
                    ..
                })
            )
        })
        .unwrap();
    assert!(matches!(
        events[mask_store + 1],
        VoiceInitEvent::Service(VoiceServiceCall::Mask65A4C { value: 0x1F, .. })
    ));
    let clear_store = events
        .iter()
        .position(|event| {
            matches!(
                event,
                VoiceInitEvent::Store(VoiceInitStore {
                    pc: 0x4D758,
                    value: 0,
                    ..
                })
            )
        })
        .unwrap();
    assert_eq!(
        events[clear_store + 1],
        VoiceInitEvent::Service(VoiceServiceCall::Callback666CC { callback: 0x4CA2C })
    );
    assert_eq!(
        stores(events)
            .iter()
            .rev()
            .take(4)
            .map(|store| store.pc)
            .collect::<Vec<_>>(),
        vec![0x4D768, 0x4D764, 0x4D760, 0x4D75C]
    );
}

#[test]
fn null_voice_allocation_is_not_dereferenced_for_nonpositive_count() {
    for count in [0u32, 0x8000_0000] {
        let mut context = MockContext::default();
        let mut allocator = allocator(0);
        let mut service = MockService::default();
        // The zero voice allocation is skipped. The second allocation also returns zero;
        // its four context stores must complete before the null command-block access fails.
        let failure = SoundVoiceInit::construct(&mut context, count, &mut allocator, &mut service)
            .unwrap_err();
        assert!(matches!(
            failure.error,
            VoiceInitError::NullCommandAllocation
        ));
        assert!(failure.state.voices().is_empty());
        assert_eq!(context.word(0x54), Some(0x303));
        assert_eq!(context.word(0x30), Some(0));
        assert_eq!(context.word(0x38), Some(0));
        assert_eq!(allocation_events(&failure.prefix.events).len(), 2);
    }
}

#[test]
fn observed_calls_are_reported_before_service_and_error_prefix_matches() {
    use std::cell::RefCell;
    let order = RefCell::new(Vec::new());
    struct Failing<'a>(&'a RefCell<Vec<&'static str>>);
    impl VoiceInitService for Failing<'_> {
        type Error = &'static str;
        fn call(
            &mut self,
            _: VoiceServiceCall,
            _: VoiceServicePayload<'_>,
        ) -> Result<(), Self::Error> {
            self.0.borrow_mut().push("called");
            Err("injected")
        }
    }
    let mut observed = Vec::new();
    let result = SoundVoiceInit::construct_observed(
        &mut MockContext::default(),
        24,
        &mut allocator(0x1000),
        &mut Failing(&order),
        |event| {
            order.borrow_mut().push("observed");
            observed.push(event);
        },
    )
    .unwrap_err();
    assert_eq!(*order.borrow(), ["observed", "called"]);
    assert_eq!(result.prefix.events, observed);
}

#[test]
fn sdk_reads_can_write_subwords_into_same_payload_before_failure() {
    struct ReadService;
    impl VoiceInitService for ReadService {
        type Error = &'static str;
        fn call(
            &mut self,
            call: VoiceServiceCall,
            mut payload: VoiceServicePayload<'_>,
        ) -> Result<(), Self::Error> {
            if let VoiceServiceCall::Voice6696C { index, .. } = call {
                assert_eq!(index, 0);
                assert_eq!(payload.voices()[0].word(0x1C), Some(None));
                payload
                    .store_voice(index, 0x66BA0, 0x1C, 2, 0x1234)
                    .unwrap();
                assert_eq!(payload.voices()[0].word(0x1C), Some(None));
                assert_eq!(payload.voices()[0].bits(0x1C, 2), Some(Some(0x1234)));
                assert_eq!(payload.voices()[0].bits(0x1E, 2), Some(None));
                payload
                    .store_voice(index, 0x66BC0, 0x1E, 2, 0x5678)
                    .unwrap();
                assert_eq!(payload.voices()[0].word(0x1C), Some(Some(0x56781234)));
                assert!(payload.store_voice(index, 0, 0x53, 2, 0).is_err());
                assert!(payload.store_voice(1, 0, 0, 4, 0).is_err());
                return Err("SDK read failed after stores");
            }
            Ok(())
        }
    }
    let mut context = MockContext::default();
    let mut allocator = SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: 0x100000,
        cursor: 0x2000,
    });
    let mut observed = Vec::new();
    let failure = SoundVoiceInit::construct_observed(
        &mut context,
        1,
        &mut allocator,
        &mut ReadService,
        |event| observed.push(event),
    )
    .unwrap_err();
    assert_eq!(observed, failure.prefix.events);
    assert_eq!(failure.state.voices()[0].word(0x1C), Some(Some(0x56781234)));
    assert_eq!(failure.state.voices()[0].word(0x20), Some(None));
    assert_eq!(failure.state.voices()[0].word(0x18), Some(Some(0x3FFFF)));
    assert!(
        matches!(observed[observed.len()-2],VoiceInitEvent::Store(s) if s.pc==0x66BA0&&s.previous.is_none())
    );
    assert!(
        matches!(observed[observed.len()-1],VoiceInitEvent::Store(s) if s.pc==0x66BC0&&s.previous.is_none())
    );
}

#[test]
fn misaligned_voice_retains_context_clears_and_allocation_before_first_voice_store() {
    let mut context = MockContext::default();
    let mut cpu = allocator(0x2001);
    let mut service = MockService::default();
    let failure = SoundVoiceInit::construct(&mut context, 1, &mut cpu, &mut service).unwrap_err();
    assert_eq!(
        failure.error,
        VoiceInitError::MisalignedStore {
            pc: 0x4D660,
            address: 0x2009
        }
    );
    assert_eq!(cpu.state().cursor, 0x2055);
    assert_eq!(context.word(8), Some(0));
    assert!(
        failure.state.voices()[0]
            .bytes()
            .iter()
            .all(Option::is_none)
    );
    assert!(
        service
            .calls
            .iter()
            .all(|c| !matches!(c, VoiceServiceCall::Voice6696C { .. }))
    );
    assert!(
        stores(&failure.prefix.events)
            .iter()
            .all(|s| !matches!(s.target, VoiceInitStoreTarget::Voice { .. }))
    );
}

#[test]
fn nested_context_failure_cannot_be_hidden_by_service_success_or_following_stores() {
    struct Ignoring;
    impl VoiceInitService for Ignoring {
        type Error = &'static str;
        fn call(
            &mut self,
            _: VoiceServiceCall,
            mut payload: VoiceServicePayload<'_>,
        ) -> Result<(), Self::Error> {
            payload.store_context(0x65A5C, 0x80, 4, 1).unwrap();
            assert!(payload.store_context(0x65A68, 0x88, 4, 2).is_err());
            assert!(payload.store_context(0x65A74, 0x8C, 4, 3).is_err());
            Ok(())
        }
    }
    let mut context = MockContext {
        fail_pc: Some(0x65A68),
        ..MockContext::default()
    };
    let mut events = Vec::new();
    let failure = SoundVoiceInit::construct_observed(
        &mut context,
        24,
        &mut allocator(0x2000),
        &mut Ignoring,
        |event| events.push(event),
    )
    .unwrap_err();
    assert!(matches!(
        failure.error,
        VoiceInitError::Context("context store failure")
    ));
    assert_eq!(context.word(0x80), Some(1));
    assert_eq!(context.word(0x88), None);
    assert_eq!(context.word(0x8C), None);
    assert_eq!(events, failure.prefix.events);
    assert_eq!(events.len(), 2);
}
