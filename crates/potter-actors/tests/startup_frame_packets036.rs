#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_frame_packets::{
    Call, GenericOwner, execute_141b8, execute_1429c, execute_11474, execute_11598,
};

const TOGGLE: u32 = 0x7DB50;
const DISPLAY_TOGGLE: u32 = 0x7CB94;
const OT_BASE: u32 = 0x90000;
const OT_TAIL: u32 = OT_BASE + 0xFFC;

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

#[derive(Clone, Default)]
struct TestOwner {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    completed_writes: Vec<Event>,
    fail_at: Option<usize>,
    mutate_on_call: Option<(u32, u32, u32)>,
}

impl TestOwner {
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

impl GenericOwner for TestOwner {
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

    fn call(&mut self, call: Call) -> Result<(), ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!("injected call {:X}", call.pc())));
        }
        if let Some((pc, address, value)) = self.mutate_on_call
            && pc == call.pc()
        {
            self.put(address, 4, value);
        }
        Ok(())
    }
}

fn seed_clear(owner: &mut TestOwner, toggle: u32, gate: u32, flags: u32, special: u32) {
    let ot = 0x851C4u32.wrapping_add(toggle.wrapping_shl(12));
    let slot = special.wrapping_add(0xC00) >> 5;
    let offset = if slot < 0x101 {
        slot.wrapping_shl(2)
    } else {
        (slot >> 3).wrapping_add(0xE0).wrapping_shl(2)
    };
    owner.put(
        0x80330u32.wrapping_add(toggle.wrapping_shl(2)),
        4,
        0x1234_5678,
    );
    owner.put(0x7F3C4, 4, gate);
    owner.put(0x7DFC4, 4, flags);
    owner.put(0x7F428, 4, special);
    owner.put(ot.wrapping_add(offset), 4, 0xA1B2_C3D4);
}

fn clear_owner(initial: u32, gate: u32, flags: u32, special: u32) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put(TOGGLE, 4, initial);
    seed_clear(&mut owner, initial ^ 1, gate, flags, special);
    owner
}

fn seed_present(owner: &mut TestOwner, toggle: u32, enabled: u8) {
    let record = 0x7DDF0u32.wrapping_add(toggle.wrapping_mul(92));
    owner.put(record.wrapping_add(0x18), 1, u32::from(enabled));
    owner.put(record.wrapping_add(0x19), 1, 0x81);
    owner.put(record.wrapping_add(0x1A), 1, 0x7E);
    owner.put(record.wrapping_add(0x1B), 1, 0xFF);
    let offset = toggle.wrapping_mul(3).wrapping_shl(2);
    owner.put(0x7DD98u32.wrapping_add(offset), 4, 0xAB00_0001);
    owner.put(0x7DDD8u32.wrapping_add(offset), 4, 0xCD00_0002);
}

fn present_owner(initial: u32, enabled: u8) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put(DISPLAY_TOGGLE, 4, initial);
    owner.put(0x7FC00, 4, OT_BASE);
    owner.put(OT_TAIL, 4, 0x1200_0345);
    seed_present(&mut owner, initial ^ 1, enabled);
    owner
}

fn assert_every_failure_preserves_prefix(
    template: TestOwner,
    execute: fn(&mut TestOwner) -> Result<(), ActorError>,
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
fn raw_anchors_cover_calls_delay_slots_masks_and_special_branches() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x11478, 0x8F82_027C),
        (0x11484, 0xAF82_027C),
        (0x11488, 0x0C01_83AF),
        (0x11490, 0x8F82_027C),
        (0x114A8, 0x0C01_7B0E),
        (0x114B0, 0x8F83_027C),
        (0x114D4, 0x9082_0018),
        (0x114F0, 0x0C01_79D8),
        (0x1153C, 0xAC83_0000),
        (0x1155C, 0xACC3_0FFC),
        (0x11570, 0xACA2_0000),
        (0x11584, 0xACC2_0FFC),
        (0x1159C, 0x8F82_027C),
        (0x115BC, 0xAF82_027C),
        (0x115C0, 0x0C01_7B0E),
        (0x11654, 0xACC2_0FFC),
        (0x141CC, 0x8C84_DB50),
        (0x141E0, 0xAC24_DB50),
        (0x141E8, 0x0C01_7A80),
        (0x141FC, 0x8C63_DB50),
        (0x14204, 0x8C84_F3C4),
        (0x14220, 0x8C42_0000),
        (0x1422C, 0xAC26_FC00),
        (0x14230, 0x1080_0016),
        (0x14234, 0xAC62_0000),
        (0x1423C, 0x8C42_DFC4),
        (0x14254, 0x8C42_F428),
        (0x14264, 0x2C62_0101),
        (0x14268, 0x1440_0004),
        (0x1426C, 0x0003_1080),
        (0x14270, 0x0003_10C2),
        (0x1427C, 0x0046_1021),
        (0x14280, 0x8C42_0000),
        (0x14288, 0xACC2_0FF8),
        (0x142A4, 0x0C01_6CD5),
        (0x142B4, 0x8C84_DB50),
        (0x142C4, 0x0C01_7AC2),
        (0x142C8, 0x2484_FFFC),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw word {pc:05X}");
    }
    for pc in (0x11598..0x11664).step_by(4) {
        assert_ne!(raw_word(&bytes, pc), 0x0C01_83AF, "extra VSync at {pc:X}");
    }
}

