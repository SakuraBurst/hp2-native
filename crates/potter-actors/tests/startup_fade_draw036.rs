#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_fade_draw::{Call, Owner, execute_29768};

const COUNTER: u32 = 0x0007_D14C;
const TEMP: u32 = 0x0007_D154;
const INDEX: u32 = 0x0007_DB50;
const CURSORS: u32 = 0x0007_F77C;
const OT: u32 = 0x0007_FC00;
const HIGH: u32 = 0xFF00_0000;
const LOW: u32 = 0x00FF_FFFF;
const PACKET: u32 = 0x0012_3456;
const TABLE: u32 = 0x0008_1234;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32),
    Masked(u32, u32, u32),
    Write(u32, u32, u8, u32),
    Call(Call),
}

fn r(pc: u32, address: u32) -> Event {
    Event::Read(pc, address)
}

fn m(pc: u32, address: u32, mask: u32) -> Event {
    Event::Masked(pc, address, mask)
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
    after_call: Option<(u32, u32, u32)>,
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

    fn fail_here(&self) -> bool {
        self.fail_at == Some(self.events.len() - 1)
    }

    fn error(&self) -> ActorError {
        ActorError::Range(format!("injected operation {}", self.events.len() - 1))
    }

    fn read(&mut self, pc: u32, address: u32, mask: u32, masked: bool) -> Result<u32, ActorError> {
        self.events.push(if masked {
            m(pc, address, mask)
        } else {
            r(pc, address)
        });
        if self.fail_here() {
            return Err(self.error());
        }
        let mut value = 0;
        for byte in 0..4_u32 {
            let bit = 1_u32.wrapping_shl(byte * 8);
            if mask & (0xFF_u32.wrapping_shl(byte * 8)) == 0 {
                continue;
            }
            let part = self
                .bytes
                .get(&address.wrapping_add(byte))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!("missing {pc:05X}/{address:05X}/{byte}"))
                })?;
            value |= u32::from(part).wrapping_shl(byte * 8);
            let _ = bit;
        }
        Ok(value)
    }
}

impl Owner for TestOwner {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, u32::MAX, false)
    }

    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.read(pc, address, mask, true)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.events.push(w(pc, address, width, value));
        if self.fail_here() {
            return Err(self.error());
        }
        self.put(address, width, value);
        self.completed_writes.push(w(pc, address, width, value));
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<(), ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_here() {
            return Err(self.error());
        }
        if let Some((temp, ot, index)) = self.after_call {
            self.put(TEMP, 4, temp);
            self.put(OT, 4, ot);
            self.put(INDEX, 4, index);
        }
        Ok(())
    }
}

fn owner(counter: u32, packet: u32, ot: u32) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put(COUNTER, 4, counter);
    owner.put(INDEX, 4, 1);
    owner.put(CURSORS + 4, 4, packet);
    owner.put(OT, 4, ot);
    owner.put(ot, 3, 0x0065_4321);
    owner.put(ot + 3, 1, 0x12);
    owner.put(packet + 3, 1, 0xA9);
    owner.put(packet + 0x13, 1, 0xAB);
    owner
}

fn call() -> Event {
    Event::Call(Call::Call62A9C {
        pc: 0x2992C,
        args: [PACKET + 0x10, 0, 1, 0x148, 0],
    })
}

