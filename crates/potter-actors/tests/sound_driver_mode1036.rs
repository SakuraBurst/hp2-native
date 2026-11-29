//! Source-prefix tests. SDK reads/transfer results are explicit test inputs, not native boot.
use hp2_potter_actors::sound_context_init::{ContextInitInput, ContextInitState};
use hp2_potter_actors::sound_context_services::{ContextPlatform, NativeContextServices};
use hp2_potter_actors::sound_driver_mode1::{self as mode1, Mode1Setup, Owners, PlatformCall};
use hp2_potter_actors::sound_init::{
    ClockInit, DriverConstruction, DriverConstructionEvent, DriverInitArgs,
    OwnedDriverConstruction, OwnedDriverConstructionError, OwnedDriverInputs, SoundAllocatorState,
    SoundInitAllocator,
};
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};
use hp2_potter_actors::sound_voice_init::{
    SoundVoiceInit, VoiceInitEvent, VoiceServiceCall, VoiceServicePayload,
};

struct Sdk;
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
        if let VoiceServiceCall::Voice6696C { index, .. } = call {
            // Explicit SDK component inputs. The real reads must later come from platform state.
            for (pc, offset, width, value) in [
                (0x66BA0, 0x1C, 2, 123),
                (0x66BC0, 0x1E, 2, 456),
                (0x66C04, 0x28, 2, 0),
                (0x66C80, 0x30, 4, 0),
                (0x66C90, 0x34, 4, 0),
            ] {
                payload
                    .store_voice(index, pc, offset, width, value)
                    .unwrap();
            }
        }
        Ok(())
    }
}
struct Platform {
    calls: Vec<PlatformCall>,
    fail: bool,
}
impl mode1::Platform for Platform {
    type Error = &'static str;
    fn call(
        &mut self,
        call: PlatformCall,
        _: &mut ContextInitState,
        _: &mut SoundVoiceInit,
        _: &mut dyn FnMut(mode1::Event),
    ) -> Result<(), Self::Error> {
        self.calls.push(call);
        if self.fail {
            Err("platform failed")
        } else {
            Ok(())
        }
    }
}
struct Fixture {
    context: ContextInitState,
    voices: SoundVoiceInit,
    cpu: SoundInitAllocator,
    spu: SpuAllocator,
    setup: Mode1Setup,
    platform: Platform,
}
impl Fixture {
    fn new() -> Self {
        Self::with_sdk(Sdk)
    }
    fn with_sdk<P: ContextPlatform>(sdk: P) -> Self
    where
        P::Error: std::fmt::Debug,
    {
        let mut cpu = SoundInitAllocator::new(SoundAllocatorState {
            min: 0,
            max: 0x200000,
            cursor: 0x9579C,
        });
        let mut spu = SpuAllocator::new(SpuAllocatorInput {
            guest_base: 0x7D918,
            snapshot: SpuAllocatorSnapshot {
                min: 0,
                max: 0,
                cursor: 0,
                limit: 0,
            },
        });
        let mut context = ContextInitState::new();
        let mut service = NativeContextServices::new(
            sdk,
            [
                0, 0x26C0, 0x2328, 0x4840, 0x6FE0, 0xADE0, 0xF6C0, 0x18040, 0x18040, 0x1BA0,
            ],
        );
        context
            .construct_with_service(
                ContextInitInput {
                    existing_context: 0,
                    word_00: 24,
                    word_04: 1,
                    word_08: 0x80000000,
                    word_0c: 2,
                },
                &mut cpu,
                &mut spu,
                &mut service,
            )
            .unwrap();
        let (_, voices) = service.into_parts();
        Self {
            context,
            voices: voices.unwrap(),
            cpu,
            spu,
            setup: Mode1Setup::new(),
            platform: Platform {
                calls: Vec::new(),
                fail: false,
            },
        }
    }
    fn input(&self) -> OwnedDriverInputs {
        OwnedDriverInputs {
            context_address: self.context.global_context(),
            args: DriverInitArgs {
                mode: 1,
                record_count: 1,
                context_ready: true,
                clock: ClockInit {
                    clock: 0,
                    increment: 60,
                },
                previous_callback: None,
                mode1_callback: 0, // Must be ignored by the real callback hook.
            },
        }
    }
}
#[test]
fn real_constructor_hook_runs_first_setup_and_second_skip_on_shared_owners() {
    let mut f = Fixture::new();
    let start = f.cpu.state().cursor;
    let mut nested = Vec::new();
    let mut outer = Vec::new();
    let order = std::cell::RefCell::new(Vec::new());
    let input = f.input();
    let allocation = DriverConstruction::allocate_owned_with_mode1_observed(
        input,
        &mut f.cpu,
        &mut |driver, cpu, emit: &mut dyn FnMut(DriverConstructionEvent)| {
            let _ = emit;
            f.setup.prepare(
                driver,
                Owners {
                    context: &mut f.context,
                    voices: &mut f.voices,
                    cpu,
                    spu: &mut f.spu,
                },
                &mut f.platform,
                |e| {
                    if matches!(e, mode1::Event::Driver(_)) {
                        order.borrow_mut().push(0x4FDCC);
                    }
                    nested.push(e)
                },
            )
        },
        &mut |e| {
            if matches!(e, DriverConstructionEvent::Mode1Gate { .. }) {
                order.borrow_mut().push(0x509D4);
            }
            outer.push(e)
        },
    );
    let OwnedDriverConstruction::Complete(allocation) = allocation.unwrap() else {
        panic!("null")
    };
    assert_eq!(allocation.driver_address, start);
    assert_eq!(f.cpu.state().cursor, start + 0x194);
    assert_eq!(allocation.construction.private_address(), start + 0x120);
    assert_eq!(f.setup.record().unwrap().address(), start + 0x148);
    assert_eq!(f.setup.record().unwrap().bits(0x10, 4), Some(Some(0x96798)));
    assert_eq!(f.setup.record().unwrap().bits(0x3A, 1), Some(Some(0)));
    assert_eq!(f.setup.record().unwrap().bits(0x3C, 1), Some(Some(0xFF)));
    assert_eq!(f.setup.record().unwrap().bits(0x3B, 1), Some(None));
    assert_eq!(f.context.context_word(8).unwrap(), Some(0x96744));
    assert_eq!(f.context.context_word(0x18).unwrap(), Some(0x96798));
    assert_eq!(f.context.context_word(0x20).unwrap(), Some(1 << 23));
    assert_eq!(f.context.context_word(0x24).unwrap(), Some(1 << 23));
    assert_eq!(f.context.context_word(4).unwrap(), Some(1));
    assert_eq!(f.voices.available().len(), 23);
    let node = &f.voices.voices()[23];
    assert_eq!(node.word(0x10), Some(Some(1)));
    assert_eq!(node.word(0x18), Some(Some(0x10093)));
    assert_eq!(node.word(0x1C), Some(Some(0)));
    assert_eq!(node.bits(0x28, 2), Some(Some(0x400)));
    assert_eq!(node.bits(0x2A, 2), Some(None));
    assert_eq!(node.word(0x30), Some(Some(0x11010)));
    assert_eq!(node.word(0x34), Some(Some(0x11010)));
    assert_eq!(
        f.platform.calls,
        [
            PlatformCall::Fill {
                address: 0x11010,
                bytes: 0x800
            },
            PlatformCall::IrqAddress(0x11210),
            PlatformCall::IrqCallback(0x4D840),
            PlatformCall::IrqEnable(3)
        ]
    );
    assert!(
        nested
            .iter()
            .any(|e| matches!(e,mode1::Event::Driver(s) if s.pc==0x4FDCC&&s.previous==Some(0)))
    );
    let gate = outer
        .iter()
        .position(|e| {
            matches!(
                e,
                DriverConstructionEvent::Mode1Gate {
                    pc: 0x509D4,
                    return_value: 1
                }
            )
        })
        .unwrap();
    assert!(gate > 0);
    assert_eq!(*order.borrow(), [0x4FDCC, 0x509D4]);
    let pcs: Vec<_> = nested
        .iter()
        .filter_map(|e| match e {
            mode1::Event::Context(
                hp2_potter_actors::sound_context_init::ContextInitEvent::Store(s),
            ) => Some(s.pc),
            mode1::Event::Voice(VoiceInitEvent::Store(s)) => Some(s.pc),
            mode1::Event::Spu(s) => Some(s.pc),
            mode1::Event::Payload(s) | mode1::Event::Driver(s) => Some(s.pc),
            _ => None,
        })
        .collect();
    assert_eq!(
        pcs,
        [
            0x4FCCC, 0x4FCD4, 0x4FCDC, 0x4C6E4, 0x4FCE4, 0x4FD0C, 0x4FD10, 0x4DA88, 0x4DA8C,
            0x4DA90, 0x4D2C0, 0x4D2DC, 0x4D284, 0x4D288, 0x4D2A4, 0x4DAD8, 0x4DADC, 0x4DAE4,
            0x4DAF8, 0x4DD18, 0x4DD20, 0x4DD48, 0x4DD50, 0x4DCE8, 0x4DCF0, 0x4DC7C, 0x4DC84,
            0x4DCA0, 0x4DCA8, 0x4DBC8, 0x4DBF8, 0x4FDBC, 0x4FDC8, 0x4FDCC
        ]
    );
    let start = f.cpu.state().cursor;
    let input = f.input();
    nested.clear();
    let result = DriverConstruction::allocate_owned_with_mode1_observed(
        input,
        &mut f.cpu,
        &mut |driver, cpu, _| {
            f.setup.prepare(
                driver,
                Owners {
                    context: &mut f.context,
                    voices: &mut f.voices,
                    cpu,
                    spu: &mut f.spu,
                },
                &mut f.platform,
                |e| nested.push(e),
            )
        },
        &mut |_| {},
    )
    .unwrap();
    let OwnedDriverConstruction::Complete(second) = result else {
        panic!("null")
    };
    assert_eq!(f.cpu.state().cursor, start + 0x148);
    assert_eq!(second.construction.private_address(), start + 0x120);
    assert_eq!(f.setup.records().len(), 1);
    assert_eq!(f.setup.attempts().len(), 2);
    assert_eq!(f.platform.calls.len(), 4);
    assert_eq!(nested.len(), 3); // CPU allocation, private+C, driver+4.
}
#[test]
fn service_error_retains_outer_and_nested_prefix_without_gate_or_rollback() {
    let mut f = Fixture::new();
    f.platform.fail = true;
    let input = f.input();
    let start = f.cpu.state().cursor;
    let mut outer = Vec::new();
    let result = DriverConstruction::allocate_owned_with_mode1_observed(
        input,
        &mut f.cpu,
        &mut |driver, cpu, _| {
            f.setup.prepare(
                driver,
                Owners {
                    context: &mut f.context,
                    voices: &mut f.voices,
                    cpu,
                    spu: &mut f.spu,
                },
                &mut f.platform,
                |_| {},
            )
        },
        &mut |e| outer.push(e),
    );
    let OwnedDriverConstructionError::Mode1Service {
        source,
        mut prefix,
        pc,
    } = result.unwrap_err()
    else {
        panic!("wrong error")
    };
    assert_eq!(pc, 0x509CC);
    assert!(matches!(source, mode1::Error::Platform("platform failed")));
    assert_eq!(prefix.driver.word_04, Some(0));
    assert_eq!(f.cpu.state().cursor, start + 0x148);
    assert_eq!(f.context.context_word(0x50).unwrap(), Some(0x11010));
    assert_eq!(f.context.context_word(4).unwrap(), Some(0));
    assert_eq!(f.voices.available().len(), 24);
    assert!(
        !outer
            .iter()
            .any(|e| matches!(e, DriverConstructionEvent::Mode1Gate { .. }))
    );
    assert!(f.setup.record().is_none());
    let before = f.cpu.state();
    let retry = f.setup.prepare(
        &mut *prefix,
        Owners {
            context: &mut f.context,
            voices: &mut f.voices,
            cpu: &mut f.cpu,
            spu: &mut f.spu,
        },
        &mut f.platform,
        |_| panic!("retry event"),
    );
    assert!(matches!(retry, Err(mode1::Error::AlreadyAttempted { .. })));
    assert_eq!(f.cpu.state(), before);
}

