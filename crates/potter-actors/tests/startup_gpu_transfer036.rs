#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_gpu_transfer::{
    Call, GenericOwner, execute_clear_ot_dma_5f890, execute_draw_ot_5eb08,
};

const OT: u32 = 0x90000;
const LENGTH: u32 = 0x400;
const TABLE: u32 = 0x74A38;
const GP1: u32 = 0x1F801814;
const D2_MADR: u32 = 0x1F8010A0;
const D2_CHCR: u32 = 0x1F8010A8;
const D6_MADR: u32 = 0x1F8010E0;
const D6_BCR: u32 = 0x1F8010E4;
const D6_CHCR: u32 = 0x1F8010E8;
const DPCR: u32 = 0x1F8010F0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(Call),
}

fn r(pc: u32, address: u32, width: u8) -> Event {
    Event::Read(pc, address, width)
}
fn w(pc: u32, address: u32, width: u8, value: u32) -> Event {
    Event::Write(pc, address, width, value)
}

#[derive(Clone)]
struct Owner {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    completed_writes: Vec<Event>,
    fail_at: Option<usize>,
    initial_vsync: u32,
    poll_vsync: u32,
    vsync_calls: usize,
    complete_on_vsync: Option<usize>,
    reset_result: u32,
}

impl Default for Owner {
    fn default() -> Self {
        Self {
            bytes: BTreeMap::new(),
            events: Vec::new(),
            completed_writes: Vec::new(),
            fail_at: None,
            initial_vsync: 100,
            poll_vsync: 100,
            vsync_calls: 0,
            complete_on_vsync: Some(1),
            reset_result: 0x1234_5678,
        }
    }
}

impl Owner {
    fn put(&mut self, address: u32, width: u8, value: u32) {
        for byte in 0..width {
            self.bytes.insert(
                address.wrapping_add(u32::from(byte)),
                value.wrapping_shr(u32::from(byte) * 8) as u8,
            );
        }
    }
    fn get(&self, address: u32, width: u8) -> u32 {
        let mut value = 0;
        for byte in 0..width {
            value |= u32::from(self.bytes[&address.wrapping_add(u32::from(byte))])
                .wrapping_shl(u32::from(byte) * 8);
        }
        value
    }
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.events.push(r(pc, address, width));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!(
                "injected read {pc:X}/{address:X}"
            )));
        }
        let mut value = 0;
        for byte in 0..width {
            let part = self
                .bytes
                .get(&address.wrapping_add(u32::from(byte)))
                .copied()
                .ok_or_else(|| ActorError::Range(format!("missing {pc:X}/{address:X}/{byte}")))?;
            value |= u32::from(part).wrapping_shl(u32::from(byte) * 8);
        }
        Ok(value)
    }
}

impl GenericOwner for Owner {
    fn wait_progress(&mut self, _: u32) -> Result<(), ActorError> {
        // Explicit scripted device observations in this component fixture.
        Ok(())
    }
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|value| value as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|value| value as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.events.push(w(pc, address, width, value));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!(
                "injected write {pc:X}/{address:X}"
            )));
        }
        self.put(address, width, value);
        self.completed_writes.push(w(pc, address, width, value));
        Ok(())
    }
    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!("injected call {:X}", call.pc())));
        }
        match call {
            Call::VSync60EBC { .. } => {
                self.vsync_calls += 1;
                if self.complete_on_vsync == Some(self.vsync_calls) {
                    self.put(D6_CHCR, 4, 0);
                }
                Ok(if self.vsync_calls == 1 {
                    self.initial_vsync
                } else {
                    self.poll_vsync
                })
            }
            Call::InterruptMask5DE30 { .. } => Ok(self.reset_result),
            Call::DrawQueue60154 { .. } => Ok(0xDEAD_BEEF),
            Call::DrawReport60D9C { .. } | Call::TimeoutReport60D9C { .. } => Ok(0),
        }
    }
}