fn raw_word(bytes: &[u8], pc: u32) -> u32 {
    let offset = (pc - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn raw_us_gam_words_anchor_every_owner_pc_and_delay_slots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x29768, 0x8F84_0834),
        (0x2977C, 0x0480_0084),
        (0x29784, 0x2882_0100),
        (0x29788, 0x1440_0035),
        (0x29794, 0x8C42_DB50),
        (0x297A8, 0x8C43_0000),
        (0x297B0, 0xAF83_083C),
        (0x297B4, 0xA062_0003),
        (0x297B8, 0x8F83_083C),
        (0x297C0, 0xA062_0007),
        (0x297C4, 0x8F82_083C),
        (0x297CC, 0xA440_0008),
        (0x297D0, 0x8F82_083C),
        (0x297D8, 0xA440_000A),
        (0x297DC, 0x8F83_083C),
        (0x297E4, 0xA462_000C),
        (0x297E8, 0x8F83_083C),
        (0x297F0, 0xA462_000E),
        (0x297F4, 0x8F82_083C),
        (0x297FC, 0xA040_0006),
        (0x29800, 0xA040_0005),
        (0x29804, 0xA040_0004),
        (0x29808, 0x8F85_083C),
        (0x29810, 0x8C84_FC00),
        (0x29814, 0x8CA3_0000),
        (0x29818, 0x8C82_0000),
        (0x29828, 0xACA3_0000),
        (0x2982C, 0x8C83_0000),
        (0x29830, 0x8F82_083C),
        (0x29840, 0xAC83_0000),
        (0x29844, 0x8F83_083C),
        (0x2984C, 0x8C42_DB50),
        (0x29858, 0x0800_A662),
        (0x2985C, 0x0048_1021),
        (0x2986C, 0x8C42_DB50),
        (0x2987C, 0x8C43_0000),
        (0x29884, 0xAF83_083C),
        (0x29888, 0xA062_0003),
        (0x2988C, 0x8F83_083C),
        (0x29894, 0xA062_0007),
        (0x29898, 0x8F82_083C),
        (0x298A0, 0xA440_0008),
        (0x298A4, 0x8F82_083C),
        (0x298AC, 0xA440_000A),
        (0x298B0, 0x8F83_083C),
        (0x298B8, 0xA462_000C),
        (0x298BC, 0x8F83_083C),
        (0x298C4, 0xA462_000E),
        (0x298C8, 0x8F82_083C),
        (0x298D0, 0xA044_0006),
        (0x298D4, 0xA044_0005),
        (0x298D8, 0xA044_0004),
        (0x298DC, 0x8F85_083C),
        (0x298E4, 0x8C84_FC00),
        (0x298E8, 0x8CA3_0000),
        (0x298EC, 0x8C82_0000),
        (0x298FC, 0xACA3_0000),
        (0x29900, 0x8C83_0000),
        (0x29904, 0x8F82_083C),
        (0x29914, 0xAC83_0000),
        (0x29918, 0x8F82_083C),
        (0x29920, 0xAFA0_0010),
        (0x29924, 0x2442_0010),
        (0x29928, 0xAF82_083C),
        (0x2992C, 0x0C01_8AA7),
        (0x29930, 0x0040_2021),
        (0x29934, 0x8F85_083C),
        (0x2993C, 0x8C84_FC00),
        (0x29940, 0x8CA3_0000),
        (0x29944, 0x8C82_0000),
        (0x29954, 0xACA3_0000),
        (0x29958, 0x8C83_0000),
        (0x2995C, 0x8F82_083C),
        (0x2996C, 0xAC83_0000),
        (0x29970, 0x8F83_083C),
        (0x29978, 0x8C42_DB50),
        (0x2997C, 0x2463_000C),
        (0x29988, 0xAF83_083C),
        (0x2998C, 0xAC43_0000),
        (0x299A0, 0x03E0_0008),
        (0x299A4, 0x27BD_0028),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw US.GAM word {pc:05X}");
    }
}

#[test]
fn negative_and_signed_minimum_return_without_stores() {
    for counter in [u32::MAX, 0xFFFF_FF80, 0x8000_0000] {
        let mut owner = owner(counter, PACKET, TABLE);
        execute_29768(&mut owner).unwrap();
        assert_eq!(owner.events, [r(0x29768, COUNTER)], "counter {counter:08X}");
        assert!(owner.completed_writes.is_empty());
    }
}

#[test]
fn zero_has_exact_semi_transparent_read_store_call_order() {
    let mut owner = owner(0, PACKET, TABLE);
    execute_29768(&mut owner).unwrap();
    let next = PACKET + 0x10;
    assert_eq!(
        owner.events,
        [
            r(0x29768, COUNTER),
            r(0x2986C, INDEX),
            r(0x2987C, CURSORS + 4),
            w(0x29884, TEMP, 4, PACKET),
            w(0x29888, PACKET + 3, 1, 3),
            r(0x2988C, TEMP),
            w(0x29894, PACKET + 7, 1, 0x62),
            r(0x29898, TEMP),
            w(0x298A0, PACKET + 8, 2, 0),
            r(0x298A4, TEMP),
            w(0x298AC, PACKET + 0x0A, 2, 0),
            r(0x298B0, TEMP),
            w(0x298B8, PACKET + 0x0C, 2, 0x200),
            r(0x298BC, TEMP),
            w(0x298C4, PACKET + 0x0E, 2, 0x100),
            r(0x298C8, TEMP),
            w(0x298D0, PACKET + 6, 1, 0),
            w(0x298D4, PACKET + 5, 1, 0),
            w(0x298D8, PACKET + 4, 1, 0),
            r(0x298DC, TEMP),
            r(0x298E4, OT),
            m(0x298E8, PACKET, HIGH),
            m(0x298EC, TABLE, LOW),
            w(0x298FC, PACKET, 4, 0x0365_4321),
            m(0x29900, TABLE, HIGH),
            r(0x29904, TEMP),
            w(0x29914, TABLE, 4, 0x1212_3456),
            r(0x29918, TEMP),
            w(0x29928, TEMP, 4, next),
            call(),
            r(0x29934, TEMP),
            r(0x2993C, OT),
            m(0x29940, next, HIGH),
            m(0x29944, TABLE, LOW),
            w(0x29954, next, 4, 0xAB12_3456),
            m(0x29958, TABLE, HIGH),
            r(0x2995C, TEMP),
            w(0x2996C, TABLE, 4, 0x1212_3466),
            r(0x29970, TEMP),
            r(0x29978, INDEX),
            w(0x29988, TEMP, 4, next + 0x0C),
            w(0x2998C, CURSORS + 4, 4, next + 0x0C),
        ]
    );
    assert_eq!(owner.get(TEMP, 4), PACKET + 0x1C);
    assert_eq!(owner.get(CURSORS + 4, 4), PACKET + 0x1C);
}

