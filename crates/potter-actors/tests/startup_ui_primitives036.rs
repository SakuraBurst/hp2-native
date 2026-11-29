#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_ui_primitives::{Owner, execute_2c5c8, execute_5a070};

const INDEX: u32 = 0x0007_DB50;
const CURSORS: u32 = 0x0007_F77C;
const OT: u32 = 0x0007_FC00;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
}

fn r(pc: u32, address: u32, width: u8) -> Event {
    Event::Read(pc, address, width)
}

fn w(pc: u32, address: u32, width: u8, value: u32) -> Event {
    Event::Write(pc, address, width, value)
}

type ReadHook = fn(&mut TestOwner, u32, u32, u32) -> u32;

#[derive(Default)]
struct TestOwner {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    completed_writes: Vec<Event>,
    fail_at: Option<usize>,
    read_hook: Option<ReadHook>,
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
            let part = u32::from(
                self.bytes
                    .get(&address.wrapping_add(u32::from(byte)))
                    .copied()
                    .unwrap_or(0),
            );
            value |= part.wrapping_shl(u32::from(byte) * 8);
        }
        value
    }

    fn fail_here(&self) -> bool {
        self.fail_at == Some(self.events.len() - 1)
    }

    fn failure(&self) -> ActorError {
        ActorError::Range(format!("injected operation {}", self.events.len() - 1))
    }
}

impl Owner for TestOwner {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.events.push(r(pc, address, 1));
        if self.fail_here() {
            return Err(self.failure());
        }
        let value = self.get(address, 1);
        if let Some(hook) = self.read_hook {
            Ok(hook(self, pc, address, value) as u8)
        } else {
            Ok(value as u8)
        }
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.events.push(r(pc, address, 4));
        if self.fail_here() {
            return Err(self.failure());
        }
        let value = self.get(address, 4);
        if let Some(hook) = self.read_hook {
            Ok(hook(self, pc, address, value))
        } else {
            Ok(value)
        }
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.events.push(w(pc, address, width, value));
        if self.fail_here() {
            return Err(self.failure());
        }
        self.put(address, width, value);
        self.completed_writes.push(w(pc, address, width, value));
        Ok(())
    }
}

fn owner(index: u32, packet: u32, ot: u32) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put(INDEX, 4, index);
    owner.put(CURSORS.wrapping_add(index.wrapping_shl(2)), 4, packet);
    owner.put(OT, 4, ot);
    owner.put(packet, 4, 0xA987_6543);
    owner.put(ot, 4, 0x1234_5678);
    owner
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn raw_us_gam_anchors_cover_branches_widths_links_and_tail_reloads() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x5A07C, 0x8C42_DB50),
        (0x5A090, 0x8C48_0000),
        (0x5A09C, 0xA102_0003),
        (0x5A0A4, 0x1060_0008),
        (0x5A0A8, 0xA102_0007),
        (0x5A0B0, 0xA502_0018),
        (0x5A0CC, 0xA502_0020),
        (0x5A0E8, 0xA502_0022),
        (0x5A108, 0xA502_0016),
        (0x5A118, 0x8D03_0000),
        (0x5A12C, 0xA102_0024),
        (0x5A144, 0x8C84_FC00),
        (0x5A14C, 0x8C82_0000),
        (0x5A160, 0xAD03_0000),
        (0x5A164, 0x8C82_0000),
        (0x5A174, 0xAC82_0000),
        (0x5A17C, 0x8C42_DB50),
        (0x5A190, 0x03E0_0008),
        (0x5A194, 0xAC48_0000),
        (0x2C5DC, 0x8C42_DB50),
        (0x2C5F0, 0x8C48_0000),
        (0x2C5F4, 0x3082_0002),
        (0x2C5FC, 0x1040_0005),
        (0x2C604, 0x9102_0007),
        (0x2C608, 0x3084_0001),
        (0x2C610, 0x3442_0002),
        (0x2C618, 0xA102_0003),
        (0x2C620, 0xA102_0007),
        (0x2C638, 0x0147_1023),
        (0x2C63C, 0x0004_2080),
        (0x2C658, 0x8C42_FC00),
        (0x2C65C, 0x8D03_0000),
        (0x2C678, 0x8C82_0000),
        (0x2C68C, 0xAD03_0000),
        (0x2C690, 0x8C82_0000),
        (0x2C6A0, 0xAC82_0000),
        (0x2C6A8, 0x8C42_DB50),
        (0x2C6BC, 0x03E0_0008),
        (0x2C6C0, 0xAC48_0000),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw US.GAM word {pc:05X}");
    }
}