fn fixture() -> Owner {
    let mut owner = Owner::default();
    for (pointer, address) in [
        (0x74B88, GP1),
        (0x74B8C, D2_MADR),
        (0x74B94, D2_CHCR),
        (0x74B98, D6_MADR),
        (0x74B9C, D6_BCR),
        (0x74BA0, D6_CHCR),
        (0x74BA4, DPCR),
    ] {
        owner.put(pointer, 4, address);
    }
    owner.put(DPCR, 4, 0x123);
    owner.put(D6_CHCR, 4, 0);
    owner.put(GP1, 4, 0xA000_0000);
    owner.put(D2_MADR, 4, 0x1111_1111);
    owner.put(D2_CHCR, 4, 0x2222_2222);
    owner.put(0x74BA8, 4, 0x44);
    owner.put(0x74BAC, 4, 4);
    owner.put(0x74A78, 4, TABLE);
    owner.put(0x74A7C, 4, 0x60D9C);
    owner.put(0x74A82, 1, 0);
    owner.put(TABLE + 8, 4, 0x60154);
    owner.put(TABLE + 0x18, 4, 0x600B8);
    owner
}

fn clear(owner: &mut Owner) -> Result<(), ActorError> {
    execute_clear_ot_dma_5f890(owner, OT, LENGTH).map(|_| ())
}
fn draw(owner: &mut Owner) -> Result<(), ActorError> {
    execute_draw_ot_5eb08(owner, OT)
}

fn assert_every_failure_preserves_prefix(
    template: Owner,
    execute: fn(&mut Owner) -> Result<(), ActorError>,
) {
    let mut baseline_owner = template.clone();
    execute(&mut baseline_owner).unwrap();
    let baseline = baseline_owner.events;
    assert!(!baseline.is_empty());
    for fail_at in 0..baseline.len() {
        let mut owner = template.clone();
        owner.fail_at = Some(fail_at);
        assert!(execute(&mut owner).is_err(), "operation {fail_at}");
        assert_eq!(owner.events, baseline[..=fail_at], "operation {fail_at}");
        let completed: Vec<Event> = baseline[..fail_at]
            .iter()
            .filter(|event| matches!(event, Event::Write(..)))
            .copied()
            .collect();
        assert_eq!(owner.completed_writes, completed, "operation {fail_at}");
    }
}

fn raw_word(bytes: &[u8], pc: u32) -> u32 {
    let offset = (pc - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn raw_anchors_cover_complete_functions_helpers_delay_slots_and_targets() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x5F890, 0x27BD_FFE0),
        (0x5F8A0, 0x8CA5_4BA4),
        (0x5F8AC, 0x8CA2_0000),
        (0x5F8B8, 0xACA2_0000),
        (0x5F8C8, 0xAC40_0000),
        (0x5F8CC, 0x0010_1080),
        (0x5F8D0, 0x2442_FFFC),
        (0x5F8E0, 0xAC64_0000),
        (0x5F8F0, 0xAC50_0000),
        (0x5F900, 0x0C01_8237),
        (0x5F904, 0xAC43_0000),
        (0x5F914, 0x8C42_0000),
        (0x5F91C, 0x0043_1024),
        (0x5F920, 0x1040_000E),
        (0x5F924, 0x0200_1021),
        (0x5F92C, 0x0C01_8244),
        (0x5F934, 0x1440_0009),
        (0x5F948, 0x8C42_0000),
        (0x5F950, 0x0051_1024),
        (0x5F954, 0x1440_FFF5),
        (0x5F968, 0x03E0_0008),
        (0x5F970, 0x27BD_FFE0),
        (0x608E4, 0x0C01_83AF),
        (0x608EC, 0x2442_00F0),
        (0x608F4, 0xAC22_4BBC),
        (0x608FC, 0xAC20_4BC0),
        (0x60908, 0x03E0_0008),
        (0x60918, 0x0C01_83AF),
        (0x60924, 0x8C63_4BBC),
        (0x6092C, 0x0062_182A),
        (0x60940, 0x8C62_0000),
        (0x60950, 0xAC62_0000),
        (0x60958, 0x0044_102A),
        (0x6095C, 0x1040_0038),
        (0x60974, 0x8CC2_0000),
        (0x60990, 0x8C42_0000),
        (0x60994, 0x00A3_2823),
        (0x609AC, 0x0C01_8367),
        (0x609B0, 0x30A5_003F),
        (0x609B4, 0x0C01_778C),
        (0x609C0, 0xAC20_4BAC),
        (0x609D0, 0xAC22_4BB8),
        (0x609D8, 0xAC23_4BA8),
        (0x609E8, 0xAC62_0000),
        (0x60A00, 0x3442_0800),
        (0x60A04, 0xAC62_0000),
        (0x60A14, 0xAC62_0000),
        (0x60A24, 0xAC62_0000),
        (0x60A30, 0x0C01_778C),
        (0x60A3C, 0x2402_FFFF),
        (0x60A40, 0x0000_1021),
        (0x60A4C, 0x03E0_0008),
        (0x5EB08, 0x3C02_0007),
        (0x5EB0C, 0x9042_4A82),
        (0x5EB1C, 0x2C42_0002),
        (0x5EB20, 0x1440_0008),
        (0x5EB3C, 0x0040_F809),
        (0x5EB44, 0x0200_2821),
        (0x5EB4C, 0x8C42_4A78),
        (0x5EB54, 0x8C44_0018),
        (0x5EB58, 0x8C42_0008),
        (0x5EB60, 0x0040_F809),
        (0x5EB64, 0x0000_3821),
        (0x5EB70, 0x03E0_0008),
        (0x5EB74, 0x27BD_0018),
        (0x5EB78, 0x27BD_FFE0),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw word {pc:05X}");
    }
    assert_eq!(raw_word(&bytes, 0x74A40), 0x60154);
    assert_eq!(raw_word(&bytes, 0x74A50), 0x600B8);
    assert_eq!(raw_word(&bytes, 0x74A64), 0x5F890);
    assert_eq!(raw_word(&bytes, 0x74A7C), 0x60D9C);
}

