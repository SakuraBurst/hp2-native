//! Independent source-backed tests for the bounded DMA ISR.
use hp2_potter_actors::sound_kernel_callbacks::{Backend as KernelBackend, KernelState};
use hp2_potter_actors::sound_kernel_dma::{
    Backend as DmaBackend, Error, Isr, IsrEvent, ResourceError, Summary,
};
use std::collections::BTreeMap;

const DICR: u32 = 0x1F80_10F4;
const CHANNEL_BASE: u32 = 0x1F80_1080;
const CALLBACK_A: u32 = 0xA000;
const CALLBACK_B: u32 = 0xB000;

#[derive(Clone, Debug, PartialEq, Eq)]
enum MockEvent {
    Read(u32, u32),
    Write(u32, u32, u32),
    Service(u32),
    Callback(u32, u32),
    Diagnostic(u32, u32, Vec<u32>),
}

#[derive(Clone, Copy, Debug)]
enum CallbackAction {
    SetDicr(u32),
    Install { index: u32, callback: u32 },
}

#[derive(Default)]
struct Mock {
    events: Vec<MockEvent>,
    halves: BTreeMap<u32, u16>,
    words: BTreeMap<u32, u32>,
    fail: Option<u32>,
    actions: BTreeMap<u32, Vec<CallbackAction>>,
}

impl Mock {
    fn service(&mut self, pc: u32) -> Result<(), &'static str> {
        self.events.push(MockEvent::Service(pc));
        if self.fail == Some(pc) {
            Err("service")
        } else {
            Ok(())
        }
    }

    fn callbacks(&self) -> Vec<u32> {
        self.events
            .iter()
            .filter_map(|event| match event {
                MockEvent::Callback(_, address) => Some(*address),
                _ => None,
            })
            .collect()
    }

    fn read_pcs(&self) -> Vec<u32> {
        self.events
            .iter()
            .filter_map(|event| match event {
                MockEvent::Read(pc, _) => Some(*pc),
                _ => None,
            })
            .collect()
    }

    fn diagnostics(&self) -> Vec<(u32, u32, Vec<u32>)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                MockEvent::Diagnostic(pc, format, args) => Some((*pc, *format, args.clone())),
                _ => None,
            })
            .collect()
    }
}

impl KernelBackend for Mock {
    type Error = &'static str;

    fn read_half(&mut self, pc: u32, address: u32) -> Result<u16, Self::Error> {
        self.events.push(MockEvent::Read(pc, address));
        if self.fail == Some(pc) {
            return Err("read half");
        }
        Ok(self.halves.get(&address).copied().unwrap_or(0))
    }

    fn write_half(
        &mut self,
        pc: u32,
        address: u32,
        value: u16,
    ) -> Result<Option<u16>, Self::Error> {
        self.events
            .push(MockEvent::Write(pc, address, u32::from(value)));
        if self.fail == Some(pc) {
            return Err("write half");
        }
        let previous = self.halves.insert(address, value);
        Ok(previous)
    }

    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        self.events.push(MockEvent::Read(pc, address));
        if self.fail == Some(pc) {
            return Err("read word");
        }
        Ok(self.words.get(&address).copied().unwrap_or(0))
    }

    fn write_word(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
    ) -> Result<Option<u32>, Self::Error> {
        self.events.push(MockEvent::Write(pc, address, value));
        if self.fail == Some(pc) {
            return Err("write word");
        }
        let previous = self.words.get(&address).copied().unwrap_or(0);
        let next = if address == DICR {
            (value & 0x80FF_FFFF) | (previous & 0x7F00_0000 & !(value & 0x7F00_0000))
        } else {
            value
        };
        self.words.insert(address, next);
        Ok(Some(previous))
    }

    fn critical_enter_679d8(&mut self, pc: u32) -> Result<(), Self::Error> {
        self.service(pc)
    }

    fn critical_exit_67998(&mut self, pc: u32) -> Result<(), Self::Error> {
        self.service(pc)
    }

    fn custom_exit_from_exception_675a8(
        &mut self,
        pc: u32,
        _continuation: &hp2_potter_actors::sound_kernel_callbacks::NativeContinuation,
    ) -> Result<(), Self::Error> {
        self.service(pc)
    }

    fn cd_remove_67980(&mut self, pc: u32) -> Result<(), Self::Error> {
        self.service(pc)
    }

    fn change_clear_pad_679b8(&mut self, pc: u32, _value: u32) -> Result<(), Self::Error> {
        self.service(pc)
    }

    fn change_clear_rcnt_679c8(
        &mut self,
        pc: u32,
        _first: u32,
        _second: u32,
    ) -> Result<(), Self::Error> {
        self.service(pc)
    }

    fn invoke_callback(
        &mut self,
        pc: u32,
        address: u32,
        state: &mut KernelState,
    ) -> Result<(), Self::Error> {
        self.events.push(MockEvent::Callback(pc, address));
        if self.fail == Some(pc) || self.fail == Some(address) {
            return Err("callback");
        }
        for action in self.actions.remove(&address).unwrap_or_default() {
            match action {
                CallbackAction::SetDicr(value) => {
                    self.words.insert(DICR, value);
                }
                CallbackAction::Install { index, callback } => {
                    state.register_678a4(index, callback, self, |_| {}).unwrap();
                }
            }
        }
        Ok(())
    }
}