struct Driver {
    address: u32,
    context: u32,
    private: u32,
}
impl mode1::DriverAccess for Driver {
    type Error = &'static str;
    fn address(&self) -> u32 {
        self.address
    }
    fn context_address(&self) -> Option<u32> {
        Some(self.context)
    }
    fn store_private(&mut self, value: u32) -> Result<Option<u32>, Self::Error> {
        Ok(Some(std::mem::replace(&mut self.private, value)))
    }
}
#[test]
fn null_record_allocation_retains_context_pointer_store_and_rejects_dereference() {
    let mut f = Fixture::new();
    f.cpu = SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: u32::MAX,
        cursor: 0xFFFFFFD8,
    });
    let mut driver = Driver {
        address: 0x1234,
        context: f.context.global_context(),
        private: 0,
    };
    let mut events = Vec::new();
    let result = f.setup.prepare(
        &mut driver,
        Owners {
            context: &mut f.context,
            voices: &mut f.voices,
            cpu: &mut f.cpu,
            spu: &mut f.spu,
        },
        &mut f.platform,
        |e| events.push(e),
    );
    assert!(matches!(
        result,
        Err(mode1::Error::NullPayload { pc: 0x4FD10 })
    ));
    assert_eq!(f.context.context_word(0x40).unwrap(), Some(0));
    assert_eq!(f.cpu.state().cursor, 0x4C);
    assert_eq!(f.setup.record().unwrap().address(), 0);
    assert!(
        f.setup
            .record()
            .unwrap()
            .bytes()
            .iter()
            .all(Option::is_none)
    );
    assert!(!events.iter().any(|e| matches!(e, mode1::Event::Payload(_))));
}
#[test]
fn missing_sdk_read_stops_after_real_voice_allocation_before_attribute_write() {
    // A complete native context with an explicitly empty SDK service leaves source30 unknown.
    struct Empty;
    impl ContextPlatform for Empty {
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
            _: VoiceServiceCall,
            _: VoiceServicePayload<'_>,
        ) -> Result<(), Self::Error> {
            Ok(())
        }
    }
    let mut f = Fixture::with_sdk(Empty);
    let node = f.voices.voices()[23].guest_base();
    let mut driver = Driver {
        address: 0x1234,
        context: f.context.global_context(),
        private: 0,
    };
    let mut events = Vec::new();
    let result = f.setup.prepare(
        &mut driver,
        Owners {
            context: &mut f.context,
            voices: &mut f.voices,
            cpu: &mut f.cpu,
            spu: &mut f.spu,
        },
        &mut f.platform,
        |e| events.push(e),
    );
    assert!(matches!(
        result,
        Err(mode1::Error::Missing {
            pc: 0x4DD04,
            offset: 0x30
        })
    ));
    assert_eq!(f.context.context_word(0x18).unwrap(), Some(node));
    assert_eq!(f.voices.voices()[23].word(0x10), Some(Some(u32::MAX)));
    assert!(
        events
            .iter()
            .any(|e| matches!(e,mode1::Event::Voice(VoiceInitEvent::Store(s)) if s.pc==0x4DAE4))
    );
    assert_eq!(driver.private, 0);
}