#[test]
fn clear_programs_dma6_in_exact_order_before_clock_and_returns_length() {
    let mut owner = fixture();
    assert_eq!(
        execute_clear_ot_dma_5f890(&mut owner, OT, LENGTH),
        Ok(LENGTH)
    );
    assert_eq!(
        owner.events,
        vec![
            r(0x5F8A0, 0x74BA4, 4),
            r(0x5F8AC, DPCR, 4),
            w(0x5F8B8, DPCR, 4, 0x0800_0123),
            r(0x5F8C0, 0x74BA0, 4),
            w(0x5F8C8, D6_CHCR, 4, 0),
            r(0x5F8D8, 0x74B98, 4),
            w(0x5F8E0, D6_MADR, 4, 0x90FFC),
            r(0x5F8E8, 0x74B9C, 4),
            w(0x5F8F0, D6_BCR, 4, LENGTH),
            r(0x5F8F8, 0x74BA0, 4),
            w(0x5F904, D6_CHCR, 4, 0x1100_0002),
            Event::Call(Call::VSync60EBC {
                pc: 0x608E4,
                mode: 0xFFFF_FFFF,
            }),
            w(0x608F4, 0x74BBC, 4, 340),
            w(0x608FC, 0x74BC0, 4, 0),
            r(0x5F90C, 0x74BA0, 4),
            r(0x5F914, D6_CHCR, 4),
        ]
    );
    assert_eq!(owner.get(0x74BBC, 4), 340);
    assert_eq!(owner.get(0x74BC0, 4), 0);
}

#[test]
fn active_dma_polls_with_real_vsync_and_signed_deadline_before_reloading_chcr() {
    let mut owner = fixture();
    owner.complete_on_vsync = Some(2);
    owner.poll_vsync = 0xFFFF_FFFF;
    clear(&mut owner).unwrap();
    assert!(owner.events.contains(&Event::Call(Call::VSync60EBC {
        pc: 0x60918,
        mode: 0xFFFF_FFFF,
    })));
    assert!(owner.events.contains(&r(0x60924, 0x74BBC, 4)));
    assert!(owner.events.contains(&w(0x60950, 0x74BC0, 4, 1)));
    assert!(owner.events.contains(&r(0x5F948, D6_CHCR, 4)));
    assert!(owner.events.contains(&r(0x5F940, 0x74BA0, 4)));
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(Call::TimeoutReport60D9C { .. })))
    );
    assert_eq!(owner.get(0x74BC0, 4), 1);
}