impl DmaBackend for Mock {
    fn diagnostic_60d9c(&mut self, pc: u32, format: u32, args: &[u32]) -> Result<(), Self::Error> {
        self.events
            .push(MockEvent::Diagnostic(pc, format, args.to_vec()));
        if self.fail == Some(pc) {
            Err("diagnostic")
        } else {
            Ok(())
        }
    }
}

fn resource() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

fn initialized() -> (KernelState, Mock) {
    let mut state = KernelState::from_us_gam(&resource()).unwrap();
    let mut backend = Mock::default();
    assert_eq!(state.reset_5dd2c(&mut backend, |_| {}), Ok(0x73988));
    backend.events.clear();
    (state, backend)
}

fn isr() -> Isr {
    Isr::from_us_gam(&resource()).unwrap()
}

fn run(
    isr: &mut Isr,
    state: &mut KernelState,
    backend: &mut Mock,
    pass_budget: u32,
) -> (Result<Summary, Error<&'static str>>, Vec<IsrEvent>) {
    let mut events = Vec::new();
    let result = isr.run(state, backend, pass_budget, |event| events.push(event));
    (result, events)
}

fn install(state: &mut KernelState, backend: &mut Mock, index: u32, callback: u32) {
    assert_eq!(
        state.register_678a4(index, callback, backend, |_| {}),
        Ok(0)
    );
}

fn hardware_writes(events: &[IsrEvent]) -> Vec<(u32, Option<u32>, u32)> {
    events
        .iter()
        .filter_map(|event| match event {
            IsrEvent::HardwareWrite {
                pc,
                previous,
                value,
                ..
            } => Some((*pc, *previous, *value)),
            _ => None,
        })
        .collect()
}

#[test]
fn outer_passes_reread_only_after_inner_loop_and_accept_injected_flags() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut state, mut backend) = initialized();
    install(&mut state, &mut backend, 0, CALLBACK_A);
    install(&mut state, &mut backend, 2, CALLBACK_B);
    backend
        .actions
        .insert(CALLBACK_A, vec![CallbackAction::SetDicr(0x0500_0000)]);
    backend.words.insert(DICR, 0x0500_0000);
    backend.events.clear();

    let (result, events) = run(&mut isr(), &mut state, &mut backend, 4);
    assert_eq!(
        result,
        Ok(Summary {
            callbacks: 3,
            diagnostics: 0,
            channel_reads: 0,
            passes: 2,
        })
    );
    assert_eq!(backend.callbacks(), [CALLBACK_A, CALLBACK_B, CALLBACK_A]);
    assert_eq!(
        backend.read_pcs(),
        [
            0x6774C, 0x677A4, 0x677A4, 0x677E8, 0x677A4, 0x677E8, 0x6780C, 0x67824,
        ]
    );
    assert_eq!(
        hardware_writes(&events),
        [
            (0x677B0, Some(0x0500_0000), 0x0100_0000),
            (0x677B0, Some(0x0500_0000), 0x0400_0000),
            (0x677B0, Some(0x0100_0000), 0x0100_0000),
        ]
    );
    assert!(matches!(
        events[3],
        IsrEvent::Callback {
            address: CALLBACK_A,
            ..
        }
    ));
}

