//! Focused SDK DMA source-order, polling and failure-prefix checks.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use hp2_potter_actors::{sound_sdk_control, sound_sdk_dma, sound_sdk_pio, sound_sdk_transfer};

use std::collections::BTreeMap;

use sound_sdk_control::Device;
use sound_sdk_dma::{
    Completion, CompletionError, DMA_STATE_BYTES, DMA_TIMEOUT, DMA4_BCR, DMA4_CHCR, DMA4_MADR,
    DmaDevice, DmaState, Error, Event, SPU_DELAY,
};
use sound_sdk_pio::BusyDevice;
use sound_sdk_transfer::SdkTransfer;

const SOURCE_US_GAM_SHA256: &str =
    "958fcb959f73c08f88fd8bc66a973cfa7dd10543df62d3110b4413bc2531d51f";
const SOURCE_ELF_SHA256: &str = "49b99e69fb9e3d038016d514a4699d7bbcf32e8054a4dd728740068f77727dc5";

fn gam() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

fn make_sdk() -> SdkTransfer {
    SdkTransfer::from_us_gam(&gam()).unwrap()
}

fn make_state() -> DmaState {
    DmaState::from_us_gam(&gam()).unwrap()
}

#[derive(Default)]
struct Io {
    cursor: u16,
    control: u16,
    status: u16,
    words: BTreeMap<u32, u32>,
    fail: Option<u32>,
    on_read: Option<(u32, u16, u16, u32)>,
    matching_reads: u32,
    hold_cursor: bool,
    restore_on_clear: bool,
}

impl Io {
    fn check(&self, pc: u32) -> Result<(), u32> {
        if self.fail == Some(pc) {
            Err(pc)
        } else {
            Ok(())
        }
    }
    fn update(&mut self, pc: u32) {
        if self.on_read.is_some_and(|input| input.0 == pc) {
            let (_, cursor, control, trigger) = self.on_read.unwrap();
            self.matching_reads += 1;
            if self.matching_reads == trigger {
                self.cursor = cursor;
                self.control = control;
            }
        }
    }
}

impl Device for Io {
    type Error = u32;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, u32> {
        self.check(pc)?;
        self.update(pc);
        Ok(match offset {
            0x1A6 => self.cursor,
            0x1AA => self.control,
            0x1AE => self.status,
            other => panic!("unexpected SPU read {pc:X}:{other:X}"),
        })
    }
    fn read_half_masked(&mut self, pc: u32, offset: u32, mask: u16) -> Result<u16, u32> {
        Ok(self.read_half(pc, offset)? & mask)
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), u32> {
        self.check(pc)?;
        match offset {
            0x1A6 => {
                if !self.hold_cursor && self.on_read.is_none() {
                    self.cursor = value;
                }
            }
            0x1AA => {
                self.control = value;
                if pc == 0x6E5A8 && self.restore_on_clear {
                    self.control = 0x30;
                }
            }
            other => panic!("unexpected SPU write {pc:X}:{other:X}"),
        }
        Ok(())
    }
    fn diagnostic(&mut self, pc: u32, _: u32, _: u32) -> Result<(), u32> {
        self.check(pc)
    }
}

impl BusyDevice for Io {
    fn busy_6eac4(&mut self, pc: u32) -> Result<(), u32> {
        self.check(pc)
    }
}

impl DmaDevice for Io {
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, u32> {
        self.check(pc)?;
        Ok(self.words.get(&address).copied().unwrap_or(0))
    }
    fn write_word(&mut self, pc: u32, address: u32, value: u32) -> Result<(), u32> {
        self.check(pc)?;
        self.words.insert(address, value);
        Ok(())
    }
}

#[derive(Default)]
struct CompletionStub {
    deliver_result: Option<Result<(), u32>>,
    callback_calls: usize,
    deliver_calls: usize,
    seen_callbacks: Vec<u32>,
}

impl Completion<Io> for CompletionStub {
    type Error = u32;
    fn callback_6e604(
        &mut self,
        callback: u32,
        _: u32,
        state: &mut DmaState,
        sdk: &mut SdkTransfer,
        io: &mut Io,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), u32> {
        self.callback_calls += 1;
        self.seen_callbacks.push(callback);
        state.command_6e630(2, 0x2A8, 0, sdk, io, observe).unwrap();
        state.command_6e630(0, 0, 0, sdk, io, observe).unwrap();
        Ok(())
    }
    fn deliver_event_6b610(
        &mut self,
        _: u32,
        _: &mut DmaState,
        _: &mut SdkTransfer,
        _: &mut Io,
        _: &mut dyn FnMut(Event),
    ) -> Result<(), u32> {
        self.deliver_calls += 1;
        self.deliver_result.unwrap_or(Ok(()))
    }
}

