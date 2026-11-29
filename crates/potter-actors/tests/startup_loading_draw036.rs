#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_loading_draw;

use startup_loading_draw::{Call, Owner, execute_5a4e8};

const ALTERNATE: u32 = 0x7F778;
const CLEAR: u32 = 0x803FC;
const DISPLAY: u32 = 0x7CB94;
const TOGGLE: u32 = 0x7DCD0;
const WATCHDOG: u32 = 0x7DFF8;
const PROGRESS: u32 = 0x7DFF4;
const STRINGS: u32 = 0x8034C;
const TABLE: u32 = 0x90000;
const TEXT: u32 = 0xA1234;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(Call),
}

#[derive(Clone, Default)]
struct TestOwner {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    fail_reads: BTreeSet<(u32, u32, u8)>,
    fail_writes: BTreeSet<(u32, u32, u8)>,
    fail_calls: BTreeSet<u32>,
    mutate_after_call: Option<(u32, u32, u32)>,
}

impl TestOwner {
    fn put(&mut self, address: u32, value: u8) {
        self.bytes.insert(address, value);
    }

    fn put16(&mut self, address: u32, value: u16) {
        for (index, byte) in value.to_le_bytes().into_iter().enumerate() {
            self.put(address.wrapping_add(index as u32), byte);
        }
    }

    fn put32(&mut self, address: u32, value: u32) {
        for (index, byte) in value.to_le_bytes().into_iter().enumerate() {
            self.put(address.wrapping_add(index as u32), byte);
        }
    }

    fn calls(&self) -> Vec<Call> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Call(call) => Some(*call),
                _ => None,
            })
            .collect()
    }

    fn writes(&self) -> Vec<Event> {
        self.events
            .iter()
            .filter(|event| matches!(event, Event::Write(..)))
            .copied()
            .collect()
    }
}

impl Owner for TestOwner {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.events.push(Event::Read(pc, address, 1));
        if self.fail_reads.contains(&(pc, address, 1)) {
            return Err(ActorError::Range(format!(
                "injected read {pc:05X}/{address:05X}/1"
            )));
        }
        self.bytes
            .get(&address)
            .copied()
            .ok_or_else(|| ActorError::Range(format!("missing read8 {pc:05X}/{address:05X}")))
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.events.push(Event::Read(pc, address, 2));
        if self.fail_reads.contains(&(pc, address, 2)) {
            return Err(ActorError::Range(format!(
                "injected read {pc:05X}/{address:05X}/2"
            )));
        }
        let mut bytes = [0; 2];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = self
                .bytes
                .get(&address.wrapping_add(index as u32))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!("missing read16 {pc:05X}/{address:05X}"))
                })?;
        }
        Ok(u16::from_le_bytes(bytes))
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.events.push(Event::Read(pc, address, 4));
        if self.fail_reads.contains(&(pc, address, 4)) {
            return Err(ActorError::Range(format!(
                "injected read {pc:05X}/{address:05X}/4"
            )));
        }
        let mut bytes = [0; 4];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = self
                .bytes
                .get(&address.wrapping_add(index as u32))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!("missing read32 {pc:05X}/{address:05X}"))
                })?;
        }
        Ok(u32::from_le_bytes(bytes))
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if self.fail_writes.contains(&(pc, address, width)) {
            return Err(ActorError::Range(format!(
                "injected write {pc:05X}/{address:05X}/{width}"
            )));
        }
        for index in 0..u32::from(width) {
            self.bytes.insert(
                address.wrapping_add(index),
                value.wrapping_shr(index.wrapping_mul(8)) as u8,
            );
        }
        self.events.push(Event::Write(pc, address, width, value));
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<(), ActorError> {
        let pc = call.pc();
        self.events.push(Event::Call(call));
        if self.fail_calls.contains(&pc) {
            return Err(ActorError::Range(format!("injected call {pc:05X}")));
        }
        if let Some((at, address, value)) = self.mutate_after_call
            && at == pc
        {
            self.put32(address, value);
        }
        Ok(())
    }
}

fn ordinary(watchdog: u32, progress: u32) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put16(ALTERNATE, 0);
    owner.put32(TOGGLE, 1);
    owner.put32(WATCHDOG, watchdog);
    owner.put32(PROGRESS, progress);
    owner.put32(STRINGS, TABLE);
    owner.put32(TABLE + 0x16C, TEXT);
    owner
}