#[test]
fn stale_snapshot_ack_uses_current_and_mask_not_an_or_of_the_old_flag() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut state, mut backend) = initialized();
    install(&mut state, &mut backend, 0, CALLBACK_A);
    install(&mut state, &mut backend, 2, CALLBACK_B);
    backend
        .actions
        .insert(CALLBACK_A, vec![CallbackAction::SetDicr(0)]);
    backend.words.insert(DICR, 0x0500_0000);
    backend.events.clear();

    let (result, events) = run(&mut isr(), &mut state, &mut backend, 1);
    assert_eq!(result.unwrap().passes, 1);
    assert_eq!(backend.callbacks(), [CALLBACK_A, CALLBACK_B]);
    assert_eq!(
        hardware_writes(&events),
        [
            (0x677B0, Some(0x0500_0000), 0x0100_0000),
            (0x677B0, Some(0), 0),
        ]
    );
}

#[test]
fn null_callback_is_acknowledged_without_invocation() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut state, mut backend) = initialized();
    backend.words.insert(DICR, 0x4000_0000);
    backend.events.clear();

    let (result, events) = run(&mut isr(), &mut state, &mut backend, 1);
    assert_eq!(
        result,
        Ok(Summary {
            callbacks: 0,
            diagnostics: 0,
            channel_reads: 0,
            passes: 1,
        })
    );
    assert!(backend.callbacks().is_empty());
    assert_eq!(
        hardware_writes(&events),
        [(0x677B0, Some(0x4000_0000), 0x4000_0000)]
    );
    assert_eq!(backend.words.get(&DICR), Some(&0));
}

#[test]
fn earlier_callback_can_install_a_later_callback_in_the_same_snapshot() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut state, mut backend) = initialized();
    install(&mut state, &mut backend, 0, CALLBACK_A);
    backend.actions.insert(
        CALLBACK_A,
        vec![CallbackAction::Install {
            index: 1,
            callback: CALLBACK_B,
        }],
    );
    backend.words.insert(DICR, 0x0300_0000);
    backend.events.clear();

    let (result, _) = run(&mut isr(), &mut state, &mut backend, 1);
    assert_eq!(result.unwrap().callbacks, 2);
    assert_eq!(backend.callbacks(), [CALLBACK_A, CALLBACK_B]);
    assert_eq!(state.callback_678a4(1), Ok(CALLBACK_B));
}

fn check_diagnostics(initial: u32, second_read: bool) {
    let (mut state, mut backend) = initialized();
    backend.words.insert(DICR, initial);
    for index in 0u32..7 {
        backend
            .words
            .insert(CHANNEL_BASE + index * 16, 0x1000 + index);
    }
    backend.events.clear();

    let (result, events) = run(&mut isr(), &mut state, &mut backend, 0);
    assert_eq!(
        result,
        Ok(Summary {
            callbacks: 0,
            diagnostics: 8,
            channel_reads: 7,
            passes: 0,
        })
    );
    let diagnostics = backend.diagnostics();
    assert_eq!(diagnostics.len(), 8);
    assert_eq!(diagnostics[0], (0x67844, 0x7C388, vec![initial]));
    for (index, diagnostic) in diagnostics[1..].iter().enumerate() {
        let index = index as u32;
        assert_eq!(diagnostic, &(0x6786C, 0x7C3A4, vec![index, 0x1000 + index]));
    }
    let channel_reads: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            IsrEvent::Read {
                pc: 0x67868,
                address,
                value,
            } => Some((*address, *value)),
            _ => None,
        })
        .collect();
    assert_eq!(channel_reads.len(), 7);
    for (index, (address, value)) in channel_reads.into_iter().enumerate() {
        let index = index as u32;
        assert_eq!(address, CHANNEL_BASE + index * 16);
        assert_eq!(value, 0x1000 + index);
    }
    assert_eq!(backend.read_pcs().contains(&0x67824), second_read);
    assert!(!backend.read_pcs().contains(&0x677E8));
}