#[test]
fn allocation_null_paths_do_not_invent_rollback_or_suffix() {
    for cpu_null in [true, false] {
        let mut f = Fixture::new();
        let before = f.cpu.state().cursor;
        if cpu_null {
            f.cpu = SoundInitAllocator::new(SoundAllocatorState {
                min: 0,
                max: 0x200000,
                cursor: 0,
            });
        } else {
            f.spu = SpuAllocator::new(SpuAllocatorInput {
                guest_base: 0x7D918,
                snapshot: SpuAllocatorSnapshot {
                    min: 0,
                    max: 0x100,
                    cursor: 0x80,
                    limit: 0x100,
                },
            });
        }
        let mut driver = Driver {
            address: 0x1234,
            context: f.context.global_context(),
            private: 0,
        };
        let mut events = Vec::new();
        let result = f.setup.prepare(
            &mut driver,
            Owners {
                context: &mut f.context,
                voices: &mut f.voices,
                cpu: &mut f.cpu,
                spu: &mut f.spu,
            },
            &mut f.platform,
            |e| events.push(e),
        );
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            f.cpu.state().cursor,
            if cpu_null { 0x28 } else { before + 0x28 }
        );
        assert_eq!(driver.private, 0);
        assert!(f.platform.calls.is_empty());
        assert!(f.setup.record().is_none());
        if cpu_null {
            assert_eq!(events.len(), 1);
        } else {
            assert_eq!(f.context.context_word(0x50).unwrap(), Some(0));
        }
    }
}
#[test]
fn foreign_voice_keeps_only_record_prefix_and_spu_setup() {
    let mut f = Fixture::new();
    f.context
        .store_context_word(0, 8, 0xDEAD, &mut |_| {})
        .unwrap();
    let mut driver = Driver {
        address: 0x1234,
        context: f.context.global_context(),
        private: 0,
    };
    let mut events = Vec::new();
    let result = f.setup.prepare(
        &mut driver,
        Owners {
            context: &mut f.context,
            voices: &mut f.voices,
            cpu: &mut f.cpu,
            spu: &mut f.spu,
        },
        &mut f.platform,
        |e| events.push(e),
    );
    assert!(matches!(
        result,
        Err(mode1::Error::ForeignVoice {
            pc: 0x4D2A8,
            address: 0xDEAD
        })
    ));
    assert_eq!(f.setup.record().unwrap().bits(0x10, 4), Some(Some(0)));
    assert_eq!(f.setup.record().unwrap().bits(0x3C, 1), Some(Some(0xFF)));
    assert_eq!(f.context.context_word(8).unwrap(), Some(0xDEAD));
    assert!(!events.iter().any(|e| matches!(e, mode1::Event::Voice(_))));
    assert_eq!(f.voices.available().len(), 24);
}
#[test]
fn source_anchors_cover_all_mode1_constructor_calls_and_critical_branches() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x4FC94, 0x8E500008),
        (0x4FC98, 0x0C0041FB),
        (0x4FC9C, 0x24040028),
        (0x4FCA4, 0x1220004A),
        (0x4FCAC, 0x8E020004),
        (0x4FCB8, 0x14400041),
        (0x4FCCC, 0xAE020044),
        (0x4FCD4, 0xAE000048),
        (0x4FCD8, 0x0C0131AF),
        (0x4FCDC, 0xAE02004C),
        (0x4FCE4, 0xAE020050),
        (0x4FCF4, 0x0C013ED8),
        (0x4FCFC, 0x0C0041FB),
        (0x4FD00, 0x2404004C),
        (0x4FD0C, 0xAE020040),
        (0x4FD10, 0xAC40001C),
        (0x4FD20, 0x0C013697),
        (0x4FD24, 0x240700FF),
        (0x4FD34, 0x0C01373F),
        (0x4FD48, 0x0C01374B),
        (0x4FD5C, 0x0C01372D),
        (0x4FD60, 0x24052B11),
        (0x4FD70, 0x0C013717),
        (0x4FD84, 0x0C0136F0),
        (0x4FD94, 0x0C019A2B),
        (0x4FDA0, 0x0C019843),
        (0x4FDA8, 0x0C0197F3),
        (0x4FDBC, 0xAE020004),
        (0x4FDC8, 0xAE23000C),
        (0x4FDCC, 0xAE510004),
        (0x4DA88, 0xA227003C),
        (0x4DA8C, 0xA220003A),
        (0x4DA90, 0xAC400010),
        (0x4D2C0, 0xAC620004),
        (0x4D2DC, 0xAC620000),
        (0x4DAE4, 0xAE020010),
        (0x4DCC4, 0x00620019),
        (0x4DCD8, 0x00021403),
        (0x4DCDC, 0x10620005),
        (0x4DCE8, 0xA4850028),
        (0x4DBC8, 0xACA20010),
        (0x4DBE8, 0xAC820028),
        (0x4DBF8, 0xAC820024),
    ] {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}

