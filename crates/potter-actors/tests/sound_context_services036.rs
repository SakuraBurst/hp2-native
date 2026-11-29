//! Real native constructor composition with an explicitly mocked platform boundary.
use hp2_potter_actors::sound_context_init::{ContextInitEvent, ContextInitInput, ContextInitState};
use hp2_potter_actors::sound_context_services::{ContextPlatform, NativeContextServices};
use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};
use hp2_potter_actors::sound_voice_init::{VoiceInitEvent, VoiceServiceCall, VoiceServicePayload};

#[derive(Debug, Default)]
struct Platform {
    calls: Vec<VoiceServiceCall>,
    initialize: usize,
    fail: bool,
}
impl ContextPlatform for Platform {
    fn bind_context(
        &mut self,
        _: &hp2_potter_actors::sound_context_init::ContextInitState,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    type Error = &'static str;
    fn initialize_62a7c(&mut self, input: &ContextInitInput) -> Result<(), Self::Error> {
        self.initialize += 1;
        assert_eq!(input.word_00, 24);
        Ok(())
    }
    fn voice_call(
        &mut self,
        call: VoiceServiceCall,
        _: VoiceServicePayload<'_>,
    ) -> Result<(), Self::Error> {
        assert!(!matches!(call, VoiceServiceCall::Descriptor4C738 { .. }));
        self.calls.push(call);
        if self.fail && matches!(call, VoiceServiceCall::Voice6696C { .. }) {
            Err("injected voice platform failure")
        } else {
            Ok(())
        }
    }
}
fn table() -> [u32; 10] {
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x5233C, 0x24020002),
        (0x52344, 0x24020018),
        (0x5234C, 0x3C028000),
        (0x52354, 0x24020001),
        (0x5235C, 0xAFA20014),
    ] {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            word
        );
    }
    std::array::from_fn(|i| {
        let start = 0x7D928 - 0xF800 + i * 4;
        u32::from_le_bytes(source[start..start + 4].try_into().unwrap())
    })
}
fn input() -> ContextInitInput {
    ContextInitInput {
        existing_context: 0,
        word_00: 24,
        word_04: 1,
        word_08: 0x80000000,
        word_0c: 2,
    }
}
fn allocator() -> SoundInitAllocator {
    SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: 0x200000,
        cursor: 0x9579C,
    })
}
fn spu() -> SpuAllocator {
    SpuAllocator::new(SpuAllocatorInput {
        guest_base: 0x7D918,
        snapshot: SpuAllocatorSnapshot {
            min: 123,
            max: 456,
            cursor: 789,
            limit: 10,
        },
    })
}

#[test]
fn source_constructors_share_allocator_payload_and_spu_reservation() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut context = ContextInitState::new();
    let mut cpu = allocator();
    let mut spu = spu();
    let mut services = NativeContextServices::new(Platform::default(), table());
    let mut events = Vec::new();
    let report = context
        .construct_with_service_observed(input(), &mut cpu, &mut spu, &mut services, |event| {
            events.push(event)
        })
        .unwrap();
    assert_eq!(events, report.events);
    assert_eq!(context.context_base(), Some(0x9579C));
    assert_eq!(cpu.state().cursor, 0xA703C);
    assert_eq!(context.context_word(0x98).unwrap(), Some(0x96EEC));
    assert_eq!(context.context_word(0xC4).unwrap(), Some(1));
    assert_eq!(context.context_word(0x58).unwrap(), Some(0x3FFF3FFF));
    assert_eq!(context.context_word(0x08).unwrap(), Some(0x96798));
    assert_eq!(context.context_word(0x38).unwrap(), Some(0x967EC));
    assert_eq!(context.context_word(0x168).unwrap(), Some(0x9590C));
    assert_eq!(context.context_word(0xA8).unwrap(), Some(0));
    assert_eq!(context.context_word(0xAC).unwrap(), Some(60));
    assert_eq!(context.stream().slots().len(), 2);
    for (index, buffer, spu_address) in [(0, 0x96FC0, 0x1010), (1, 0x9F000, 0x9010)] {
        let slot = &context.stream().slots()[index];
        assert_eq!(slot.word(8).unwrap(), Some(0));
        assert_eq!(slot.word(0x54).unwrap(), Some(buffer));
        assert_eq!(slot.word(0x58).unwrap(), Some(spu_address));
    }
    assert_eq!(
        spu.snapshot(),
        SpuAllocatorSnapshot {
            min: 0x1010,
            max: 0x80000,
            cursor: 0x11010,
            limit: 0x7D940
        }
    );
    assert_eq!(services.platform().initialize, 1);
    assert_eq!(services.platform().calls.len(), 32);
    assert!(services.voice_completed());
    let voices = services.voices().unwrap();
    assert_eq!(voices.voices().len(), 24);
    assert_eq!(voices.commands().len(), 64);
    assert_eq!(
        voices.available().to_vec(),
        (0..24).rev().collect::<Vec<_>>()
    );
    for voice in voices.voices() {
        assert_eq!(voice.word(0x10), Some(None));
    }
    let reserve = events
        .iter()
        .position(
            |event| matches!(event,ContextInitEvent::SpuAllocator(store) if store.pc==0x4C7A4),
        )
        .unwrap();
    assert!(matches!(
        events[reserve - 1],
        ContextInitEvent::Voice(VoiceInitEvent::Service(
            VoiceServiceCall::Descriptor4C738 { .. }
        ))
    ));
    assert!(
        matches!(events[reserve+1],ContextInitEvent::Voice(VoiceInitEvent::Store(store)) if store.pc==0x4D748)
    );
    assert_eq!(context.context().word(0x98).unwrap(), None);
    eprintln!(
        "HP2_CONTEXT_COMPOSED events={} voices=24 voice_commands=64 context_commands=64 stream_slots=2 cpu_cursor={:X} explicit_platform=true explicit_initial_cpu_cursor=true",
        events.len(),
        cpu.state().cursor
    );
}

