//! Focused SDK reset checks against actual source modules and an explicit device mock.
use hp2_potter_actors::sound_sdk_control::Device;
use hp2_potter_actors::sound_sdk_pio::{self, BusyDevice};
use hp2_potter_actors::sound_sdk_reset::*;
use hp2_potter_actors::sound_sdk_transfer::SdkTransfer;

#[derive(Debug, PartialEq, Eq)]
enum MockEvent {
    Read(u32, u32),
    Write(u32, u32, u16),
    Busy(u32),
    Diagnostic(u32, u32, u32),
    DmaRead(u32),
    DmaWrite(u32, u32),
    Pre(u32, u32),
    CriticalEnter(u32),
    CallbackInstall(u32, u32),
    OpenEvent(u32, u32, u32, u32, u32, u32),
    EnableEvent(u32, u32),
    CriticalExit(u32),
}

#[derive(Default)]
struct Mock {
    events: Vec<MockEvent>,
    dma: u32,
    control: u16,
    status: u16,
    stuck: bool,
    fail: Option<u32>,
    next_handle: u32,
}

impl Mock {
    fn failed(&self, pc: u32) -> bool {
        self.fail == Some(pc)
    }
}

impl Device for Mock {
    type Error = &'static str;

    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        self.events.push(MockEvent::Read(pc, offset));
        if self.failed(pc) {
            return Err("device read");
        }
        Ok(if offset == 0x1AA {
            self.control
        } else {
            self.status
        })
    }

    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error> {
        self.events.push(MockEvent::Write(pc, offset, value));
        if self.failed(pc) {
            return Err("device write");
        }
        if offset == 0x1AA {
            self.control = value;
            if !self.stuck {
                self.status = 0;
            }
        }
        Ok(())
    }

    fn diagnostic(&mut self, pc: u32, format: u32, argument: u32) -> Result<(), Self::Error> {
        self.events
            .push(MockEvent::Diagnostic(pc, format, argument));
        if self.failed(pc) {
            Err("diagnostic")
        } else {
            Ok(())
        }
    }
}

impl BusyDevice for Mock {
    fn busy_6eac4(&mut self, pc: u32) -> Result<(), Self::Error> {
        self.events.push(MockEvent::Busy(pc));
        if self.failed(pc) { Err("busy") } else { Ok(()) }
    }
}

impl ResetDevice for Mock {
    fn read_dma_control(&mut self, pc: u32) -> Result<u32, Self::Error> {
        self.events.push(MockEvent::DmaRead(pc));
        if self.failed(pc) {
            Err("DMA read")
        } else {
            Ok(self.dma)
        }
    }

    fn write_dma_control(&mut self, pc: u32, value: u32) -> Result<(), Self::Error> {
        self.events.push(MockEvent::DmaWrite(pc, value));
        if self.failed(pc) {
            Err("DMA write")
        } else {
            self.dma = value;
            Ok(())
        }
    }

    fn call_5dd2c(&mut self, pc: u32, argument: u32) -> Result<(), Self::Error> {
        self.events.push(MockEvent::Pre(pc, argument));
        if self.failed(pc) { Err("pre") } else { Ok(()) }
    }

    fn critical_enter_679d8(&mut self, pc: u32) -> Result<(), Self::Error> {
        self.events.push(MockEvent::CriticalEnter(pc));
        if self.failed(pc) {
            Err("critical enter")
        } else {
            Ok(())
        }
    }

    fn callback_install_6f51c(&mut self, pc: u32, handler: u32) -> Result<(), Self::Error> {
        self.events.push(MockEvent::CallbackInstall(pc, handler));
        if self.failed(pc) {
            Err("callback install")
        } else {
            Ok(())
        }
    }

    fn open_event_6f914(
        &mut self,
        pc: u32,
        spec: u32,
        size: u32,
        mode: u32,
        flags: u32,
    ) -> Result<u32, Self::Error> {
        let handle = self.next_handle;
        self.events
            .push(MockEvent::OpenEvent(pc, spec, size, mode, flags, handle));
        if self.failed(pc) {
            Err("open event")
        } else {
            Ok(handle)
        }
    }