#[test]
fn timeout_preserves_discarded_read_stack_argument_and_complete_recovery_order() {
    let mut owner = fixture();
    owner.complete_on_vsync = None;
    owner.initial_vsync = 0;
    owner.poll_vsync = 0x100;
    assert_eq!(
        execute_clear_ot_dma_5f890(&mut owner, OT, LENGTH),
        Ok(u32::MAX)
    );
    let timeout = owner
        .events
        .iter()
        .position(|event| *event == r(0x60968, 0x74B88, 4))
        .unwrap();
    assert_eq!(
        &owner.events[timeout..],
        &[
            r(0x60968, 0x74B88, 4),
            r(0x60974, GP1, 4),
            r(0x6097C, 0x74BA8, 4),
            r(0x60984, 0x74B8C, 4),
            r(0x6098C, 0x74BAC, 4),
            r(0x60990, D2_MADR, 4),
            r(0x609A0, 0x74B94, 4),
            r(0x609A4, GP1, 4),
            r(0x609A8, D2_CHCR, 4),
            Event::Call(Call::TimeoutReport60D9C {
                pc: 0x609AC,
                format: 0x7BDC8,
                queue_delta: 0,
                gpu_status: 0xA000_0000,
                dma2_chcr: 0x2222_2222,
                dma2_madr: 0x1111_1111,
            }),
            Event::Call(Call::InterruptMask5DE30 {
                pc: 0x609B4,
                mode: 0,
            }),
            w(0x609C0, 0x74BAC, 4, 0),
            r(0x609C8, 0x74BAC, 4),
            w(0x609D0, 0x74BB8, 4, 0x1234_5678),
            w(0x609D8, 0x74BA8, 4, 0),
            r(0x609E0, 0x74B94, 4),
            w(0x609E8, D2_CHCR, 4, 0x401),
            r(0x609F0, 0x74BA4, 4),
            r(0x609F8, DPCR, 4),
            w(0x60A04, DPCR, 4, 0x0800_0923),
            r(0x60A0C, 0x74B88, 4),
            w(0x60A14, GP1, 4, 0x0200_0000),
            r(0x60A1C, 0x74B88, 4),
            w(0x60A24, GP1, 4, 0x0100_0000),
            r(0x60A2C, 0x74BB8, 4),
            Event::Call(Call::InterruptMask5DE30 {
                pc: 0x60A30,
                mode: 0x1234_5678,
            }),
        ]
    );
    assert_eq!(owner.get(0x74BA8, 4), 0);
    assert_eq!(owner.get(0x74BAC, 4), 0);
    assert_eq!(owner.get(D2_CHCR, 4), 0x401);
}

#[test]
fn draw_wrapper_passes_all_four_arguments_and_ignores_backend_v0() {
    let mut owner = fixture();
    draw(&mut owner).unwrap();
    assert_eq!(
        owner.events,
        vec![
            r(0x5EB0C, 0x74A82, 1),
            r(0x5EB4C, 0x74A78, 4),
            r(0x5EB54, TABLE + 0x18, 4),
            r(0x5EB58, TABLE + 8, 4),
            Event::Call(Call::DrawQueue60154 {
                pc: 0x5EB60,
                callback: 0x600B8,
                ot: OT,
                argument2: 0,
                argument3: 0,
            }),
        ]
    );
}