#[test]
fn platform_failure_keeps_real_voice_prefix_and_rejects_outer_retry() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut context = ContextInitState::new();
    let mut cpu = allocator();
    let mut spu = spu();
    let mut services = NativeContextServices::new(
        Platform {
            fail: true,
            ..Default::default()
        },
        table(),
    );
    let failure = context
        .construct_with_service(input(), &mut cpu, &mut spu, &mut services)
        .unwrap_err();
    assert!(!failure.prefix.events.is_empty());
    assert_eq!(services.voices().unwrap().voices().len(), 1);
    assert_eq!(
        services.voices().unwrap().voices()[0].word(0x18),
        Some(Some(0x3FFFF))
    );
    assert_eq!(context.context_word(8).unwrap(), Some(0));
    assert_eq!(context.context_word(0x98).unwrap(), None);
    assert_eq!(context.context_word(0xA8).unwrap(), None);
    assert!(!services.voice_completed());
    let cpu_before = cpu.state();
    let calls_before = services.platform().calls.len();
    let retry = context
        .construct_with_service_observed(input(), &mut cpu, &mut spu, &mut services, |_| {
            panic!("retry event")
        })
        .unwrap_err();
    assert!(retry.prefix.events.is_empty());
    assert_eq!(cpu.state(), cpu_before);
    assert_eq!(services.platform().calls.len(), calls_before);
}

#[test]
fn nested_sdk_readback_writes_the_actual_context_and_keeps_completed_prefix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    use hp2_potter_actors::sound_sdk_mix::{self, Descriptor};
    struct Sdk {
        fail: bool,
    }
    impl Descriptor for Sdk {
        type Error = &'static str;
        fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error> {
            if self.fail && pc == 0x65A6C {
                return Err("SDK read");
            }
            Ok(match offset {
                0 => 1,
                8 => 0x1234,
                12 => 0x5678,
                _ => panic!("unexpected field"),
            })
        }
        fn half(&self, _: u32, offset: u32) -> Result<u16, Self::Error> {
            Ok(match offset {
                4 => 0xABCD,
                6 => 0xEF01,
                _ => panic!("unexpected half"),
            })
        }
    }
    impl ContextPlatform for Sdk {
        fn bind_context(
            &mut self,
            _: &hp2_potter_actors::sound_context_init::ContextInitState,
        ) -> Result<(), Self::Error> {
            Ok(())
        }
        type Error = &'static str;
        fn initialize_62a7c(&mut self, _: &ContextInitInput) -> Result<(), Self::Error> {
            Ok(())
        }
        fn voice_call(
            &mut self,
            call: VoiceServiceCall,
            mut payload: VoiceServicePayload<'_>,
        ) -> Result<(), Self::Error> {
            if matches!(call, VoiceServiceCall::Mask65A4C { .. }) {
                sound_sdk_mix::read_reverb(self, 0x7C, &mut payload)
                    .map_err(|_| "readback failed")?;
            }
            Ok(())
        }
    }
    for fail in [false, true] {
        let mut context = ContextInitState::new();
        let mut cpu = allocator();
        let mut spu = spu();
        let mut services = NativeContextServices::new(Sdk { fail }, table());
        let mut events = Vec::new();
        let result = context.construct_with_service_observed(
            input(),
            &mut cpu,
            &mut spu,
            &mut services,
            |event| events.push(event),
        );
        assert_eq!(result.is_err(), fail);
        assert_eq!(context.context_word(0x80).unwrap(), Some(1));
        assert_eq!(context.context_word(0x88).unwrap(), Some(0x1234));
        let stores: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                ContextInitEvent::Voice(VoiceInitEvent::Store(s))
                    if (0x65A4C..=0x65A8C).contains(&s.pc) =>
                {
                    Some((s.pc, s.address, s.width, s.value))
                }
                _ => None,
            })
            .collect();
        assert_eq!(stores.len(), if fail { 2 } else { 5 });
        assert_eq!(stores[0], (0x65A5C, context.global_context() + 0x80, 4, 1));
        assert_eq!(
            stores[1],
            (0x65A68, context.global_context() + 0x88, 4, 0x1234)
        );
        if !fail {
            assert_eq!(context.context_word(0x8C).unwrap(), Some(0x5678));
            assert_eq!(context.context_word(0x84).unwrap(), Some(0xEF01_ABCD));
            assert_eq!(
                stores[4],
                (0x65A8C, context.global_context() + 0x86, 2, 0xEF01)
            );
        }
    }
}