#[test]
fn diagnostic_shortcircuit_and_second_read_each_dump_all_channels() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    check_diagnostics(0x8000_0000, false);
    check_diagnostics(0x8000, true);
}

#[test]
fn pass_budget_counts_full_outer_passes_and_failure_is_terminal() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut state, mut backend) = initialized();
    backend.events.clear();
    let (result, _) = run(&mut isr(), &mut state, &mut backend, 0);
    assert_eq!(result, Ok(Summary::default()));
    assert_eq!(backend.read_pcs(), [0x6774C, 0x6780C, 0x67824]);

    let (mut state, mut backend) = initialized();
    backend.words.insert(DICR, 0x0100_0000);
    backend.events.clear();
    let mut bounded = isr();
    let (result, _) = run(&mut bounded, &mut state, &mut backend, 0);
    assert_eq!(result, Err(Error::PassLimit { passes: 0 }));
    assert_eq!(backend.read_pcs(), [0x6774C]);
    let count = backend.events.len();
    assert_eq!(
        run(&mut bounded, &mut state, &mut backend, 10).0,
        Err(Error::Terminal)
    );
    assert_eq!(backend.events.len(), count);

    let (mut state, mut backend) = initialized();
    install(&mut state, &mut backend, 0, CALLBACK_A);
    backend
        .actions
        .insert(CALLBACK_A, vec![CallbackAction::SetDicr(0x0100_0000)]);
    backend.words.insert(DICR, 0x0100_0000);
    backend.events.clear();
    let mut bounded = isr();
    let (result, _) = run(&mut bounded, &mut state, &mut backend, 1);
    assert_eq!(result, Err(Error::PassLimit { passes: 1 }));
    assert_eq!(backend.callbacks(), [CALLBACK_A]);
    assert_eq!(backend.read_pcs(), [0x6774C, 0x677A4, 0x677E8]);
    assert_eq!(
        run(&mut bounded, &mut state, &mut backend, 10).0,
        Err(Error::Terminal)
    );
}

#[test]
fn continuation_identity_is_required_and_foreign_kernel_has_no_effects() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut state, mut backend) = initialized();
    let mut bound = isr();
    assert_eq!(
        run(&mut bound, &mut state, &mut backend, 0).0,
        Ok(Summary::default())
    );
    assert_eq!(
        run(&mut bound, &mut state, &mut backend, 0).0,
        Ok(Summary::default())
    );

    let (mut foreign, foreign_backend) = initialized();
    backend.events.clear();
    assert_eq!(
        run(&mut bound, &mut foreign, &mut backend, 0).0,
        Err(Error::ForeignKernel)
    );
    assert!(backend.events.is_empty());
    assert!(foreign_backend.events.is_empty());

    let mut fresh = KernelState::from_us_gam(&resource()).unwrap();
    let mut fresh_backend = Mock::default();
    assert_eq!(
        run(&mut isr(), &mut fresh, &mut fresh_backend, 0).0,
        Err(Error::MissingContinuation)
    );
    assert!(fresh_backend.events.is_empty());
}