#[test]
fn textured_bar_zero_branch_has_exact_source_order_and_no_clut_0e_store() {
    let packet = 0x0012_3456;
    let ot = 0x0008_1234;
    let mut owner = owner(3, packet, ot);
    owner.put(packet + 0x0E, 2, 0xBEEF);
    let args = [0xFFFF_FFF0, 0x20, 0x1FE, 0x1FF, 0x20, 0x30, 0x10, 0];
    assert_eq!(
        execute_5a070(&mut owner, args).unwrap(),
        CURSORS.wrapping_add((3_u32).wrapping_shl(2))
    );
    assert_eq!(
        owner.events,
        [
            r(0x5A07C, INDEX, 4),
            r(0x5A090, CURSORS + 12, 4),
            w(0x5A09C, packet + 3, 1, 9),
            w(0x5A0A8, packet + 7, 1, 0x2C),
            w(0x5A0CC, packet + 0x20, 2, 0x10),
            w(0x5A0D0, packet + 0x10, 2, 0x10),
            w(0x5A0D8, packet + 0x18, 2, 0xFFFF_FFF0),
            w(0x5A0DC, packet + 8, 2, 0xFFFF_FFF0),
            w(0x5A0E0, packet + 0x12, 2, 0x20),
            w(0x5A0E4, packet + 0x0A, 2, 0x20),
            w(0x5A0E8, packet + 0x22, 2, 0x50),
            w(0x5A0EC, packet + 0x1A, 2, 0x50),
            w(0x5A0F8, packet + 4, 1, 0x80),
            w(0x5A0FC, packet + 5, 1, 0x80),
            w(0x5A100, packet + 6, 1, 0x80),
            w(0x5A108, packet + 0x16, 2, 0x11F),
            w(0x5A10C, packet + 0x1C, 1, 0x1FE),
            w(0x5A110, packet + 0x0C, 1, 0x1FE),
            r(0x5A118, packet, 4),
            w(0x5A120, packet + 0x15, 1, 0x1FF),
            w(0x5A124, packet + 0x0D, 1, 0x1FF),
            w(0x5A12C, packet + 0x24, 1, 0x20E),
            w(0x5A130, packet + 0x14, 1, 0x20E),
            w(0x5A138, packet + 0x25, 1, 0x22F),
            w(0x5A13C, packet + 0x1D, 1, 0x22F),
            r(0x5A144, OT, 4),
            r(0x5A14C, ot, 4),
            w(0x5A160, packet, 4, 0x0934_5678),
            r(0x5A164, ot, 4),
            w(0x5A174, ot, 4, 0x1212_3456),
            r(0x5A17C, INDEX, 4),
            w(0x5A194, CURSORS + 12, 4, packet + 0x28),
        ]
    );
    assert_eq!(owner.get(packet + 0x0E, 2), 0xBEEF);
    assert_eq!(owner.get(packet + 0x16, 2), 0x11F);
    assert_eq!(owner.get(packet + 0x24, 1), 0x0E);
}