#[test]
fn dma_state_is_disjoint_source_zero_and_checked() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    assert_eq!(SOURCE_US_GAM_SHA256.len(), 64);
    assert_eq!(SOURCE_ELF_SHA256.len(), 64);
    let state = make_state();
    assert_eq!(state.bytes(), &[0; DMA_STATE_BYTES]);
    assert!(DmaState::from_us_gam(&gam()[..100]).is_err());
    let mut source = gam();
    source[0x7A4EC - 0xF800] = 1;
    assert_eq!(DmaState::from_us_gam(&source).unwrap().bytes()[0], 1);
    source[0x7A4A0 - 0xF800] = 0;
    assert!(matches!(
        DmaState::from_us_gam(&source),
        Err(sound_sdk_dma::ResourceError::PointerMismatch {
            address: 0x7A4A0,
            ..
        })
    ));
}

#[test]
fn mode2_uses_actual_shift_cursor_and_spu_store() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io::default();
    let mut events = Vec::new();
    let result = state
        .command_6e630(2, 0x1234, 0, &mut sdk, &mut io, &mut |event| {
            events.push(event)
        })
        .unwrap();
    assert_eq!(result, 0);
    assert_eq!(sdk.half(0).unwrap(), 0x246);
    assert_eq!(io.cursor, 0x246);
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Sdk(store) if store.pc == 0x6E6AC && store.address == 0x7A4B4 && store.width == 2 && store.value == 0x246
    )));
    assert!(events.contains(&Event::Store {
        pc: 0x6E6B0,
        address: 0x1F80_1DA6,
        width: 2,
        value: 0x246,
    }));
}

#[test]
fn mode1_last_poll_succeeds_and_timeout_keeps_control() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io {
        on_read: Some((0x6E6F0, 0x246, 0x40, 0xF00)),
        ..Io::default()
    };
    state
        .command_6e630(2, 0x1234, 0, &mut sdk, &mut io, &mut |_| {})
        .unwrap();
    let mut events = Vec::new();
    assert_eq!(
        state.command_6e630(1, 0, 0, &mut sdk, &mut io, &mut |event| {
            events.push(event)
        }),
        Ok(0)
    );
    assert_eq!(io.control, 0x60);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Read { pc: 0x6E6F0, .. }))
            .count(),
        0xF00
    );

    let mut sdk2 = make_sdk();
    let mut state2 = make_state();
    let mut io2 = Io {
        control: 0x40,
        hold_cursor: true,
        ..Io::default()
    };
    state2
        .command_6e630(2, 0x1234, 0, &mut sdk2, &mut io2, &mut |_| {})
        .unwrap();
    assert_eq!(
        state2.command_6e630(1, 0, 0, &mut sdk2, &mut io2, &mut |_| {}),
        Ok(DMA_TIMEOUT)
    );
    assert_eq!(io2.control, 0x40);
    assert_eq!(state2.word(0).unwrap(), 0);
}

#[test]
fn mode0_uses_or_only_and_unknown_signed_command_has_no_effects() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io {
        control: 0x41,
        ..Io::default()
    };
    state
        .command_6e630(2, 0x1234, 0, &mut sdk, &mut io, &mut |_| {})
        .unwrap();
    io.cursor = 0x246;
    assert_eq!(
        state.command_6e630(0, 0, 0, &mut sdk, &mut io, &mut |_| {}),
        Ok(0)
    );
    assert_eq!(io.control, 0x71);
    assert_eq!(state.word(0).unwrap(), 1);
    let before = *state.bytes();
    assert_eq!(
        state.command_6e630(u32::MAX, 0, 0, &mut sdk, &mut io, &mut |_| {}),
        Ok(0)
    );
    assert_eq!(state.bytes(), &before);
}