fn alternate(display: u32, toggle: u32, clear: u8) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put16(ALTERNATE, 1);
    owner.put(CLEAR, clear);
    owner.put32(DISPLAY, display);
    owner.put32(TOGGLE, toggle);
    owner
}

fn bar(pc: u32, args: [u32; 8]) -> Call {
    Call::Call5A070 { pc, args }
}

fn centered(pc: u32, y: u32, rgb: [u8; 3], width: u32) -> Call {
    Call::DrawCentered19B94 {
        pc,
        text: TEXT,
        y,
        rgb,
        width,
    }
}

fn assert_every_failure_preserves_prefix(template: TestOwner) {
    let mut baseline_owner = template.clone();
    execute_5a4e8(&mut baseline_owner).unwrap();
    let baseline = baseline_owner.events;

    for (index, event) in baseline.iter().copied().enumerate() {
        let mut owner = template.clone();
        let (expected_error, include_failed_event) = match event {
            Event::Read(pc, address, width) => {
                owner.fail_reads.insert((pc, address, width));
                (
                    ActorError::Range(format!("injected read {pc:05X}/{address:05X}/{width}")),
                    true,
                )
            }
            Event::Write(pc, address, width, _) => {
                owner.fail_writes.insert((pc, address, width));
                (
                    ActorError::Range(format!("injected write {pc:05X}/{address:05X}/{width}")),
                    false,
                )
            }
            Event::Call(call) => {
                let pc = call.pc();
                owner.fail_calls.insert(pc);
                (ActorError::Range(format!("injected call {pc:05X}")), true)
            }
        };
        assert_eq!(execute_5a4e8(&mut owner), Err(expected_error), "{event:?}");
        let end = index + usize::from(include_failed_event);
        assert_eq!(owner.events, baseline[..end], "prefix before {event:?}");
    }
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn independent_raw_anchors_cover_corrected_addresses_and_arguments() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x5A4EC, 0x9442_F778),
        (0x5A4FC, 0x0C01_68FF),
        (0x5A510, 0x8C42_DCD0),
        (0x5A524, 0xAC20_DCD0),
        (0x5A534, 0x8C42_DFF8),
        (0x5A53C, 0x2C42_0004),
        (0x5A548, 0x0C01_6866),
        (0x5A1CC, 0x0C01_681C),
        (0x5A1F4, 0x0C01_681C),
        (0x5A20C, 0x8C63_DFF4),
        (0x5A220, 0x0203_1804),
        (0x5A22C, 0x0C01_681C),
        (0x5A238, 0x8C42_DFF4),
        (0x5A254, 0x0202_1004),
        (0x5A264, 0x0C01_681C),
        (0x5A55C, 0x8C63_034C),
        (0x5A564, 0xAFA6_0010),
        (0x5A56C, 0xAFA2_0014),
        (0x5A570, 0x8C64_016C),
        (0x5A574, 0x0C00_66E5),
        (0x5A590, 0xAFA0_0010),
        (0x5A594, 0xAFA2_0014),
        (0x5A598, 0x8C64_016C),
        (0x5A59C, 0x0C00_66E5),
        (0x5A5C0, 0xAC22_DCD0),
        (0x5A400, 0x9042_03FC),
        (0x5A414, 0x8C42_CB94),
        (0x5A41C, 0xA020_03FC),
        (0x5A42C, 0xA7A2_0014),
        (0x5A434, 0xA7A0_0010),
        (0x5A438, 0xA7A0_0012),
        (0x5A43C, 0x0C01_7977),
        (0x5A440, 0xA7A2_0016),
        (0x5A45C, 0xA7A0_0010),
        (0x5A460, 0xA7A3_0012),
        (0x5A464, 0xA7A2_0014),
        (0x5A468, 0x0C01_7977),
        (0x5A46C, 0xA7A3_0016),
        (0x5A47C, 0x0C01_7A52),
        (0x5A484, 0x0C01_7977),
        (0x5A490, 0x8C42_DCD0),
        (0x5A4A4, 0xAC20_DCD0),
        (0x5A4D4, 0xAC22_DCD0),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "PC {pc:05X}");
    }
}

#[test]
fn ordinary_inactive_path_only_sets_toggle() {
    let mut owner = ordinary(99, 7);
    owner.put32(TOGGLE, 0);
    execute_5a4e8(&mut owner).unwrap();
    assert_eq!(
        owner.events,
        [
            Event::Read(0x5A4EC, ALTERNATE, 2),
            Event::Read(0x5A510, TOGGLE, 4),
            Event::Write(0x5A5C0, TOGGLE, 4, 1),
        ]
    );
}