#[test]
fn clear_gate_and_delay_slot_store_cover_both_toggles() {
    for initial in [0, 1] {
        let selected = initial ^ 1;
        let mut owner = clear_owner(initial, 0, 0, 0);
        execute_141b8(&mut owner).unwrap();
        assert_eq!(owner.get(TOGGLE, 4), selected);
        assert_eq!(owner.get(0x7FC00, 4), 0x851C4 + selected * 0x1000);
        assert_eq!(
            owner.get(0x7F77C + selected * 4, 4),
            0x1234_5678,
            "delay-slot cursor store"
        );
        assert_eq!(
            owner.events,
            vec![
                r(0x141CC, TOGGLE, 4),
                w(0x141E0, TOGGLE, 4, selected),
                Event::Call(Call::ClearOt5EA00 {
                    ot: 0x851C4 + selected * 0x1000,
                    length: 0x400,
                }),
                r(0x141FC, TOGGLE, 4),
                r(0x14204, 0x7F3C4, 4),
                r(0x14220, 0x80330 + selected * 4, 4),
                w(0x1422C, 0x7FC00, 4, 0x851C4 + selected * 0x1000),
                w(0x14234, 0x7F77C + selected * 4, 4, 0x1234_5678),
            ]
        );
    }
}

#[test]
fn clear_special_direct_indirect_flag_and_wrapping_boundaries() {
    for (special, expected_slot) in [
        (0xFFFF_F400, 0),
        (0x0000_1400, 0x100),
        (0x0000_1420, 0x101),
        (0xFFFF_FFFF, 0x5F),
    ] {
        let mut owner = clear_owner(0, 1, 0, special);
        execute_141b8(&mut owner).unwrap();
        let slot = special.wrapping_add(0xC00) >> 5;
        assert_eq!(slot, expected_slot);
        let offset = if slot < 0x101 {
            slot.wrapping_shl(2)
        } else {
            (slot >> 3).wrapping_add(0xE0).wrapping_shl(2)
        };
        assert_eq!(owner.get(0x861C4u32.wrapping_add(offset), 4), 0xA1B2_C3D4);
        assert!(owner.events.contains(&r(0x14254, 0x7F428, 4)));
    }
    let mut flagged = clear_owner(1, 1, 0x800, 0x1420);
    execute_141b8(&mut flagged).unwrap();
    assert!(
        flagged
            .events
            .contains(&w(0x14234, 0x7F77C, 4, 0x1234_5678))
    );
    assert!(
        !flagged
            .events
            .iter()
            .any(|event| matches!(event, Event::Read(pc, ..) if *pc == 0x14254))
    );
}

#[test]
fn clear_reloads_caller_mutated_toggle_gate_and_special_inputs() {
    let mut owner = clear_owner(0, 0, 0, 0);
    owner.mutate_on_call = Some((0x141E8, TOGGLE, 0xFFFF_FFFF));
    seed_clear(&mut owner, 0xFFFF_FFFF, 1, 0, 0x1420);
    execute_141b8(&mut owner).unwrap();
    assert!(owner.events.contains(&r(0x14220, 0x8032C, 4)));
    assert_eq!(owner.get(0x7FC00, 4), 0x851C4u32.wrapping_add(0xFFFF_F000));
    assert_eq!(owner.get(0x7F77C - 4, 4), 0x1234_5678);
}

#[test]
fn font_return_is_ignored_and_draw_argument_uses_reloaded_toggle() {
    for selected in [0, 1, 0x8000_0001] {
        let mut owner = TestOwner::default();
        owner.put(TOGGLE, 4, selected);
        owner.mutate_on_call = Some((0x142A4, TOGGLE, selected));
        execute_1429c(&mut owner).unwrap();
        assert_eq!(
            owner.events,
            vec![
                Event::Call(Call::FontEnd5B354),
                r(0x142B4, TOGGLE, 4),
                Event::Call(Call::DrawOt5EB08 {
                    ot: 0x861C4u32
                        .wrapping_add(selected.wrapping_shl(12))
                        .wrapping_sub(4),
                }),
            ]
        );
    }
}