#[test]
fn wrapper_ignores_mode1_and_mode3_timeouts_without_starting_dma() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io {
        control: 0,
        hold_cursor: true,
        ..Io::default()
    };
    state
        .command_6e630(2, 0x1234, 0, &mut sdk, &mut io, &mut |_| {})
        .unwrap();
    let mut events = Vec::new();
    assert_eq!(
        state.transfer_6e8b0(0xAB000, &[], 65, &mut sdk, &mut io, &mut |event| {
            events.push(event)
        }),
        Ok(65)
    );
    assert!(events.contains(&Event::Return {
        pc: 0x6E8F0,
        value: DMA_TIMEOUT,
    }));
    assert!(events.contains(&Event::Return {
        pc: 0x6E900,
        value: DMA_TIMEOUT,
    }));
    assert!(!io.words.contains_key(&DMA4_MADR));
    assert!(!io.words.contains_key(&DMA4_BCR));
    assert!(!io.words.contains_key(&DMA4_CHCR));
    assert_eq!(state.word(4).unwrap(), 0);
    assert_eq!(state.word(8).unwrap(), 0);
}

#[test]
fn wrapper_dma_start_uses_ceil64_and_write_chcr() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io {
        on_read: Some((0x6E6F0, 0x246, 0x30, 1)),
        ..Io::default()
    };
    state
        .command_6e630(2, 0x1234, 0, &mut sdk, &mut io, &mut |_| {})
        .unwrap();
    assert_eq!(
        state.transfer_6e8b0(0xAB000, &[], 65, &mut sdk, &mut io, &mut |_| {}),
        Ok(65)
    );
    assert_eq!(state.word(4).unwrap(), 0xAB000);
    assert_eq!(state.word(8).unwrap(), 2);
    assert_eq!(io.words.get(&DMA4_MADR), Some(&0xAB000));
    assert_eq!(io.words.get(&DMA4_BCR), Some(&0x0002_0010));
    assert_eq!(io.words.get(&DMA4_CHCR), Some(&0x0100_0201));
    assert_eq!(io.words.get(&SPU_DELAY), Some(&0x2000_0000));
}

#[test]
fn zero_length_still_starts_original_dma_shape() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io {
        on_read: Some((0x6E6F0, 0x246, 0x30, 1)),
        ..Io::default()
    };
    state
        .command_6e630(2, 0x1234, 0, &mut sdk, &mut io, &mut |_| {})
        .unwrap();
    assert_eq!(
        state.transfer_6e8b0(0xAB000, &[], 0, &mut sdk, &mut io, &mut |_| {}),
        Ok(0)
    );
    assert_eq!(state.word(8).unwrap(), 0);
    assert_eq!(io.words.get(&DMA4_BCR), Some(&0x10));
    assert_eq!(io.words.get(&DMA4_CHCR), Some(&0x0100_0201));
}

#[test]
fn mode0_dma_start_uses_write_chcr() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io {
        control: 0x20,
        ..Io::default()
    };
    assert_eq!(
        state.command_6e630(3, 0xAB000, 65, &mut sdk, &mut io, &mut |_| {}),
        Ok(0)
    );
    assert_eq!(state.word(4).unwrap(), 0xAB000);
    assert_eq!(state.word(8).unwrap(), 2);
    assert_eq!(io.words.get(&DMA4_CHCR), Some(&0x0100_0201));
    assert_eq!(io.words.get(&SPU_DELAY), Some(&0x2000_0000));
}

#[test]
fn delay_helpers_preserve_masks_and_return_delay() {
    let mut io = Io::default();
    io.words.insert(SPU_DELAY, 0x0100_0304);
    let mut events = Vec::new();
    assert_eq!(
        sound_sdk_dma::delay_6ea74(&mut io, &mut |event| events.push(event)),
        Ok(0x2000_0304)
    );
    assert_eq!(
        sound_sdk_dma::delay_6ea9c(&mut io, &mut |event| events.push(event)),
        Ok(0x2200_0304)
    );
    assert!(events.contains(&Event::Return {
        pc: 0x6EA98,
        value: 0x2000_0304,
    }));
    assert!(events.contains(&Event::Return {
        pc: 0x6EAC0,
        value: 0x2200_0304,
    }));
}

