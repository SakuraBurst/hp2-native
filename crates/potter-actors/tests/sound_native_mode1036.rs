use hp2_potter_actors::sound_context_init::{ContextInitInput, ContextInitState};
use hp2_potter_actors::sound_context_services::NativeContextServices;
use hp2_potter_actors::sound_driver_mode1::{
    ConstructorService, Error as DriverMode1Error, Mode1Setup, PlatformCall,
};
use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
use hp2_potter_actors::sound_native_clock::Clock;
use hp2_potter_actors::sound_native_dma4::Event as Dma4Event;
use hp2_potter_actors::sound_native_driver::{
    Construction, DriverInput, Event as DriverEvent, construct,
};
use hp2_potter_actors::sound_native_machine::{Event as MachineEvent, Machine};
use hp2_potter_actors::sound_native_mode1::{
    AttemptStatus, Error as NativeMode1Error, Event as AdapterEvent, NativeMode1,
};
use hp2_potter_actors::sound_pending::Pending;
use hp2_potter_actors::sound_sdk_dma::Event as SdkDmaEvent;
use hp2_potter_actors::sound_sdk_platform::Platform;
use hp2_potter_actors::sound_sdk_transfer::SdkTransfer;
use hp2_potter_actors::sound_sdk_vsync as vsync;
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};
use hp2_potter_actors::sound_spu_fill;
use hp2_potter_actors::sound_video_config::{self as video, DispEnv, ModePrefix};
use hp2_potter_actors::sound_voice_init::SoundVoiceInit;

const LOCAL_ADDRESS: u32 = 0x1FF018;
const LIMITS: vsync::Limits = vsync::Limits {
    timer_pairs: 2,
    parity_reads: 2,
    counter_reads: 32769,
};

fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

fn word(source: &[u8], address: usize) -> u32 {
    u32::from_le_bytes(
        source[address - 0xF800..address - 0xF800 + 4]
            .try_into()
            .unwrap(),
    )
}

struct Display {
    clock: Clock,
    video_mode: u32,
}
impl video::Backend for Display {
    type Error = hp2_potter_actors::sound_native_clock::Error;
    fn report_60d9c(&mut self, _: u32, _: u32, _: &DispEnv) -> Result<(), Self::Error> {
        panic!("unexpected diagnostic")
    }
    fn read_video_mode_67a08(&mut self, pc: u32) -> Result<u32, Self::Error> {
        assert_eq!(pc, 0x67A0C);
        Ok(self.video_mode)
    }
    fn write_gp1(&mut self, _: u32, command: u32) -> Result<(), Self::Error> {
        self.clock.gp1(command)
    }
}

fn machine(source: &[u8]) -> Machine {
    let mut display = Display {
        clock: Clock::native_epoch(),
        video_mode: word(source, 0x75614),
    };
    assert_eq!(word(source, 0x60714), 0xAC400000);
    display.clock.gp1(0).unwrap();
    let mut env = DispEnv::construct_62bcc(0, 256, 512, 240, |_| {}).unwrap();
    ModePrefix::from_us_gam(source)
        .unwrap()
        .execute_full(&mut env, &mut display, |_| {})
        .unwrap();
    assert_eq!(display.clock.mode(), Some(2));
    let mut machine = Machine::from_us_gam(source, display.clock).unwrap();
    machine.initialize().unwrap();
    machine
}

struct Owners {
    context: ContextInitState,
    voices: SoundVoiceInit,
    sdk: SdkTransfer,
    machine: Machine,
    cpu: SoundInitAllocator,
    spu: SpuAllocator,
    pending: Pending,
    setup: Mode1Setup,
}

fn owners() -> Owners {
    let bytes = source();
    let platform = Platform::from_us_gam(&bytes, machine(&bytes), LIMITS, |_| {}).unwrap();
    let table = std::array::from_fn(|index| word(&bytes, 0x7D928 + index * 4));
    let mut services = NativeContextServices::new(platform, table);
    let mut context = ContextInitState::new();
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
    context
        .construct_with_service_observed(
            ContextInitInput {
                existing_context: 0,
                word_00: 24,
                word_04: 1,
                word_08: 0x80000000,
                word_0c: 2,
            },
            &mut cpu,
            &mut spu,
            &mut services,
            |_| {},
        )
        .unwrap();
    let (platform, voices) = services.into_parts();
    let (_, sdk, _, machine, _) = platform.into_parts();
    Owners {
        context,
        voices: voices.unwrap(),
        sdk,
        machine,
        cpu,
        spu,
        pending: Pending::unknown(),
        setup: Mode1Setup::new(),
    }
}