#[test]
fn ordinary_gate_skips_only_bars_and_text() {
    for watchdog in [0, 1, 3] {
        let mut owner = ordinary(watchdog, 3);
        execute_5a4e8(&mut owner).unwrap();
        assert_eq!(
            owner.calls(),
            [
                Call::ClearOt141B8 { pc: 0x5A528 },
                Call::Present11598 { pc: 0x5A5A4 },
                Call::Upload1429C { pc: 0x5A5AC },
            ]
        );
        assert!(!owner.events.iter().any(|event| {
            matches!(
                event,
                Event::Read(0x5A20C | 0x5A238 | 0x5A55C | 0x5A588, ..)
            )
        }));
    }
}

#[test]
fn ordinary_full_path_has_exact_calls_colors_widths_and_read_order() {
    let mut owner = ordinary(4, 3);
    execute_5a4e8(&mut owner).unwrap();
    assert_eq!(
        owner.calls(),
        [
            Call::ClearOt141B8 { pc: 0x5A528 },
            bar(0x5A1CC, [0x94, 0xCC, 0, 0xCC, 8, 14, 8, 0]),
            bar(0x5A1F4, [0x164, 0xCC, 0, 0xCC, 8, 14, 8, 1]),
            bar(0x5A22C, [0xA2, 0xCC, 8, 0xCC, 0xC2, 14, 1, 0]),
            bar(0x5A264, [0x9C, 0xCC, 10, 0xCC, 6, 14, 1, 0]),
            centered(0x5A574, 200, [128, 128, 128], 512),
            centered(0x5A59C, 201, [0, 0, 0], 514),
            Call::Present11598 { pc: 0x5A5A4 },
            Call::Upload1429C { pc: 0x5A5AC },
        ]
    );
    let reads: Vec<Event> = owner
        .events
        .iter()
        .filter(|event| matches!(event, Event::Read(..)))
        .copied()
        .collect();
    assert_eq!(
        reads,
        [
            Event::Read(0x5A4EC, ALTERNATE, 2),
            Event::Read(0x5A510, TOGGLE, 4),
            Event::Read(0x5A534, WATCHDOG, 4),
            Event::Read(0x5A20C, PROGRESS, 4),
            Event::Read(0x5A238, PROGRESS, 4),
            Event::Read(0x5A55C, STRINGS, 4),
            Event::Read(0x5A570, TABLE + 0x16C, 4),
            Event::Read(0x5A588, STRINGS, 4),
            Event::Read(0x5A598, TABLE + 0x16C, 4),
        ]
    );
}

#[test]
fn third_bar_call_can_mutate_progress_before_the_second_read() {
    let mut owner = ordinary(4, 2);
    owner.mutate_after_call = Some((0x5A22C, PROGRESS, 5));
    execute_5a4e8(&mut owner).unwrap();
    let bars = owner.calls();
    assert_eq!(bars[3], bar(0x5A22C, [0xA0, 0xCC, 8, 0xCC, 0xC4, 14, 1, 0]));
    assert_eq!(bars[4], bar(0x5A264, [0x9C, 0xCC, 10, 0xCC, 10, 14, 1, 0]));
}

#[test]
fn zero_reread_skips_fourth_bar_and_shift_arithmetic_wraps() {
    let mut owner = ordinary(4, 0xFFFF_FFFF);
    owner.mutate_after_call = Some((0x5A22C, PROGRESS, 0));
    execute_5a4e8(&mut owner).unwrap();
    let calls = owner.calls();
    assert_eq!(
        calls[3],
        bar(0x5A22C, [0x9A, 0xCC, 8, 0xCC, 0xCA, 14, 1, 0])
    );
    assert!(!calls.iter().any(|call| call.pc() == 0x5A264));
}