#[test]
fn draw_diagnostic_precedes_reloaded_dispatch_entries() {
    let mut owner = fixture();
    owner.put(0x74A82, 1, 2);
    draw(&mut owner).unwrap();
    assert_eq!(
        owner.events,
        vec![
            r(0x5EB0C, 0x74A82, 1),
            r(0x5EB34, 0x74A7C, 4),
            Event::Call(Call::DrawReport60D9C {
                pc: 0x5EB3C,
                format: 0x7BD68,
                ot: OT,
            }),
            r(0x5EB4C, 0x74A78, 4),
            r(0x5EB54, TABLE + 0x18, 4),
            r(0x5EB58, TABLE + 8, 4),
            Event::Call(Call::DrawQueue60154 {
                pc: 0x5EB60,
                callback: 0x600B8,
                ot: OT,
                argument2: 0,
                argument3: 0,
            }),
        ]
    );
}

#[test]
fn foreign_targets_have_typed_prefix_and_no_hardware_or_backend_success() {
    let mut clear_owner = fixture();
    clear_owner.put(0x74BA4, 4, 0xDEAD_BEEF);
    let error = clear(&mut clear_owner).unwrap_err();
    assert!(matches!(error, ActorError::Unsupported { .. }));
    assert!(error.to_string().contains("startup GPU transfer"));
    assert_eq!(clear_owner.events, vec![r(0x5F8A0, 0x74BA4, 4)]);
    assert!(clear_owner.completed_writes.is_empty());

    for (address, value) in [(TABLE + 8, 0x1234_5678), (TABLE + 0x18, 0x8765_4321)] {
        let mut owner = fixture();
        owner.put(address, 4, value);
        let error = draw(&mut owner).unwrap_err();
        assert!(matches!(error, ActorError::Unsupported { .. }));
        assert!(error.to_string().contains("startup GPU transfer"));
        assert!(
            !owner
                .events
                .iter()
                .any(|event| matches!(event, Event::Call(Call::DrawQueue60154 { .. })))
        );
    }

    let mut owner = fixture();
    owner.put(0x74A82, 1, 2);
    owner.put(0x74A7C, 4, 0x1234_5678);
    assert!(matches!(
        draw(&mut owner),
        Err(ActorError::Unsupported { .. })
    ));
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(_)))
    );
}

#[test]
fn every_reached_failure_preserves_exact_completed_prefix() {
    assert_every_failure_preserves_prefix(fixture(), clear);
    let mut polling = fixture();
    polling.complete_on_vsync = Some(2);
    assert_every_failure_preserves_prefix(polling, clear);
    let mut timeout = fixture();
    timeout.complete_on_vsync = None;
    timeout.initial_vsync = 0;
    timeout.poll_vsync = 0x100;
    assert_every_failure_preserves_prefix(timeout, clear);
    assert_every_failure_preserves_prefix(fixture(), draw);
    let mut reported = fixture();
    reported.put(0x74A82, 1, 3);
    assert_every_failure_preserves_prefix(reported, draw);
}

#[test]
fn missing_inputs_are_errors_not_zero_filled_hardware_success() {
    assert!(clear(&mut Owner::default()).is_err());
    assert!(draw(&mut Owner::default()).is_err());
}

#[test]
fn interrupt_mask_exchange_reads_then_writes_actual_halfword() {
    let mut owner = fixture();
    owner.put(0x74A18, 4, 0x1F801074);
    owner.put(0x1F801074, 2, 0x10A);
    assert_eq!(
        hp2_potter_actors::startup_gpu_transfer::execute_interrupt_mask_5de30(
            &mut owner, 0xABCD1234
        )
        .unwrap(),
        0x10A
    );
    assert_eq!(owner.get(0x1F801074, 2), 0x1234);
    assert_eq!(
        owner.events,
        vec![
            r(0x5DE34, 0x74A18, 4),
            r(0x5DE3C, 0x1F801074, 2),
            w(0x5DE44, 0x1F801074, 2, 0x1234)
        ]
    );
    for fail in 0..3 {
        let mut o = fixture();
        o.put(0x74A18, 4, 0x1F801074);
        o.put(0x1F801074, 2, 0x10A);
        o.fail_at = Some(fail);
        assert!(
            hp2_potter_actors::startup_gpu_transfer::execute_interrupt_mask_5de30(&mut o, 0)
                .is_err()
        );
        assert_eq!(o.get(0x1F801074, 2), 0x10A);
        assert!(o.completed_writes.is_empty());
    }
}