    fn enable_event_6f924(&mut self, pc: u32, handle: u32) -> Result<(), Self::Error> {
        self.events.push(MockEvent::EnableEvent(pc, handle));
        if self.failed(pc) {
            Err("enable event")
        } else {
            Ok(())
        }
    }

    fn critical_exit_67998(&mut self, pc: u32) -> Result<(), Self::Error> {
        self.events.push(MockEvent::CriticalExit(pc));
        if self.failed(pc) {
            Err("critical exit")
        } else {
            Ok(())
        }
    }
}

fn resource() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

fn fresh_state() -> ResetState {
    ResetState::from_us_gam(&resource()).unwrap()
}

fn stores(events: &[Event], pc: u32) -> Vec<Store> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Store(store) if store.pc == pc => Some(*store),
            _ => None,
        })
        .collect()
}

fn calls(events: &[Event]) -> Vec<Call> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Call(call) => Some(*call),
            _ => None,
        })
        .collect()
}

fn position(events: &[Event], wanted: &Event) -> usize {
    events.iter().position(|event| event == wanted).unwrap()
}

fn raw_word(bytes: &[u8], pc: u32) -> u32 {
    let index = (pc - 0xF800) as usize;
    u32::from_le_bytes(bytes[index..index + 4].try_into().unwrap())
}

fn assert_raw_store(bytes: &[u8], store: Store) {
    let word = raw_word(bytes, store.pc);
    let width = match word >> 26 {
        0x29 => 2,
        0x2B => 4,
        other => panic!("store PC {:X} has opcode {:X}, not SH/SW", store.pc, other),
    };
    assert_eq!(store.width, width, "width at {:X}", store.pc);
    let immediate = (word as u16) as i16 as i32;
    let base_register = (word >> 21) & 31;
    let previous = raw_word(bytes, store.pc - 4);
    let previous_is_lui = previous >> 26 == 0xF && ((previous >> 16) & 31) == base_register;
    let spu_offset = store.address.wrapping_sub(0x1F801C00);

    match store.pc {
        0x6BEC0 => {
            assert_eq!(immediate, 0);
            assert!((0x75A98..=0x75AC6).contains(&store.address));
            assert_eq!((store.address - 0x75A98) % 2, 0);
        }
        0x6E26C => {
            assert_eq!(immediate, 0);
            assert!((0x8BFF0..0x8C004).contains(&store.address));
            assert_eq!((store.address - 0x8BFF0) % 2, 0);
        }
        0x6BEFC | 0x6BF00 | 0x6BF04 | 0x6BF08 | 0x6BF0C => {
            assert_eq!(store.address, 0x75A80u32.wrapping_add_signed(immediate));
        }
        0x6BF98 => {
            assert_eq!(store.address, 0x75ACC);
        }
        0x6BFCC => {
            assert_eq!(store.address, 0x75A64);
        }
        0x6E2E4 | 0x6E2E8 | 0x6E2EC | 0x6E2F0 | 0x6E2F4 | 0x6E2F8 => {
            assert!(spu_offset < 24 * 16);
            assert_eq!(spu_offset % 16, immediate as u32);
        }
        0x6E950 | 0x6E96C => {
            assert_eq!(immediate, 0);
            assert_eq!(spu_offset % 2, 0);
        }
        _ if previous_is_lui => {
            let base = (previous & 0xFFFF) << 16;
            assert_eq!(
                store.address,
                base.wrapping_add_signed(immediate),
                "target at {:X}",
                store.pc
            );
        }
        _ if spu_offset < 0x1000 => {
            assert_eq!(spu_offset, immediate as u32, "SPU target at {:X}", store.pc);
        }
        _ => panic!("no raw target rule for emitted store {store:?}"),
    }
}