#[test]
fn alternate_display_one_uses_upper_source_and_lower_destination() {
    let mut owner = alternate(1, 1, 1);
    execute_5a4e8(&mut owner).unwrap();
    assert_eq!(
        owner.events,
        [
            Event::Read(0x5A4EC, ALTERNATE, 2),
            Event::Read(0x5A400, CLEAR, 1),
            Event::Read(0x5A414, DISPLAY, 4),
            Event::Write(0x5A41C, CLEAR, 1, 0),
            Event::Call(Call::DrawSync5E5DC {
                pc: 0x5A43C,
                mode: 0
            }),
            Event::Call(Call::MoveImage5E948 {
                pc: 0x5A47C,
                rectangle: [0, 0, 512, 256],
                x: 0,
                y: 256,
            }),
            Event::Call(Call::DrawSync5E5DC {
                pc: 0x5A484,
                mode: 0
            }),
            Event::Read(0x5A490, TOGGLE, 4),
            Event::Write(0x5A4A4, TOGGLE, 4, 0),
            Event::Call(Call::ClearOt141B8 { pc: 0x5A4A8 }),
            Event::Call(Call::Progress5A280 { pc: 0x5A4B0 }),
            Event::Call(Call::Present11598 { pc: 0x5A4B8 }),
            Event::Call(Call::Upload1429C { pc: 0x5A4C0 }),
        ]
    );
}

#[test]
fn alternate_display_zero_uses_lower_source_and_upper_destination() {
    let mut owner = alternate(0, 0, 1);
    execute_5a4e8(&mut owner).unwrap();
    assert_eq!(
        owner.calls(),
        [
            Call::DrawSync5E5DC {
                pc: 0x5A468,
                mode: 0
            },
            Call::MoveImage5E948 {
                pc: 0x5A47C,
                rectangle: [0, 256, 512, 256],
                x: 0,
                y: 0,
            },
            Call::DrawSync5E5DC {
                pc: 0x5A484,
                mode: 0
            },
        ]
    );
    assert_eq!(
        owner.writes(),
        [
            Event::Write(0x5A41C, CLEAR, 1, 0),
            Event::Write(0x5A4D4, TOGGLE, 4, 1),
        ]
    );
}

#[test]
fn alternate_clear_zero_skips_copy_but_keeps_selected_toggle_path() {
    for (toggle, store_pc, value) in [(0, 0x5A4D4, 1), (1, 0x5A4A4, 0)] {
        let mut owner = alternate(1, toggle, 0);
        execute_5a4e8(&mut owner).unwrap();
        assert!(!owner.calls().iter().any(|call| {
            matches!(
                call,
                Call::DrawSync5E5DC { .. } | Call::MoveImage5E948 { .. }
            )
        }));
        assert_eq!(owner.writes()[0], Event::Write(store_pc, TOGGLE, 4, value));
    }
}

#[test]
fn repeated_calls_use_actual_toggle_instead_of_replaying_reference_counts() {
    let mut owner = ordinary(0, 0);
    owner.put32(TOGGLE, 0);
    execute_5a4e8(&mut owner).unwrap();
    assert_eq!(owner.writes(), [Event::Write(0x5A5C0, TOGGLE, 4, 1)]);

    owner.events.clear();
    owner.put32(WATCHDOG, 0);
    execute_5a4e8(&mut owner).unwrap();
    assert_eq!(
        owner.calls(),
        [
            Call::ClearOt141B8 { pc: 0x5A528 },
            Call::Present11598 { pc: 0x5A5A4 },
            Call::Upload1429C { pc: 0x5A5AC },
        ]
    );
    assert_eq!(owner.writes(), [Event::Write(0x5A524, TOGGLE, 4, 0)]);
    assert!(
        owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Read(0x5A534, WATCHDOG, 4)))
    );
}

#[test]
fn empty_and_unknown_addresses_are_typed_errors_without_fake_success() {
    let mut empty = TestOwner::default();
    assert_eq!(
        execute_5a4e8(&mut empty),
        Err(ActorError::Range("missing read16 5A4EC/7F778".into()))
    );
    assert_eq!(empty.events, [Event::Read(0x5A4EC, ALTERNATE, 2)]);

    let mut unknown = ordinary(4, 1);
    unknown.put32(STRINGS, 0xFFFF_FFFC);
    assert_eq!(
        execute_5a4e8(&mut unknown),
        Err(ActorError::Range("missing read32 5A570/00168".into()))
    );
    assert!(!unknown.calls().iter().any(|call| call.pc() == 0x5A574));
}

#[test]
fn every_nested_call_read_and_write_failure_preserves_exact_prefix() {
    for template in [
        ordinary(4, 3),
        ordinary(3, 3),
        alternate(1, 1, 1),
        alternate(0, 0, 1),
        alternate(1, 1, 0),
        {
            let mut owner = ordinary(0, 0);
            owner.put32(TOGGLE, 0);
            owner
        },
    ] {
        assert_every_failure_preserves_prefix(template);
    }
}