#[test]
fn callback_and_write_failures_retain_exact_completed_prefixes() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut state, mut backend) = initialized();
    install(&mut state, &mut backend, 0, CALLBACK_A);
    backend.words.insert(DICR, 0x0100_0000);
    backend.fail = Some(CALLBACK_A);
    backend.events.clear();
    let mut failing = isr();
    let (result, events) = run(&mut failing, &mut state, &mut backend, 1);
    assert_eq!(
        result,
        Err(Error::Backend {
            pc: 0x677C4,
            error: "callback",
        })
    );
    assert_eq!(backend.words.get(&DICR), Some(&0));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, IsrEvent::Callback { .. }))
    );
    assert!(matches!(
        events.last(),
        Some(IsrEvent::HardwareWrite { pc: 0x677B0, .. })
    ));
    let count = backend.events.len();
    assert_eq!(
        run(&mut failing, &mut state, &mut backend, 1).0,
        Err(Error::Terminal)
    );
    assert_eq!(backend.events.len(), count);

    let (mut state, mut backend) = initialized();
    install(&mut state, &mut backend, 0, CALLBACK_A);
    backend.words.insert(DICR, 0x0100_0000);
    backend.fail = Some(0x677B0);
    backend.events.clear();
    let (result, events) = run(&mut isr(), &mut state, &mut backend, 1);
    assert_eq!(
        result,
        Err(Error::Backend {
            pc: 0x677B0,
            error: "write word",
        })
    );
    assert!(backend.callbacks().is_empty());
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, IsrEvent::HardwareWrite { .. }))
    );
    assert_eq!(backend.words.get(&DICR), Some(&0x0100_0000));
}

#[test]
fn diagnostic_failures_do_not_fabricate_completed_calls_or_channel_reads() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (fail_pc, expected_error, expected_diagnostics, expected_channel_reads) in [
        (0x67840, "read word", 0, 0),
        (0x67844, "diagnostic", 1, 0),
        (0x6786C, "diagnostic", 2, 1),
    ] {
        let (mut state, mut backend) = initialized();
        backend.words.insert(DICR, 0x8000_0000);
        backend.fail = Some(fail_pc);
        backend.events.clear();
        let mut failing = isr();
        let (result, events) = run(&mut failing, &mut state, &mut backend, 0);
        assert_eq!(
            result,
            Err(Error::Backend {
                pc: fail_pc,
                error: expected_error,
            })
        );
        assert_eq!(backend.diagnostics().len(), expected_diagnostics);
        assert_eq!(
            backend
                .events
                .iter()
                .filter(|event| matches!(event, MockEvent::Read(0x67868, _)))
                .count(),
            expected_channel_reads
        );
        let completed_diagnostics = events
            .iter()
            .filter(|event| matches!(event, IsrEvent::Diagnostic { .. }))
            .count();
        assert_eq!(
            completed_diagnostics,
            expected_diagnostics.saturating_sub(1)
        );
        let count = backend.events.len();
        assert_eq!(
            run(&mut failing, &mut state, &mut backend, 0).0,
            Err(Error::Terminal)
        );
        assert_eq!(backend.events.len(), count);
    }
}

#[test]
fn resource_validation_distinguishes_truncation_from_actual_pointer() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    assert!(matches!(
        Isr::from_us_gam(&[]),
        Err(ResourceError::Truncated)
    ));
    let mut bytes = resource();
    let offset = usize::try_from(0x75608 - 0xF800).unwrap();
    bytes[offset..offset + 4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    assert!(matches!(
        Isr::from_us_gam(&bytes),
        Err(ResourceError::ChannelBase {
            actual: 0x1234_5678
        })
    ));
}

#[test]
fn source_words_independently_anchor_loop_ack_and_diagnostic_layout() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = resource();
    let anchors = [
        (0x6774C, 0x8C42_0000),
        (0x67754, 0x0002_1602),
        (0x67758, 0x3051_007F),
        (0x677A4, 0x8C83_0000),
        (0x677AC, 0x0062_1824),
        (0x677B0, 0xAC83_0000),
        (0x677B4, 0x8E42_0000),
        (0x677C4, 0x0040_F809),
        (0x677D8, 0x2610_0001),
        (0x677E8, 0x8C42_0000),
        (0x6780C, 0x8CA2_0000),
        (0x67824, 0x8CA2_0000),
        (0x6782C, 0x3042_8000),
        (0x67840, 0x8CA5_0000),
        (0x67844, 0x0C01_8367),
        (0x67868, 0x8C66_0000),
        (0x6786C, 0x0C01_8367),
    ];
    for (address, expected) in anchors {
        let offset = usize::try_from(address - 0xF800).unwrap();
        let actual = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected, "source instruction at {address:05X}");
    }
}