#[test]
fn textured_bar_nonzero_branch_reverses_horizontal_endpoints() {
    let packet = 0x0020_0000;
    let mut owner = owner(0, packet, 0x0008_0000);
    assert_eq!(
        execute_5a070(&mut owner, [7, 9, 11, 13, 15, 17, 19, 0x8000_0000]).unwrap(),
        CURSORS.wrapping_add((0_u32).wrapping_shl(2))
    );
    assert_eq!(
        &owner.events[2..10],
        [
            w(0x5A09C, packet + 3, 1, 9),
            w(0x5A0A8, packet + 7, 1, 0x2C),
            w(0x5A0B0, packet + 0x18, 2, 22),
            w(0x5A0B4, packet + 8, 2, 22),
            w(0x5A0BC, packet + 0x20, 2, 7),
            w(0x5A0C4, packet + 0x10, 2, 7),
            w(0x5A0E0, packet + 0x12, 2, 9),
            w(0x5A0E4, packet + 0x0A, 2, 9),
        ]
    );
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, w_event if *w_event == w(0x5A0CC, packet + 0x20, 2, 22)))
    );
}

fn mutate_reads(owner: &mut TestOwner, pc: u32, _address: u32, value: u32) -> u32 {
    match pc {
        0x5A164 => 0xFE00_0001,
        0x5A17C => {
            owner.put(INDEX, 4, 5);
            5
        }
        _ => value,
    }
}

#[test]
fn textured_bar_uses_second_ot_read_and_tail_index_reload_for_result_and_cursor() {
    let packet = 0x0000_4321;
    let ot = 0x0008_1000;
    let mut owner = owner(1, packet, ot);
    owner.read_hook = Some(mutate_reads);
    assert_eq!(
        execute_5a070(&mut owner, [0; 8]).unwrap(),
        CURSORS.wrapping_add((5_u32).wrapping_shl(2))
    );
    assert!(owner.events.contains(&w(0x5A160, packet, 4, 0x0934_5678)));
    assert!(owner.events.contains(&w(0x5A174, ot, 4, 0xFE00_4321)));
    assert!(
        owner
            .events
            .contains(&w(0x5A194, CURSORS + 20, 4, packet + 0x28))
    );
    assert!(
        !owner
            .events
            .contains(&w(0x5A194, CURSORS + 4, 4, packet + 0x28))
    );
}

#[test]
fn textured_bar_wraps_packet_addresses_coordinates_and_uv_bytes() {
    let packet = 0xFFFF_FFF8;
    let mut owner = owner(u32::MAX, packet, 0x20);
    owner.put(CURSORS.wrapping_add(u32::MAX.wrapping_shl(2)), 4, packet);
    assert_eq!(
        execute_5a070(&mut owner, [u32::MAX, 0xFFFF_FFFF, 0xFF, 0xFE, 2, 3, 2, 1]).unwrap(),
        CURSORS.wrapping_sub(4)
    );
    assert!(owner.events.contains(&w(0x5A09C, 0xFFFF_FFFB, 1, 9)));
    assert!(owner.events.contains(&w(0x5A0BC, 0x0000_0018, 2, u32::MAX)));
    assert!(owner.events.contains(&w(0x5A0E8, 0x0000_001A, 2, 2)));
    assert!(owner.events.contains(&w(0x5A12C, 0x0000_001C, 1, 0x101)));
    assert!(owner.events.contains(&w(0x5A138, 0x0000_001D, 1, 0x101)));
    assert!(owner.events.contains(&w(0x5A194, 0x0007_F778, 4, 0x20)));
}