#[test]
fn complete_table_build_uses_one_cpu_cursor_for_six_records_and_nested_mode1_setup() {
    use hp2_potter_actors::sound_service::{
        OwnedSoundDriverTableInput, SoundDriverTable, SoundDriverTableInput,
    };
    let mut f = Fixture::new();
    let mut table = SoundDriverTable::new();
    let input = OwnedSoundDriverTableInput {
        context_address: f.context.global_context(),
        table: SoundDriverTableInput {
            context_ready: true,
            clocks: [ClockInit {
                clock: 0,
                increment: 60,
            }; 3],
            previous_callbacks: [None; 3],
            mode1_callbacks: [0, 0],
        },
    };
    let mut calls = Vec::new();
    let mut clears = Vec::new();
    table
        .initialize_owned_using_observed(
            input,
            &mut f.cpu,
            &mut |address, bytes| {
                clears.push((address, bytes));
                Ok(())
            },
            &mut |input, cpu, observe| {
                calls.push(input.args.mode);
                DriverConstruction::allocate_owned_with_mode1_observed(
                    input,
                    cpu,
                    &mut |driver, cpu, _| {
                        f.setup.prepare(
                            driver,
                            Owners {
                                context: &mut f.context,
                                voices: &mut f.voices,
                                cpu,
                                spu: &mut f.spu,
                            },
                            &mut f.platform,
                            |_| {},
                        )
                    },
                    &mut |e| observe(e),
                )
            },
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(calls, [0, 1, 1]);
    assert_eq!(clears.len(), 8);
    assert_eq!(table.guest_words(), [0xA709C, 0xACF00, 0xAE758]);
    let snapshot = table.snapshot();
    assert!(!snapshot.incomplete);
    assert_eq!(snapshot.drivers[0].private_address, Some(0));
    assert_eq!(snapshot.drivers[1].private_address, Some(0xAE6E4));
    assert_eq!(snapshot.drivers[2].private_address, Some(0xAF37C));
    assert_eq!(f.cpu.state().cursor, 0xAF3A4);
    assert_eq!(f.setup.record().unwrap().address(), 0xAE70C);
    assert_eq!(f.setup.attempts().len(), 2);
    let mut loader = hp2_potter_actors::sound_loader_storage::LoaderStorage::new();
    loader.allocate_tail(&mut f.cpu, |_| {}).unwrap();
    assert_eq!(loader.chunk_global(), Some(0xAF3A4));
    assert_eq!(loader.read_global(), Some(0xAF40C));
    assert_eq!(f.cpu.state().cursor, 0xB340C);
    assert!(loader.buffer().iter().all(Option::is_none));
    // These independently recorded original outer return addresses are not runtime inputs.
    eprintln!(
        "HP2_MODE1_TABLE drivers=A709C,ACF00,AE758 private=AE6E4,AF37C cpu=AF3A4 explicit_platform=true"
    );
}
#[test]
fn failed_table_constructor_retains_generic_error_and_completed_earlier_slot() {
    use hp2_potter_actors::sound_service::{
        OwnedSoundDriverTableInput, SoundDriverTable, SoundDriverTableInput,
        SoundDriverTableObservation, SoundServiceError, TableConstructionError,
    };
    let mut f = Fixture::new();
    f.platform.fail = true;
    let mut table = SoundDriverTable::new();
    let input = OwnedSoundDriverTableInput {
        context_address: f.context.global_context(),
        table: SoundDriverTableInput {
            context_ready: true,
            clocks: [ClockInit {
                clock: 0,
                increment: 60,
            }; 3],
            previous_callbacks: [None; 3],
            mode1_callbacks: [1, 1],
        },
    };
    let mut calls = Vec::new();
    let mut events = Vec::new();
    let result = table.initialize_owned_using_observed(
        input,
        &mut f.cpu,
        &mut |_, _| Ok(()),
        &mut |input, cpu, observe| {
            calls.push(input.args.mode);
            DriverConstruction::allocate_owned_with_mode1_observed(
                input,
                cpu,
                &mut |driver, cpu, _| {
                    f.setup.prepare(
                        driver,
                        Owners {
                            context: &mut f.context,
                            voices: &mut f.voices,
                            cpu,
                            spu: &mut f.spu,
                        },
                        &mut f.platform,
                        |_| {},
                    )
                },
                &mut |e| observe(e),
            )
        },
        &mut |event| events.push(event),
    );
    assert!(matches!(
        result,
        Err(TableConstructionError::Constructor(
            OwnedDriverConstructionError::Mode1Service {
                source: mode1::Error::Platform("platform failed"),
                ..
            }
        ))
    ));
    assert_eq!(calls, [0, 1]);
    assert_eq!(table.guest_words(), [0xA709C, 0, 0]);
    assert!(table.snapshot().incomplete);
    assert!(
        matches!(events.last(),Some(SoundDriverTableObservation::Table(event)) if matches!(event.error,Some(SoundServiceError::ConstructorService{pc:0x523C4})))
    );
    assert!(table.handle(0).is_err());
}

#[test]
fn unaligned_private_payload_fails_after_allocation_before_driver_publication() {
    struct Driver(u32);
    impl mode1::DriverAccess for Driver {
        type Error = std::convert::Infallible;
        fn address(&self) -> u32 {
            0x3000
        }
        fn context_address(&self) -> Option<u32> {
            Some(0x9579C)
        }
        fn store_private(&mut self, value: u32) -> Result<Option<u32>, Self::Error> {
            let previous = self.0;
            self.0 = value;
            Ok(Some(previous))
        }
    }
    let mut f = Fixture::new();
    f.context.store_context_word(0, 4, 1, &mut |_| {}).unwrap();
    f.context
        .store_context_word(0, 0x48, 0xABCD, &mut |_| {})
        .unwrap();
    f.cpu = SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: 0x200000,
        cursor: 0x2001,
    });
    let mut driver = Driver(0);
    let mut events = Vec::new();
    let error = f
        .setup
        .prepare(
            &mut driver,
            Owners {
                context: &mut f.context,
                voices: &mut f.voices,
                cpu: &mut f.cpu,
                spu: &mut f.spu,
            },
            &mut f.platform,
            |e| events.push(e),
        )
        .unwrap_err();
    assert_eq!(
        error,
        mode1::Error::MisalignedPayload {
            pc: 0x4FDC8,
            address: 0x200D,
            width: 4
        }
    );
    assert_eq!(driver.0, 0);
    assert_eq!(f.cpu.state().cursor, 0x2029);
    assert!(f.platform.calls.is_empty());
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, mode1::Event::Payload(_) | mode1::Event::Driver(_)))
    );
}