fn construct_one(
    context: &mut ContextInitState,
    pending: &mut Pending,
    cpu: &mut SoundInitAllocator,
    setup: &mut Mode1Setup,
    voices: &mut SoundVoiceInit,
    spu: &mut SpuAllocator,
    adapter: &mut NativeMode1<'_>,
) -> DriverEvent {
    let mut service = ConstructorService::new(setup, voices, spu, adapter);
    let mut events = Vec::new();
    let result = construct(
        DriverInput {
            mode: 1,
            record_count: 1,
        },
        context,
        pending,
        cpu,
        &mut service,
        &mut |event| events.push(event),
    );
    assert!(
        result.is_ok(),
        "{:?}",
        result.err().map(|failure| failure.error)
    );
    let Construction::Complete(driver) = result.unwrap() else {
        panic!("original null constructor")
    };
    assert_ne!(driver.address(), 0);
    assert!(driver.queue().is_some());
    DriverEvent::Mode1 { pc: 0x509CC }
}

fn payloads(events: &[MachineEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, MachineEvent::Dma4(Dma4Event::PayloadCopied { .. })))
        .count()
}

fn sdk_callbacks(events: &[MachineEvent]) -> usize {
    events
        .iter()
        .filter(|event| {
            matches!(
                event,
                MachineEvent::SdkDma(SdkDmaEvent::Service {
                    pc: 0x6E604,
                    callback: Some(0x4CA2C),
                })
            )
        })
        .count()
}

#[test]
fn actual_mode1_constructor_uploads_33_chunks_and_second_branch_skips_fill() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owners = owners();
    owners.machine.take_events();
    let mut adapter = NativeMode1::new(&mut owners.machine, &mut owners.sdk, LOCAL_ADDRESS);
    construct_one(
        &mut owners.context,
        &mut owners.pending,
        &mut owners.cpu,
        &mut owners.setup,
        &mut owners.voices,
        &mut owners.spu,
        &mut adapter,
    );

    assert_eq!(owners.setup.attempts().len(), 1);
    assert_eq!(owners.setup.records().len(), 1);
    assert_eq!(owners.voices.available().len(), 23);
    assert_eq!(
        adapter.machine().kernel().callback_5e0f0(9).unwrap(),
        0x4D840
    );
    assert_eq!(adapter.sdk().word(0x20).unwrap(), 0x4CA2C);
    assert_eq!(adapter.sdk().word(0x24).unwrap(), 0x4D840);
    assert_eq!(
        adapter.machine().dma_register(0x1F801014).unwrap(),
        0x200931E1
    );
    assert_eq!(adapter.machine().clock().edges(), 1);
    assert_eq!(adapter.machine().game_counter(), Some(1));

    let events = adapter.take_machine_events();
    assert_eq!(payloads(&events), 33);
    assert_eq!(sdk_callbacks(&events), 33);
    let ram = adapter.machine().spu().ram_bytes(0x11010, 0x800).unwrap();
    for (index, block) in ram.chunks_exact(64).enumerate() {
        assert_eq!(
            &block[..4],
            &if index == 0 { 0x60Cu32 } else { 0x20Cu32 }.to_le_bytes(),
            "block {index}"
        );
        assert_eq!(&block[0x10..0x14], &0x20Cu32.to_le_bytes());
        assert_eq!(&block[0x20..0x24], &0x20Cu32.to_le_bytes());
        if index == 31 {
            assert_eq!(&block[0x30..0x34], &0x30Cu32.to_le_bytes());
        } else {
            assert_eq!(&block[0x30..0x34], &0x20Cu32.to_le_bytes());
        }
        for offset in [4usize, 0x14, 0x24, 0x34] {
            assert!(block[offset..offset + 12].iter().all(|byte| *byte == 0));
        }
    }
    assert_eq!(adapter.attempts().len(), 1);
    assert_eq!(adapter.attempts()[0].local_address, LOCAL_ADDRESS);
    assert_eq!(adapter.attempts()[0].bytes, 0x800);
    assert_eq!(adapter.attempts()[0].status, AttemptStatus::Returned(1));
    let adapter_events = adapter.take_events();
    assert!(adapter_events.iter().any(|event| matches!(
        event,
        AdapterEvent::IrqAddress {
            pc: 0x4FD94,
            address: 0x11210,
            rounded: 0x11210,
        }
    )));
    assert!(adapter_events.iter().any(|event| matches!(
        event,
        AdapterEvent::IrqCallback {
            pc: 0x4FDA0,
            callback: 0x4D840,
            previous: 0,
        }
    )));
    assert!(adapter_events.iter().any(|event| matches!(
        event,
        AdapterEvent::IrqEnabled {
            pc: 0x4FDA8,
            argument: 3,
            value: 3,
        }
    )));

    construct_one(
        &mut owners.context,
        &mut owners.pending,
        &mut owners.cpu,
        &mut owners.setup,
        &mut owners.voices,
        &mut owners.spu,
        &mut adapter,
    );
    assert_eq!(owners.setup.attempts().len(), 2);
    assert_eq!(owners.setup.records().len(), 1);
    assert_eq!(adapter.attempts().len(), 1);
    assert!(adapter.take_machine_events().is_empty());
    assert_eq!(adapter.machine().clock().edges(), 1);
    println!(
        "HP2_NATIVE_MODE1036 constructors=2 fills=1 dma_payloads=33 dma_irqs=33 second_fill=0 local=1FF018"
    );
}