#[test]
fn rectangle_normal_branch_retains_all_ot_flag_bits_and_masks_stack_colors() {
    let packet = 0x0034_5678;
    let ot = 0x0008_2000;
    let mut owner = owner(2, packet, ot);
    owner.put(ot + 16, 4, 0x1234_5678);
    let args = [u32::MAX, 0x8000_0000, 2, 1, 0x123, 0x234, 0x345, 4];
    assert_eq!(
        execute_2c5c8(&mut owner, args).unwrap(),
        CURSORS.wrapping_add((2_u32).wrapping_shl(2))
    );
    assert_eq!(
        owner.events,
        [
            r(0x2C5DC, INDEX, 4),
            r(0x2C5F0, CURSORS + 8, 4),
            w(0x2C618, packet + 3, 1, 5),
            w(0x2C620, packet + 7, 1, 0x28),
            w(0x2C630, packet + 0x14, 2, 1),
            w(0x2C634, packet + 0x0C, 2, 1),
            w(0x2C640, packet + 0x0E, 2, 0x7FFF_FFFF),
            w(0x2C644, packet + 0x0A, 2, 0x7FFF_FFFF),
            w(0x2C648, packet + 4, 1, 0x23),
            w(0x2C64C, packet + 5, 1, 0x34),
            w(0x2C650, packet + 6, 1, 0x45),
            r(0x2C658, OT, 4),
            r(0x2C65C, packet, 4),
            w(0x2C664, packet + 0x10, 2, u32::MAX),
            w(0x2C668, packet + 8, 2, u32::MAX),
            w(0x2C66C, packet + 0x16, 2, 0x8000_0000),
            w(0x2C670, packet + 0x12, 2, 0x8000_0000),
            r(0x2C678, ot + 16, 4),
            w(0x2C68C, packet, 4, 0x0534_5678),
            r(0x2C690, ot + 16, 4),
            w(0x2C6A0, ot + 16, 4, 0x1234_5678),
            r(0x2C6A8, INDEX, 4),
            w(0x2C6C0, CURSORS + 8, 4, packet + 0x18),
        ]
    );
    assert!(!owner.events.contains(&r(0x2C604, packet + 7, 1)));
}

#[test]
fn rectangle_flag_two_reads_old_opcode_preserves_length_and_masks_only_ot_selector() {
    let packet = 0x0000_8888;
    let ot = 0x0008_3000;
    let mut owner = owner(0, packet, ot);
    owner.put(packet + 3, 1, 0xA5);
    owner.put(packet + 7, 1, 0x40);
    owner.put(ot + 4, 4, 0x7654_3210);
    assert_eq!(
        execute_2c5c8(&mut owner, [1, 2, 3, 4, 5, 6, 7, 3]).unwrap(),
        CURSORS.wrapping_add((0_u32).wrapping_shl(2))
    );
    assert_eq!(
        &owner.events[2..5],
        [
            r(0x2C604, packet + 7, 1),
            w(0x2C620, packet + 7, 1, 0x42),
            w(0x2C630, packet + 0x14, 2, 4),
        ]
    );
    assert_eq!(owner.get(packet + 3, 1), 0xA5);
    assert!(owner.events.contains(&r(0x2C678, ot + 4, 4)));
    assert!(owner.events.contains(&w(0x2C6A0, ot + 4, 4, 0x7600_8888)));
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Write(0x2C618, ..)))
    );
}

fn mutate_rectangle_tail(owner: &mut TestOwner, pc: u32, _address: u32, value: u32) -> u32 {
    if pc == 0x2C6A8 {
        owner.put(INDEX, 4, 7);
        7
    } else if pc == 0x2C690 {
        0xBC00_0000
    } else {
        value
    }
}

#[test]
fn rectangle_tail_reload_controls_v0_and_cursor_and_ot_reread_controls_high_bits() {
    let packet = 0x0000_2222;
    let ot = 0x0008_4000;
    let mut owner = owner(1, packet, ot);
    owner.read_hook = Some(mutate_rectangle_tail);
    assert_eq!(
        execute_2c5c8(&mut owner, [0, 0, 0, 0, 0, 0, 0, 2]).unwrap(),
        CURSORS.wrapping_add((7_u32).wrapping_shl(2))
    );
    assert!(owner.events.contains(&w(0x2C6A0, ot, 4, 0xBC00_2222)));
    assert!(
        owner
            .events
            .contains(&w(0x2C6C0, CURSORS + 28, 4, packet + 0x18))
    );
}