#[test]
fn foreign_voice_owner_at_identical_guest_coordinates_is_rejected_before_allocation() {
    struct Driver;
    impl mode1::DriverAccess for Driver {
        type Error = std::convert::Infallible;
        fn address(&self) -> u32 {
            0x3000
        }
        fn context_address(&self) -> Option<u32> {
            Some(0x9579C)
        }
        fn store_private(&mut self, _: u32) -> Result<Option<u32>, Self::Error> {
            panic!("foreign owner store")
        }
    }
    let mut local = Fixture::new();
    let mut foreign = Fixture::new();
    assert_eq!(
        local.context.global_context(),
        foreign.context.global_context()
    );
    assert_eq!(
        local.voices.voices()[0].guest_base(),
        foreign.voices.voices()[0].guest_base()
    );
    let cursor = local.cpu.state().cursor;
    let before = local.context.context().words();
    let mut events = Vec::new();
    let error = local
        .setup
        .prepare(
            &mut Driver,
            Owners {
                context: &mut local.context,
                voices: &mut foreign.voices,
                cpu: &mut local.cpu,
                spu: &mut local.spu,
            },
            &mut local.platform,
            |e| events.push(e),
        )
        .unwrap_err();
    assert_eq!(error, mode1::Error::ContextMismatch);
    assert!(events.is_empty());
    assert!(local.platform.calls.is_empty());
    assert_eq!(local.cpu.state().cursor, cursor);
    assert_eq!(local.context.context().words(), before);
    assert!(local.setup.attempts().is_empty());
}