#[test]
fn loading_has_no_vsync_and_ordinary_optional_display_has_exact_arguments() {
    for initial in [0, 1] {
        let selected = initial ^ 1;
        let mut loading = present_owner(initial, 1);
        execute_11598(&mut loading).unwrap();
        assert!(
            !loading
                .events
                .iter()
                .any(|event| matches!(event, Event::Call(Call::VSync60EBC { .. })))
        );
        assert_eq!(
            loading.events[2],
            Event::Call(Call::DisplayEnv5EC38 {
                pc: 0x115C0,
                display: 0x7DDB0 + selected * 20,
            })
        );
        assert!(
            !loading
                .events
                .iter()
                .any(|event| matches!(event, Event::Call(Call::Call5E760 { .. })))
        );

        let mut ordinary = present_owner(initial, 1);
        execute_11474(&mut ordinary).unwrap();
        let record = 0x7DDF0 + selected * 92;
        assert_eq!(
            ordinary.events[2],
            Event::Call(Call::VSync60EBC { mode: 0 })
        );
        assert!(
            ordinary
                .events
                .contains(&Event::Call(Call::DisplayEnv5EC38 {
                    pc: 0x114A8,
                    display: 0x7DDB0 + selected * 20,
                }))
        );
        assert!(ordinary.events.contains(&Event::Call(Call::Call5E760 {
            record,
            red: 0x81,
            green: 0x7E,
            blue: 0xFF,
        })));
    }
    let mut disabled = present_owner(0, 0);
    execute_11474(&mut disabled).unwrap();
    assert!(
        !disabled
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(Call::Call5E760 { .. })))
    );
}

#[test]
fn present_linked_stores_preserve_masks_and_read_after_write_values() {
    for (execute, first_write, tail_write, second_write, final_write) in [
        (
            execute_11598 as fn(&mut TestOwner) -> Result<(), ActorError>,
            0x1160C,
            0x1162C,
            0x11640,
            0x11654,
        ),
        (
            execute_11474 as fn(&mut TestOwner) -> Result<(), ActorError>,
            0x1153C,
            0x1155C,
            0x11570,
            0x11584,
        ),
    ] {
        let mut owner = present_owner(1, 0);
        execute(&mut owner).unwrap();
        assert_eq!(owner.get(0x7DD98, 4), 0xAB00_0345);
        assert_eq!(owner.get(0x7DDD8, 4), 0xCD07_DD98);
        assert_eq!(owner.get(OT_TAIL, 4), 0x1207_DDD8);
        for pc in [first_write, tail_write, second_write, final_write] {
            assert!(
                owner
                    .completed_writes
                    .iter()
                    .any(|event| matches!(event, Event::Write(event_pc, ..) if *event_pc == pc))
            );
        }
    }
}

#[test]
fn every_nested_boundary_reloads_globals_after_caller_mutation() {
    let mut ordinary = present_owner(0, 1);
    ordinary.mutate_on_call = Some((0x11488, DISPLAY_TOGGLE, 1));
    seed_present(&mut ordinary, 1, 0);
    execute_11474(&mut ordinary).unwrap();
    assert!(
        ordinary
            .events
            .contains(&Event::Call(Call::DisplayEnv5EC38 {
                pc: 0x114A8,
                display: 0x7DDC4,
            }))
    );
    assert!(
        !ordinary
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(Call::Call5E760 { .. })))
    );

    let mut after_color = present_owner(0, 1);
    after_color.mutate_on_call = Some((0x114F0, DISPLAY_TOGGLE, 0));
    seed_present(&mut after_color, 0, 1);
    execute_11474(&mut after_color).unwrap();
    assert!(after_color.events.contains(&r(0x11528, 0x7DD98, 4)));

    let mut loading = present_owner(0, 1);
    loading.mutate_on_call = Some((0x115C0, DISPLAY_TOGGLE, 1));
    seed_present(&mut loading, 1, 1);
    execute_11598(&mut loading).unwrap();
    assert!(loading.events.contains(&r(0x115F8, 0x7DDA4, 4)));
}

#[test]
fn wrapping_toggle_addresses_and_failed_store_preservation() {
    let mut wrapping = present_owner(0x8000_0000, 0);
    execute_11598(&mut wrapping).unwrap();
    let selected = 0x8000_0001u32;
    let offset = selected.wrapping_mul(3).wrapping_shl(2);
    assert_eq!(
        wrapping.get(0x7DD98u32.wrapping_add(offset), 4),
        0xAB00_0345
    );

    let mut owner = clear_owner(0, 0, 0, 0);
    owner.put(0x7F780, 4, 0xDEAD_BEEF);
    owner.fail_at = Some(7);
    assert!(execute_141b8(&mut owner).is_err());
    assert_eq!(owner.get(0x7F780, 4), 0xDEAD_BEEF);
    assert_eq!(owner.get(0x7FC00, 4), 0x861C4);
}

#[test]
fn every_reached_read_write_and_call_failure_preserves_exact_prefix() {
    assert_every_failure_preserves_prefix(clear_owner(0, 0, 0, 0), execute_141b8);
    assert_every_failure_preserves_prefix(clear_owner(1, 1, 0, 0x1420), execute_141b8);
    let mut font = TestOwner::default();
    font.put(TOGGLE, 4, 1);
    assert_every_failure_preserves_prefix(font, execute_1429c);
    assert_every_failure_preserves_prefix(present_owner(0, 1), execute_11598);
    assert_every_failure_preserves_prefix(present_owner(1, 1), execute_11474);
}

#[test]
fn missing_inputs_are_errors_not_whole_function_fake_success() {
    for execute in [
        execute_141b8 as fn(&mut TestOwner) -> Result<(), ActorError>,
        execute_1429c,
        execute_11598,
        execute_11474,
    ] {
        let mut empty = TestOwner::default();
        assert!(execute(&mut empty).is_err());
    }
}