#[test]
fn complete_reset_has_source_order_all_voices_and_actual_sdk_owner() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock {
        dma: 0x12000,
        control: 0xC000,
        next_handle: 0x12345678,
        ..Mock::default()
    };
    let mut events = Vec::new();
    state
        .reset(0, &mut sdk, &mut mock, |event| events.push(event))
        .unwrap();

    let mut expected_voice = Vec::new();
    for voice in 0u32..24 {
        let base = voice * 16;
        for (pc, offset, value) in [
            (0x6E2E4, base, 0),
            (0x6E2E8, base + 2, 0),
            (0x6E2EC, base + 4, 0x3FFF),
            (0x6E2F0, base + 6, 0x200),
            (0x6E2F4, base + 8, 0),
            (0x6E2F8, base + 0xA, 0),
        ] {
            expected_voice.push((pc, 0x1F801C00 + offset, value));
        }
    }
    let actual_voice: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Store(store)
                if (0x6E2E4..=0x6E2F8).contains(&store.pc)
                    && store.address >= 0x1F801C00
                    && store.address < 0x1F801D80 =>
            {
                Some((store.pc, store.address, store.value))
            }
            _ => None,
        })
        .collect();
    assert_eq!(actual_voice, expected_voice);

    let direct_busy: Vec<_> = calls(&events)
        .into_iter()
        .filter_map(|call| match call {
            Call::Busy6eac4 { pc } => Some(pc),
            _ => None,
        })
        .collect();
    assert_eq!(
        direct_busy,
        [
            0x6E188, 0x6E320, 0x6E328, 0x6E330, 0x6E338, 0x6E350, 0x6E358, 0x6E360, 0x6E368,
        ]
    );
    assert!(
        position(
            &events,
            &Event::Store(Store {
                pc: 0x6E324,
                address: 0x1F801D8A,
                width: 2,
                value: 0xFF,
            })
        ) < position(&events, &Event::Call(Call::Busy6eac4 { pc: 0x6E320 }))
    );
    assert!(
        position(
            &events,
            &Event::Store(Store {
                pc: 0x6E354,
                address: 0x1F801D8E,
                width: 2,
                value: 0xFF,
            })
        ) < position(&events, &Event::Call(Call::Busy6eac4 { pc: 0x6E350 }))
    );

    let upload: Vec<_> = mock
        .events
        .iter()
        .filter_map(|event| match event {
            MockEvent::Write(0x6E424, 0x1A8, value) => Some(*value),
            _ => None,
        })
        .collect();
    assert_eq!(upload, [0x0707; 8]);
    let pitch = stores(&events, 0x6BEC0);
    assert_eq!(pitch.len(), 24);
    for (index, store) in pitch.iter().enumerate() {
        assert_eq!(store.address, 0x75AC6 - 2 * index as u32);
        assert_eq!((store.width, store.value), (2, 0xC000));
    }
    for voice in 0..24 {
        assert_eq!(state.pitch_base(voice), Ok(0xC000));
    }
    for index in 0..10 {
        assert_eq!(state.half(0x8BFF0 + 2 * index), Ok(0));
    }
    assert_eq!(state.word(0x75A78), Ok(0xFFFE));
    assert_eq!(state.word(0x75AC8), Ok(0));
    assert_eq!(state.word(0x7A90C), Ok(0));
    assert_eq!(state.word(0x7A910), Ok(0));
    assert_eq!(state.word(0x7A914), Ok(0));
    assert_eq!(sdk.half(0), Ok(0x200));
    assert_eq!(sdk.word(0x1C), Ok(1));
    assert_eq!(sdk.word(0x20), Ok(0));
    assert_eq!(sdk.word(0x24), Ok(0));
    assert_eq!(mock.dma, 0x12000 | 0xB0000);

    let call_list = calls(&events);
    assert!(call_list.contains(&Call::Pre5dd2c {
        pc: 0x6BE9C,
        argument: 0,
    }));
    assert!(call_list.contains(&Call::Pio6e3b4 {
        pc: 0x6E2C4,
        source: 0x7A4DC,
        bytes: 16,
    }));
    assert!(call_list.contains(&Call::CriticalEnter679d8 { pc: 0x6BF94 }));
    assert!(call_list.contains(&Call::CallbackInstall6f51c {
        pc: 0x6BFA0,
        handler: 0x6E574,
    }));
    assert!(call_list.contains(&Call::OpenEvent6f914 {
        pc: 0x6BFB8,
        handle: 0x12345678,
    }));
    assert!(call_list.contains(&Call::EnableEvent6f924 {
        pc: 0x6BFC8,
        handle: 0x12345678,
    }));
    assert!(call_list.contains(&Call::CriticalExit67998 { pc: 0x6BFD0 }));
    assert!(
        position(
            &events,
            &Event::Store(Store {
                pc: 0x6BF98,
                address: 0x75ACC,
                width: 4,
                value: 1,
            })
        ) < position(
            &events,
            &Event::Call(Call::CriticalEnter679d8 { pc: 0x6BF94 })
        )
    );
    assert!(
        position(
            &events,
            &Event::Store(Store {
                pc: 0x6BFCC,
                address: 0x75A64,
                width: 4,
                value: 0x12345678,
            })
        ) < position(
            &events,
            &Event::Call(Call::EnableEvent6f924 {
                pc: 0x6BFC8,
                handle: 0x12345678
            })
        )
    );
    assert_eq!(state.word(0x75A64), Ok(0x12345678));
    assert_eq!(state.word(0x75ACC), Ok(1));
    assert!(
        stores(&events, 0x6E950)
            .iter()
            .any(|store| { (store.address, store.width, store.value) == (0x1F801DA2, 2, 0xFFFE) })
    );
    assert_eq!(
        mock.events
            .iter()
            .filter(|event| matches!(event, MockEvent::Read(0x6E1F0, _)))
            .count(),
        0
    );
    assert!(!state.is_terminal());
}