#[test]
fn raw_driver_constructor_uses_actual_mode1_setup_and_one_context_head() {
    use hp2_potter_actors::sound_native_driver::{self as native, Construction, DriverInput};
    use hp2_potter_actors::sound_pending::Pending;
    let mut f = Fixture::new();
    let mut pending = Pending::unknown();
    let mut events = Vec::new();
    let start = f.cpu.state().cursor;
    let first = native::construct(
        DriverInput {
            mode: 1,
            record_count: 1,
        },
        &mut f.context,
        &mut pending,
        &mut f.cpu,
        &mut mode1::ConstructorService::new(
            &mut f.setup,
            &mut f.voices,
            &mut f.spu,
            &mut f.platform,
        ),
        &mut |event| events.push(event),
    )
    .unwrap();
    let Construction::Complete(first) = first else {
        panic!("first null")
    };
    assert_eq!(first.address(), start);
    assert_eq!(first.prefix_word(4), Some(start + 0x120));
    assert_eq!(first.prefix_word(0xC), Some(0x4FDE8));
    assert_eq!(f.context.context_word(0).unwrap(), Some(start));
    assert_eq!(f.context.context_word(4).unwrap(), Some(1));
    assert_eq!(f.cpu.state().cursor, start + 0x194);
    assert_eq!(f.voices.available().len(), 23);
    let calls = f.platform.calls.clone();
    assert_eq!(calls.len(), 4);
    let nested = events
        .iter()
        .position(|event| {
            matches!(event,
        native::Event::Mode1Effect(mode1::Event::Driver(store)) if store.pc == 0x4FDCC)
        })
        .unwrap();
    let outer = events
        .iter()
        .position(|event| {
            matches!(event,
        native::Event::Driver(store) if store.pc == 0x509F0)
        })
        .unwrap();
    assert!(nested < outer);
    let second_start = f.cpu.state().cursor;
    let second = native::construct(
        DriverInput {
            mode: 1,
            record_count: 1,
        },
        &mut f.context,
        &mut pending,
        &mut f.cpu,
        &mut mode1::ConstructorService::new(
            &mut f.setup,
            &mut f.voices,
            &mut f.spu,
            &mut f.platform,
        ),
        &mut |event| events.push(event),
    )
    .unwrap();
    let Construction::Complete(second) = second else {
        panic!("second null")
    };
    assert_eq!(second.prefix_word(0), Some(first.address()));
    assert_eq!(second.prefix_word(4), Some(second_start + 0x120));
    assert_eq!(f.cpu.state().cursor, second_start + 0x148);
    assert_eq!(f.context.context_word(0).unwrap(), Some(second.address()));
    assert_eq!(f.voices.available().len(), 23);
    assert_eq!(f.setup.attempts().len(), 2);
    assert_eq!(f.setup.records().len(), 1);
    assert_eq!(f.platform.calls, calls);
    assert_eq!(first.current().bytes()[2], None);
    assert_eq!(second.current().bytes()[2], None);
}