#[test]
fn counter_255_reaches_all_color_bytes_and_actual_nested_arguments() {
    let mut owner = owner(255, PACKET, TABLE);
    execute_29768(&mut owner).unwrap();
    assert!(owner.events.contains(&w(0x29894, PACKET + 7, 1, 0x62)));
    for event in [
        w(0x298D0, PACKET + 6, 1, 255),
        w(0x298D4, PACKET + 5, 1, 255),
        w(0x298D8, PACKET + 4, 1, 255),
        call(),
    ] {
        assert!(owner.events.contains(&event), "missing {event:?}");
    }
    assert_eq!(owner.get(PACKET + 4, 4), 0x62FF_FFFF);
}

#[test]
fn counter_256_has_exact_opaque_order_and_no_nested_call() {
    let mut owner = owner(256, PACKET, TABLE);
    execute_29768(&mut owner).unwrap();
    assert_eq!(
        owner.events,
        [
            r(0x29768, COUNTER),
            r(0x29794, INDEX),
            r(0x297A8, CURSORS + 4),
            w(0x297B0, TEMP, 4, PACKET),
            w(0x297B4, PACKET + 3, 1, 3),
            r(0x297B8, TEMP),
            w(0x297C0, PACKET + 7, 1, 0x60),
            r(0x297C4, TEMP),
            w(0x297CC, PACKET + 8, 2, 0),
            r(0x297D0, TEMP),
            w(0x297D8, PACKET + 0x0A, 2, 0),
            r(0x297DC, TEMP),
            w(0x297E4, PACKET + 0x0C, 2, 0x200),
            r(0x297E8, TEMP),
            w(0x297F0, PACKET + 0x0E, 2, 0x100),
            r(0x297F4, TEMP),
            w(0x297FC, PACKET + 6, 1, 0),
            w(0x29800, PACKET + 5, 1, 0),
            w(0x29804, PACKET + 4, 1, 0),
            r(0x29808, TEMP),
            r(0x29810, OT),
            m(0x29814, PACKET, HIGH),
            m(0x29818, TABLE, LOW),
            w(0x29828, PACKET, 4, 0x0365_4321),
            m(0x2982C, TABLE, HIGH),
            r(0x29830, TEMP),
            w(0x29840, TABLE, 4, 0x1212_3456),
            r(0x29844, TEMP),
            r(0x2984C, INDEX),
            w(0x29988, TEMP, 4, PACKET + 0x10),
            w(0x2998C, CURSORS + 4, 4, PACKET + 0x10),
        ]
    );
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(_)))
    );
    assert_eq!(owner.get(PACKET + 4, 4), 0x6000_0000);
}

#[test]
fn partial_high_and_low_tag_words_do_not_require_discarded_bytes() {
    let mut baseline = owner(0, PACKET, TABLE);
    execute_29768(&mut baseline).unwrap();
    let fail_at = baseline
        .events
        .iter()
        .position(|event| *event == w(0x298FC, PACKET, 4, 0x0365_4321))
        .unwrap();

    let mut partial = TestOwner::default();
    partial.put(COUNTER, 4, 0);
    partial.put(INDEX, 4, 1);
    partial.put(CURSORS + 4, 4, PACKET);
    partial.put(OT, 4, TABLE);
    partial.put(TABLE, 3, 0x0065_4321);
    partial.fail_at = Some(fail_at);
    assert!(execute_29768(&mut partial).is_err());
    assert_eq!(partial.events, baseline.events[..=fail_at]);
    assert!(partial.events.contains(&m(0x298E8, PACKET, HIGH)));
    assert!(partial.events.contains(&m(0x298EC, TABLE, LOW)));
}