#[test]
fn every_emitted_store_matches_raw_instruction_width_and_operand_target() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = resource();
    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock::default();
    let mut events = Vec::new();
    state
        .reset(0, &mut sdk, &mut mock, |event| events.push(event))
        .unwrap();
    write_6e934(&mut mock, &sdk, 0xD1, 0xFFFE, 1, |event| events.push(event)).unwrap();
    let mut checked = 0usize;
    for store in events.into_iter().filter_map(|event| match event {
        Event::Store(store) => Some(store),
        _ => None,
    }) {
        assert_raw_store(&bytes, store);
        checked += 1;
    }
    assert!(checked > 200, "only {checked} emitted stores were covered");
}

#[test]
fn repeated_reset_is_allowed_but_failed_reset_is_terminal_with_prefix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock::default();
    let mut first = Vec::new();
    state
        .reset(0, &mut sdk, &mut mock, |event| first.push(event))
        .unwrap();
    let mut second = Vec::new();
    state
        .reset(0, &mut sdk, &mut mock, |event| second.push(event))
        .unwrap();
    assert_eq!(stores(&first, 0x6BEC0).len(), 24);
    assert_eq!(stores(&second, 0x6BEC0).len(), 24);
    assert_eq!(stores(&first, 0x6BF98).len(), 1);
    assert!(stores(&second, 0x6BF98).is_empty());
    assert!(!calls(&second).contains(&Call::CriticalEnter679d8 { pc: 0x6BF94 }));
    assert_eq!(
        mock.events
            .iter()
            .filter(|event| matches!(event, MockEvent::CriticalEnter(_)))
            .count(),
        1
    );

    let mut failed = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock {
        fail: Some(0x6E2F0),
        ..Mock::default()
    };
    let mut events = Vec::new();
    assert_eq!(
        failed.reset(0, &mut sdk, &mut mock, |event| events.push(event)),
        Err(Error::Device {
            pc: 0x6E2F0,
            error: "device write",
        })
    );
    assert!(failed.is_terminal());
    assert_eq!(stores(&events, 0x6E2E4).len(), 1);
    assert_eq!(stores(&events, 0x6E2E8).len(), 1);
    assert_eq!(stores(&events, 0x6E2EC).len(), 1);
    assert!(stores(&events, 0x6E2F0).is_empty());
    let before = mock.events.len();
    assert_eq!(
        failed.reset(0, &mut sdk, &mut mock, |_| {}),
        Err(Error::Terminal)
    );
    assert_eq!(mock.events.len(), before);
}