#[test]
fn rectangle_ot_address_and_packet_advance_wrap_without_host_overflow() {
    let packet = 0xFFFF_FFF8;
    let mut owner = owner(u32::MAX, packet, 0x20);
    owner.put(CURSORS.wrapping_add(u32::MAX.wrapping_shl(2)), 4, packet);
    assert_eq!(
        execute_2c5c8(&mut owner, [0, 0, 0, 0, 0, 0, 0, 0xFFFF_FFFC]).unwrap(),
        CURSORS.wrapping_sub(4)
    );
    assert!(owner.events.contains(&r(0x2C678, 0x10, 4)));
    assert!(owner.events.contains(&w(0x2C6C0, 0x0007_F778, 4, 0x10)));
}

fn assert_failure_sweep_bar(args: [u32; 8]) {
    let mut baseline = owner(0, 0x0010_0000, 0x0008_0000);
    execute_5a070(&mut baseline, args).unwrap();
    for fail_at in 0..baseline.events.len() {
        let mut owner = owner(0, 0x0010_0000, 0x0008_0000);
        owner.fail_at = Some(fail_at);
        assert_eq!(
            execute_5a070(&mut owner, args),
            Err(ActorError::Range(format!("injected operation {fail_at}"))),
            "bar args {args:?}, operation {fail_at}"
        );
        assert_eq!(owner.events, baseline.events[..=fail_at]);
        let expected_completed: Vec<_> = baseline
            .completed_writes
            .iter()
            .take_while(|event| {
                baseline
                    .events
                    .iter()
                    .position(|candidate| candidate == *event)
                    .unwrap()
                    < fail_at
            })
            .copied()
            .collect();
        assert_eq!(owner.completed_writes, expected_completed);
    }
}

fn assert_failure_sweep_rectangle(args: [u32; 8]) {
    let mut baseline = owner(0, 0x0010_0000, 0x0008_0000);
    execute_2c5c8(&mut baseline, args).unwrap();
    for fail_at in 0..baseline.events.len() {
        let mut owner = owner(0, 0x0010_0000, 0x0008_0000);
        owner.fail_at = Some(fail_at);
        assert_eq!(
            execute_2c5c8(&mut owner, args),
            Err(ActorError::Range(format!("injected operation {fail_at}"))),
            "rectangle args {args:?}, operation {fail_at}"
        );
        assert_eq!(owner.events, baseline.events[..=fail_at]);
        let expected_completed: Vec<_> = baseline
            .completed_writes
            .iter()
            .take_while(|event| {
                baseline
                    .events
                    .iter()
                    .position(|candidate| candidate == *event)
                    .unwrap()
                    < fail_at
            })
            .copied()
            .collect();
        assert_eq!(owner.completed_writes, expected_completed);
    }
}

#[test]
fn every_read_and_completed_write_failure_preserves_exact_prefix_on_all_branches() {
    assert_failure_sweep_bar([1, 2, 3, 4, 5, 6, 7, 0]);
    assert_failure_sweep_bar([1, 2, 3, 4, 5, 6, 7, 1]);
    assert_failure_sweep_rectangle([1, 2, 3, 4, 5, 6, 7, 0]);
    assert_failure_sweep_rectangle([1, 2, 3, 4, 5, 6, 7, 2]);
}

#[test]
fn late_packet_failure_leaves_partial_packet_and_does_not_touch_ot_or_cursor() {
    let packet = 0x0010_0000;
    let ot = 0x0008_0000;
    let mut baseline = owner(0, packet, ot);
    execute_5a070(&mut baseline, [1, 2, 3, 4, 5, 6, 7, 0]).unwrap();
    let fail_at = baseline
        .events
        .iter()
        .position(|event| *event == w(0x5A160, packet, 4, 0x0934_5678))
        .unwrap();
    let mut owner = owner(0, packet, ot);
    owner.fail_at = Some(fail_at);
    assert!(execute_5a070(&mut owner, [1, 2, 3, 4, 5, 6, 7, 0]).is_err());
    assert_eq!(owner.get(packet + 3, 1), 9);
    assert_eq!(owner.get(packet + 0x16, 2), 0x11F);
    assert_eq!(owner.get(packet, 4), 0x0987_6543);
    assert_eq!(owner.get(ot, 4), 0x1234_5678);
    assert_eq!(owner.get(CURSORS, 4), packet);
}