#[test]
fn ot_packet_alias_uses_post_write_rereads_in_both_branches() {
    for counter in [0, 256] {
        let mut owner = owner(counter, PACKET, PACKET);
        execute_29768(&mut owner).unwrap();
        if counter == 0 {
            let next = PACKET + 0x10;
            assert_eq!(owner.get(PACKET, 4), 0x0300_0000 | (next & LOW));
            assert_eq!(owner.get(next, 4), 0xAB00_0000 | (PACKET & LOW));
            assert_eq!(owner.get(TEMP, 4), next + 0x0C);
        } else {
            assert_eq!(owner.get(PACKET, 4), 0x0300_0000 | (PACKET & LOW));
            assert_eq!(owner.get(TEMP, 4), PACKET + 0x10);
        }
    }
}

#[test]
fn nested_failure_preserves_completed_prefix_without_second_link() {
    let mut baseline = owner(0, PACKET, TABLE);
    execute_29768(&mut baseline).unwrap();
    let fail_at = baseline
        .events
        .iter()
        .position(|event| *event == call())
        .unwrap();
    let expected_writes: Vec<Event> = baseline.events[..fail_at]
        .iter()
        .filter(|event| matches!(event, Event::Write(..)))
        .copied()
        .collect();

    let mut owner = owner(0, PACKET, TABLE);
    owner.fail_at = Some(fail_at);
    assert!(execute_29768(&mut owner).is_err());
    assert_eq!(owner.events, baseline.events[..=fail_at]);
    assert_eq!(owner.completed_writes, expected_writes);
    assert_eq!(owner.get(TEMP, 4), PACKET + 0x10);
    assert_eq!(owner.get(CURSORS + 4, 4), PACKET);
    assert!(!owner.events.iter().any(|event| matches!(
        event,
        Event::Write(0x29954 | 0x2996C | 0x29988 | 0x2998C, ..)
    )));
}

#[test]
fn post_call_cursor_ot_and_selector_are_reloaded() {
    let replacement = 0x0020_0000;
    let other_ot = 0x0008_3000;
    let mut owner = owner(0, PACKET, TABLE);
    owner.after_call = Some((replacement, other_ot, 2));
    owner.put(CURSORS + 8, 4, 0xDEAD_BEEF);
    owner.put(replacement + 3, 1, 0xCD);
    owner.put(other_ot, 4, 0x4411_2233);
    execute_29768(&mut owner).unwrap();

    let tail = [
        r(0x29934, TEMP),
        r(0x2993C, OT),
        m(0x29940, replacement, HIGH),
        m(0x29944, other_ot, LOW),
        w(0x29954, replacement, 4, 0xCD11_2233),
        m(0x29958, other_ot, HIGH),
        r(0x2995C, TEMP),
        w(0x2996C, other_ot, 4, 0x4420_0000),
        r(0x29970, TEMP),
        r(0x29978, INDEX),
        w(0x29988, TEMP, 4, replacement + 0x0C),
        w(0x2998C, CURSORS + 8, 4, replacement + 0x0C),
    ];
    assert_eq!(&owner.events[owner.events.len() - tail.len()..], tail);
    assert_eq!(owner.get(TEMP, 4), replacement + 0x0C);
    assert_eq!(owner.get(CURSORS + 8, 4), replacement + 0x0C);
}

#[test]
fn every_failed_operation_preserves_exact_completed_write_prefix() {
    let template = owner(0, PACKET, TABLE);
    let mut baseline = template.clone();
    execute_29768(&mut baseline).unwrap();
    for fail_at in 0..baseline.events.len() {
        let mut owner = template.clone();
        owner.fail_at = Some(fail_at);
        assert!(execute_29768(&mut owner).is_err(), "operation {fail_at}");
        assert_eq!(
            owner.events,
            baseline.events[..=fail_at],
            "operation {fail_at}"
        );
        let completed: Vec<Event> = baseline.events[..fail_at]
            .iter()
            .filter(|event| matches!(event, Event::Write(..)))
            .copied()
            .collect();
        assert_eq!(owner.completed_writes, completed, "operation {fail_at}");
    }
}