#[test]
fn nonzero_argument_skips_only_variant_and_pitch_fill() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock::default();
    let mut events = Vec::new();
    state
        .reset(0x12345678, &mut sdk, &mut mock, |event| events.push(event))
        .unwrap();
    assert!(stores(&events, 0x6BEC0).is_empty());
    assert!(stores(&events, 0x6E2E4).is_empty());
    assert!(stores(&events, 0x6E31C).is_empty());
    assert!(stores(&events, 0x6E34C).is_empty());
    assert!(!calls(&events).contains(&Call::Pio6e3b4 {
        pc: 0x6E2C4,
        source: 0x7A4DC,
        bytes: 16,
    }));
    assert_eq!(
        calls(&events)
            .into_iter()
            .filter_map(|call| match call {
                Call::Busy6eac4 { pc } => Some(pc),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [0x6E188]
    );
    assert!(calls(&events).contains(&Call::Pre5dd2c {
        pc: 0x6BE9C,
        argument: 0x12345678,
    }));
    assert!(
        stores(&events, 0x6E38C)
            .iter()
            .any(|store| store.value == 0xC000)
    );
    assert_eq!(state.half(0x8BFF0), Ok(0));
}

#[test]
fn initial_dma_device_and_busy_failures_retain_exact_prefix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (pc, expected_events) in [(0x6BE9C, 0), (0x6E150, 1), (0x6E15C, 2)] {
        let mut state = fresh_state();
        let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
        let mut mock = Mock {
            fail: Some(pc),
            ..Mock::default()
        };
        let mut events = Vec::new();
        assert!(matches!(
            state.reset(0, &mut sdk, &mut mock, |event| events.push(event)),
            Err(Error::Device { pc: failed, .. }) if failed == pc
        ));
        assert_eq!(events.len(), expected_events);
        assert!(state.is_terminal());
    }

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock {
        fail: Some(0x6E180),
        ..Mock::default()
    };
    let mut events = Vec::new();
    assert_eq!(
        state.reset(0, &mut sdk, &mut mock, |event| events.push(event)),
        Err(Error::Device {
            pc: 0x6E180,
            error: "device write",
        })
    );
    assert!(stores(&events, 0x6E180).is_empty());
    assert_eq!(stores(&events, 0x6E16C).len(), 1);
    assert_eq!(stores(&events, 0x6E174).len(), 1);
    assert_eq!(stores(&events, 0x6E17C).len(), 1);

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock {
        fail: Some(0x6E188),
        ..Mock::default()
    };
    let mut events = Vec::new();
    assert_eq!(
        state.reset(0, &mut sdk, &mut mock, |event| events.push(event)),
        Err(Error::Device {
            pc: 0x6E188,
            error: "busy",
        })
    );
    assert_eq!(
        events.last(),
        Some(&Event::Store(Store {
            pc: 0x6E18C,
            address: 0x1F801DAA,
            width: 2,
            value: 0,
        }))
    );
    assert!(!calls(&events).contains(&Call::Busy6eac4 { pc: 0x6E188 }));
}