#[test]
fn wrong_transfer_callback_retains_failed_fill_and_no_ordinary_success() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owners = owners();
    owners.sdk.set_callback(0x4D800, |_| {}).unwrap();
    owners.machine.take_events();
    let mut adapter = NativeMode1::new(&mut owners.machine, &mut owners.sdk, LOCAL_ADDRESS);
    let mut service = ConstructorService::new(
        &mut owners.setup,
        &mut owners.voices,
        &mut owners.spu,
        &mut adapter,
    );
    let result = construct(
        DriverInput {
            mode: 1,
            record_count: 1,
        },
        &mut owners.context,
        &mut owners.pending,
        &mut owners.cpu,
        &mut service,
        &mut |_| {},
    );
    let failure = result.unwrap_err();
    assert!(matches!(
        failure.error,
        hp2_potter_actors::sound_native_driver::Error::Mode1(DriverMode1Error::Platform(
            NativeMode1Error::Fill {
                source: sound_spu_fill::Error::Transfer(_),
                attempt: 0,
            }
        ))
    ));
    assert_ne!(failure.driver.address(), 0);
    assert_eq!(owners.setup.attempts().len(), 1);
    assert!(owners.setup.record().is_none());
    assert_eq!(adapter.attempts().len(), 1);
    assert_eq!(adapter.attempts()[0].status, AttemptStatus::Failed);
    assert_eq!(adapter.attempts()[0].local_address, LOCAL_ADDRESS);
    assert_eq!(
        &adapter.attempts()[0].block[..4],
        &[Some(0x0C), Some(0x06), Some(0), Some(0)]
    );
    assert!(adapter.events().iter().any(|event| matches!(
        event,
        AdapterEvent::Failed(PlatformCall::Fill {
            address: 0x11010,
            bytes: 0x800,
        })
    )));
    let events = owners.machine.take_events();
    assert_eq!(payloads(&events), 1);
    assert_eq!(sdk_callbacks(&events), 0);
}

#[test]
fn zero_local_address_retains_prefix_without_payload_or_success() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owners = owners();
    owners.machine.take_events();
    let mut adapter = NativeMode1::new(&mut owners.machine, &mut owners.sdk, 0);
    let mut service = ConstructorService::new(
        &mut owners.setup,
        &mut owners.voices,
        &mut owners.spu,
        &mut adapter,
    );
    let result = construct(
        DriverInput {
            mode: 1,
            record_count: 1,
        },
        &mut owners.context,
        &mut owners.pending,
        &mut owners.cpu,
        &mut service,
        &mut |_| {},
    );
    let failure = result.unwrap_err();
    assert!(matches!(
        failure.error,
        hp2_potter_actors::sound_native_driver::Error::Mode1(DriverMode1Error::Platform(
            NativeMode1Error::Fill {
                source: sound_spu_fill::Error::LocalAccess {
                    pc: 0x4FBA4,
                    address: 0,
                    ..
                },
                attempt: 0,
            }
        ))
    ));
    assert_eq!(adapter.attempts()[0].local_address, 0);
    assert_eq!(adapter.attempts()[0].status, AttemptStatus::Failed);
    assert!(adapter.attempts()[0].block.iter().all(Option::is_none));
    assert!(owners.machine.take_events().is_empty());
}

#[test]
fn raw_constructor_and_sdk_call_anchors_are_unchanged() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = source();
    for (pc, expected) in [
        (0x4FCF4, 0x0C013ED8),
        (0x4FD94, 0x0C019A2B),
        (0x4FDA0, 0x0C019843),
        (0x4FDA8, 0x0C0197F3),
        (0x4FDC8, 0xAE23000C),
        (0x4FDCC, 0xAE510004),
        (0x4FBBC, 0x0C013252),
        (0x4FBC8, 0x0C013245),
        (0x4FC08, 0x0C013245),
        (0x4FC50, 0x0C013245),
    ] {
        assert_eq!(word(&bytes, pc), expected, "instruction at {pc:X}");
    }
}