#[test]
fn completion_busy_only_write_and_deliver_paths() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io {
        control: 0x30,
        ..Io::default()
    };
    let mut completion = CompletionStub::default();
    let mut events = Vec::new();
    assert_eq!(
        state.complete_6e574(&mut sdk, &mut io, &mut completion, &mut |event| {
            events.push(event)
        }),
        Ok(())
    );
    assert_eq!(completion.deliver_calls, 1);
    assert_eq!(completion.callback_calls, 0);
    assert!(events.contains(&Event::Return {
        pc: 0x6E588,
        value: 0,
    }));
    assert!(events.contains(&Event::Service {
        pc: 0x6E618,
        callback: None,
    }));
}

#[test]
fn completion_poll_timeout_continues_and_recursive_callback_mutates_sdk() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    sdk.set_callback(0x1234, |_| {}).unwrap();
    let mut io = Io {
        control: 0x30,
        restore_on_clear: true,
        ..Io::default()
    };
    let mut completion = CompletionStub::default();
    let mut events = Vec::new();
    assert_eq!(
        state.complete_6e574(&mut sdk, &mut io, &mut completion, &mut |event| {
            events.push(event)
        }),
        Ok(())
    );
    assert_eq!(completion.callback_calls, 1);
    assert_eq!(completion.deliver_calls, 0);
    assert_eq!(completion.seen_callbacks, [0x1234]);
    assert_eq!(sdk.half(0).unwrap(), 0x55);
    assert_eq!(state.word(0).unwrap(), 1);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Read { pc: 0x6E5D0, .. }))
            .count(),
        0xF00
    );
    assert!(events.contains(&Event::Service {
        pc: 0x6E604,
        callback: Some(0x1234),
    }));
}

#[test]
fn completion_rereads_a_different_callback_identity() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    sdk.set_callback(0x4CA2C, |_| {}).unwrap();
    let mut io = Io {
        control: 0x30,
        ..Io::default()
    };
    let mut completion = CompletionStub::default();
    state
        .complete_6e574(&mut sdk, &mut io, &mut completion, &mut |_| {})
        .unwrap();
    assert_eq!(completion.seen_callbacks, [0x4CA2C]);
}

#[test]
fn device_failures_preserve_completed_prefix_without_attempted_event() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io {
        fail: Some(0x6E6B0),
        ..Io::default()
    };
    let mut events = Vec::new();
    let error = state
        .command_6e630(2, 0x1234, 0, &mut sdk, &mut io, &mut |event| {
            events.push(event)
        })
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Device {
            pc: 0x6E6B0,
            source: 0x6E6B0
        }
    ));
    assert_eq!(sdk.half(0).unwrap(), 0x246);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Store { pc: 0x6E6B0, .. }))
    );

    let mut state = make_state();
    let mut io = Io {
        control: 0x20,
        fail: Some(0x6E898),
        ..Io::default()
    };
    state
        .command_6e630(2, 0x1234, 0, &mut sdk, &mut io, &mut |_| {})
        .unwrap();
    let error = state
        .command_6e630(3, 0xAB000, 65, &mut sdk, &mut io, &mut |_| {})
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Device {
            pc: 0x6E898,
            source: 0x6E898
        }
    ));
    assert_eq!(state.word(4).unwrap(), 0xAB000);
    assert_eq!(state.word(8).unwrap(), 2);
    assert_eq!(io.words.get(&DMA4_MADR), Some(&0xAB000));
    assert_eq!(io.words.get(&DMA4_BCR), Some(&0x0002_0010));
    assert!(!io.words.contains_key(&DMA4_CHCR));
}

#[test]
fn completion_failure_keeps_clear_and_poll_prefix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io {
        control: 0x30,
        ..Io::default()
    };
    let mut completion = CompletionStub {
        deliver_result: Some(Err(0xDEAD)),
        ..CompletionStub::default()
    };
    let error = state
        .complete_6e574(&mut sdk, &mut io, &mut completion, &mut |_| {})
        .unwrap_err();
    assert!(matches!(error, CompletionError::Completion(0xDEAD)));
    assert_eq!(io.control, 0);
    assert_eq!(completion.deliver_calls, 1);
}