#[test]
fn nested_pio_and_callback_failures_do_not_roll_back_or_fake_calls() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock {
        fail: Some(0x6E3EC),
        ..Mock::default()
    };
    let mut events = Vec::new();
    assert_eq!(
        state.reset(0, &mut sdk, &mut mock, |event| events.push(event)),
        Err(Error::Pio(sound_sdk_pio::Error::Device("busy")))
    );
    assert!(!calls(&events).contains(&Call::Pio6e3b4 {
        pc: 0x6E2C4,
        source: 0x7A4DC,
        bytes: 16,
    }));
    assert_eq!(sdk.half(0), Ok(0x200));

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock {
        fail: Some(0x6BFA0),
        ..Mock::default()
    };
    let mut events = Vec::new();
    assert_eq!(
        state.reset(0, &mut sdk, &mut mock, |event| events.push(event)),
        Err(Error::Device {
            pc: 0x6BFA0,
            error: "callback install",
        })
    );
    assert_eq!(stores(&events, 0x6BEC0).len(), 24);
    assert_eq!(state.word(0x75ACC), Ok(1));
    assert!(!calls(&events).contains(&Call::CallbackInstall6f51c {
        pc: 0x6BFA0,
        handler: 0x6E574,
    }));
    assert!(stores(&events, 0x6BEF0).is_empty());

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock {
        fail: Some(0x6E950),
        ..Mock::default()
    };
    let mut events = Vec::new();
    assert_eq!(
        state.reset(0, &mut sdk, &mut mock, |event| events.push(event)),
        Err(Error::Device {
            pc: 0x6E950,
            error: "device write",
        })
    );
    assert_eq!(state.word(0x75A78), Ok(0xFFFE));
    assert!(stores(&events, 0x6E950).is_empty());
    assert!(stores(&events, 0x6BF24).is_empty());
}

#[test]
fn event_open_and_enable_failures_preserve_gate_and_handle_prefixes() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (pc, message) in [(0x6BFB8, "open event"), (0x6BFC8, "enable event")] {
        let mut state = fresh_state();
        let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
        let mut mock = Mock {
            next_handle: 0xABCDEF00,
            fail: Some(pc),
            ..Mock::default()
        };
        let mut events = Vec::new();
        assert_eq!(
            state.reset(0, &mut sdk, &mut mock, |event| events.push(event)),
            Err(Error::Device { pc, error: message })
        );
        assert!(state.is_terminal());
        assert_eq!(state.word(0x75ACC), Ok(1));
        if pc == 0x6BFB8 {
            assert_eq!(state.word(0x75A64), Ok(0));
            assert!(stores(&events, 0x6BFCC).is_empty());
            assert!(!calls(&events).contains(&Call::EnableEvent6f924 {
                pc: 0x6BFC8,
                handle: 0xABCDEF00,
            }));
        } else {
            assert_eq!(state.word(0x75A64), Ok(0xABCDEF00));
            assert_eq!(stores(&events, 0x6BFCC).len(), 1);
        }
        assert!(stores(&events, 0x6BEF0).is_empty());
    }
}

#[test]
fn initial_status_budget_diagnostic_continues_but_its_failure_is_real() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock {
        status: 1,
        stuck: true,
        ..Mock::default()
    };
    let mut events = Vec::new();
    state
        .reset(1, &mut sdk, &mut mock, |event| events.push(event))
        .unwrap();
    assert_eq!(
        mock.events
            .iter()
            .filter(|event| matches!(event, MockEvent::Read(0x6E1F0, _)))
            .count(),
        0xF00
    );
    assert!(calls(&events).contains(&Call::Diagnostic {
        pc: 0x6E1D4,
        format: 0x7C8C8,
        argument: 0x7C8D8,
    }));
    assert!(!state.is_terminal());

    let mut state = fresh_state();
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock {
        status: 1,
        stuck: true,
        fail: Some(0x6E1D4),
        ..Mock::default()
    };
    let mut events = Vec::new();
    assert_eq!(
        state.reset(1, &mut sdk, &mut mock, |event| events.push(event)),
        Err(Error::Device {
            pc: 0x6E1D4,
            error: "diagnostic",
        })
    );
    assert!(state.is_terminal());
    assert!(!calls(&events).contains(&Call::Diagnostic {
        pc: 0x6E1D4,
        format: 0x7C8C8,
        argument: 0x7C8D8,
    }));
    assert!(!calls(&events).contains(&Call::CriticalEnter679d8 { pc: 0x6BF94 }));
}