#[test]
fn raw_mode1_failure_retains_nested_prefix_before_outer_link_and_queue() {
    use hp2_potter_actors::sound_native_driver::{self as native, DriverInput};
    use hp2_potter_actors::sound_pending::Pending;
    let mut f = Fixture::new();
    f.platform.fail = true;
    let mut pending = Pending::unknown();
    let mut events = Vec::new();
    let head = f.context.context_word(0).unwrap();
    let failure = native::construct(
        DriverInput {
            mode: 1,
            record_count: 1,
        },
        &mut f.context,
        &mut pending,
        &mut f.cpu,
        &mut mode1::ConstructorService::new(
            &mut f.setup,
            &mut f.voices,
            &mut f.spu,
            &mut f.platform,
        ),
        &mut |event| events.push(event),
    )
    .unwrap_err();
    assert!(matches!(
        failure.error,
        native::Error::Mode1(mode1::Error::Platform("platform failed"))
    ));
    assert_eq!(f.context.context_word(0).unwrap(), head);
    assert_eq!(f.setup.attempts().len(), 1);
    assert_eq!(failure.driver.records().len(), 1);
    assert_eq!(failure.driver.prefix_word(4), Some(0));
    assert!(events.iter().any(|event| matches!(
        event,
        native::Event::Mode1Effect(mode1::Event::Platform(PlatformCall::Fill { .. }))
    )));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, native::Event::Pending(_)))
    );
    assert!(pending.payload().bytes().iter().all(Option::is_none));
}