#[test]
fn raw_source_anchors_cover_global_and_mmio_stores() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = gam();
    for (pc, word) in [
        (0x6E6AC, 0xA422A4B4),
        (0x6E6B0, 0xA46201A6),
        (0x6E6D4, 0xAC20A4EC),
        (0x6E71C, 0xA46201AA),
        (0x6E740, 0xAC26A4EC),
        (0x6E784, 0xA46201AA),
        (0x6E820, 0xAC24A4F0),
        (0x6E84C, 0xAC23A4F4),
        (0x6E850, 0xACA40000),
        (0x6E86C, 0xAC620000),
        (0x6E898, 0xAC460000),
        (0x6EA98, 0xAC820000),
        (0x6EAC0, 0xAC820000),
        (0x6E5A8, 0xA48201AA),
        (0x6E604, 0x0040F809),
        (0x6E618, 0x0C01AD84),
    ] {
        let index = pc - 0xF800;
        assert_eq!(
            u32::from_le_bytes(source[index..index + 4].try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}

#[test]
fn initial_cursor_read_failure_precedes_mode_store_but_later_failure_keeps_it() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (command, first_pc, later_pc, expected_mode) in
        [(1, 0x6E6CC, 0x6E6F0, 0), (0, 0x6E738, 0x6E75C, 1)]
    {
        for (pc, mode) in [(first_pc, 0xDEAD), (later_pc, expected_mode)] {
            let mut source = gam();
            source[0x7A4EC - 0xF800..0x7A4F0 - 0xF800].copy_from_slice(&0xDEADu32.to_le_bytes());
            let mut state = DmaState::from_us_gam(&source).unwrap();
            let mut sdk = make_sdk();
            let mut io = Io {
                fail: Some(pc),
                hold_cursor: true,
                ..Io::default()
            };
            state
                .command_6e630(2, 0x1234, 0, &mut sdk, &mut io, &mut |_| {})
                .unwrap();
            let mut events = Vec::new();
            assert_eq!(
                state.command_6e630(command, 0, 0, &mut sdk, &mut io, &mut |e| events.push(e)),
                Err(Error::Device { pc, source: pc })
            );
            assert_eq!(state.word(0), Ok(mode));
            if pc == first_pc {
                assert!(events.is_empty());
            } else {
                assert!(matches!(events[0], Event::Read { pc, .. } if pc == first_pc));
                assert!(
                    matches!(events[1], Event::Store { address: 0x7A4EC, value, .. } if value == mode)
                );
            }
        }
    }
}

#[test]
fn command_zero_selects_read_direction_and_preserves_other_source_word() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut state = make_state();
    let mut sdk = make_sdk();
    let mut io = Io::default();
    assert_eq!(
        state.command_6e630(0, 0, 0, &mut sdk, &mut io, &mut |_| {}),
        Ok(0)
    );
    assert_eq!(state.word(0), Ok(1));
    assert_eq!(state.word(4), Ok(0));
    let mut events = Vec::new();
    assert_eq!(
        state.command_6e630(3, 0xABC00, 127, &mut sdk, &mut io, &mut |e| events.push(e)),
        Ok(0)
    );
    assert_eq!(io.words.get(&DMA4_CHCR), Some(&0x01000200));
    assert_eq!(io.words.get(&SPU_DELAY), Some(&0x22000000));
    let stores: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Store {
                pc,
                address,
                width,
                value,
            } => Some((*pc, *address, *width, *value)),
            _ => None,
        })
        .collect();
    assert_eq!(
        stores,
        [
            (0x6EAC0, SPU_DELAY, 4, 0x22000000),
            (0x6E820, 0x7A4F0, 4, 0xABC00),
            (0x6E84C, 0x7A4F4, 4, 2),
            (0x6E850, DMA4_MADR, 4, 0xABC00),
            (0x6E86C, DMA4_BCR, 4, 0x20010),
            (0x6E898, DMA4_CHCR, 4, 0x01000200),
        ]
    );
}

#[test]
fn actual_sdk_flag_selects_programmed_io_without_any_dma_start() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut source = gam();
    source[0x7A4B8 - 0xF800..0x7A4BC - 0xF800].copy_from_slice(&1u32.to_le_bytes());
    let mut sdk = SdkTransfer::from_us_gam(&source).unwrap();
    let mut state = make_state();
    let before = *state.bytes();
    let mut io = Io::default();
    assert_eq!(
        state.transfer_6e8b0(0xAB000, &[], 0, &mut sdk, &mut io, &mut |_| {}),
        Ok(0)
    );
    assert_eq!(state.bytes(), &before);
    assert!(io.words.is_empty());
}