#[test]
fn resource_and_bss_validity_are_checked_not_invented() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    assert!(matches!(
        ResetState::from_us_gam(&[]),
        Err(ResourceError::Truncated { .. })
    ));
    let mut state = fresh_state();
    assert_eq!(
        state.half(0x8BFF0),
        Err(AccessError::Unknown {
            address: 0x8BFF0,
            width: 2,
        })
    );
    assert_eq!(
        state.half(0x75A65),
        Err(AccessError::Unaligned {
            address: 0x75A65,
            width: 2,
        })
    );
    assert_eq!(
        state.word(0x75AD0),
        Err(AccessError::OutOfRange {
            address: 0x75AD0,
            width: 4,
        })
    );
    assert!(matches!(
        state.pitch_base(24),
        Err(AccessError::OutOfRange { .. })
    ));
    let mut sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    state
        .reset(1, &mut sdk, &mut Mock::default(), |_| {})
        .unwrap();
    assert_eq!(state.half(0x8BFF0), Ok(0));
    assert_eq!(state.word(0x8C000), Ok(0));
}

#[test]
fn direct_6e934_write_uses_device_and_actual_sdk_shift_mask() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let sdk = SdkTransfer::from_us_gam(&resource()).unwrap();
    let mut mock = Mock::default();
    let mut events = Vec::new();
    write_6e934(&mut mock, &sdk, 0xD1, 0xFFFE, 0, |event| events.push(event)).unwrap();
    assert!(
        mock.events
            .contains(&MockEvent::Write(0x6E950, 0x1A2, 0xFFFE))
    );
    let mut shifted = resource();
    shifted[0x7A4C4 - 0xF800..0x7A4C8 - 0xF800].copy_from_slice(&35u32.to_le_bytes());
    let sdk = SdkTransfer::from_us_gam(&shifted).unwrap();
    write_6e934(&mut mock, &sdk, 0xD1, 0xFFFE, 1, |event| events.push(event)).unwrap();
    assert!(
        mock.events
            .contains(&MockEvent::Write(0x6E96C, 0x1A2, 0x1FFF))
    );
    assert!(events.iter().any(|event| {
        *event
            == Event::Store(Store {
                pc: 0x6E96C,
                address: 0x1F801DA2,
                width: 2,
                value: 0x1FFF,
            })
    }));
}

#[test]
fn source_binary_anchors_cover_calls_widths_delay_slots_and_immutable_bytes() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = resource();
    for (pc, word) in [
        (0x6BE9C, 0x0C01774B),
        (0x6BEA4, 0x0C01B84D),
        (0x6BEC0, 0xA4440000),
        (0x6BF98, 0xAC225ACC),
        (0x6BFCC, 0xAC245A64),
        (0x6BF18, 0x0C01BA4D),
        (0x6E950, 0xA4450000),
        (0x6E968, 0x00651806),
        (0x6E96C, 0xA4430000),
        (0x6E150, 0x8C820000),
        (0x6E15C, 0xAC820000),
        (0x6E1BC, 0x2C620F01),
        (0x6E1D4, 0x0C018367),
        (0x6E1F0, 0x944201AE),
        (0x6E2E4, 0xA4600000),
        (0x6E2EC, 0xA4660004),
        (0x6E2F0, 0xA4650006),
        (0x6E31C, 0xA4510188),
        (0x6E354, 0xA450018E),
        (0x6E38C, 0xA48301AA),
    ] {
        let index = pc - 0xF800;
        assert_eq!(
            u32::from_le_bytes(bytes[index..index + 4].try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
    assert_eq!(&bytes[0x7A4DC - 0xF800..0x7A4EC - 0xF800], &[7; 16]);
    assert_eq!(
        u32::from_le_bytes(
            bytes[0x7A4FC - 0xF800..0x7A500 - 0xF800]
                .try_into()
                .unwrap()
        ),
        0xFFFE
    );
}
