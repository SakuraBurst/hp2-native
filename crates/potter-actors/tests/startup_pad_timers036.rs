#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_pad_timers;

use startup_pad_timers::{Outcome, Owner, execute};

const POINTER: u32 = 0x0007_59BC;
const SIO: u32 = 0x1F80_1040;
const CONTROL: u32 = SIO + 0x0A;
const FIRST_MODE: u32 = 0x0007_5994;
const SECOND_MODE: u32 = 0x0007_5998;
const DELAY: u32 = 0x0007_59B4;
const FIRST_COUNTER: u32 = 0x0008_B9E8;
const SECOND_COUNTER: u32 = 0x0008_B9EC;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
}

#[derive(Default)]
struct Memory {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    fail_reads: BTreeSet<(u32, u32, u8)>,
    fail_writes: BTreeSet<(u32, u32, u8)>,
    write_hooks: Vec<(u32, u32, u32)>,
}

impl Memory {
    fn new(control: u16) -> Self {
        let mut memory = Self::default();
        memory.put32(POINTER, SIO);
        memory.put16(CONTROL, control);
        memory
    }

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

    fn get16(&self, address: u32) -> u16 {
        u16::from_le_bytes([self.bytes[&address], self.bytes[&(address + 1)]])
    }

    fn get32(&self, address: u32) -> u32 {
        let mut bytes = [0; 4];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = self.bytes[&(address + index as u32)];
        }
        u32::from_le_bytes(bytes)
    }

    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.events.push(Event::Read(pc, address, width));
        if self.fail_reads.contains(&(pc, address, width)) {
            return Err(ActorError::Range(format!("injected read {pc:05X}")));
        }
        let mut value = 0;
        for index in 0..u32::from(width) {
            let byte = self
                .bytes
                .get(&address.wrapping_add(index))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!("unknown byte {:08X}", address + index))
                })?;
            value |= u32::from(byte) << (index * 8);
        }
        Ok(value)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.events.push(Event::Write(pc, address, width, value));
        if self.fail_writes.contains(&(pc, address, width)) {
            return Err(ActorError::Range(format!("injected write {pc:05X}")));
        }
        for index in 0..u32::from(width) {
            self.put(address.wrapping_add(index), (value >> (index * 8)) as u8);
        }
        for (hook_pc, hook_address, hook_value) in self.write_hooks.clone() {
            if hook_pc == pc {
                self.put32(hook_address, hook_value);
            }
        }
        Ok(())
    }
}

impl Owner for Memory {
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|value| value as u16)
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }

    fn write16(&mut self, pc: u32, address: u32, value: u16) -> Result<(), ActorError> {
        self.write(pc, address, 2, u32::from(value))
    }

    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
        self.write(pc, address, 4, value)
    }
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn read(pc: u32, address: u32, width: u8) -> Event {
    Event::Read(pc, address, width)
}

fn write(pc: u32, address: u32, width: u8, value: u32) -> Event {
    Event::Write(pc, address, width, value)
}

#[test]
fn immutable_raw_prefix_pointer_and_unported_tail_match_us_gam() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    let words = [
        0x3C03_0007,
        0x8C63_59BC,
        0x27BD_FFE8,
        0xAFBF_0010,
        0x9462_000A,
        0x0000_0000,
        0x3042_0002,
        0x1040_0003,
        0x0000_0000,
        0x0801_A432,
        0xA460_000A,
        0x3C03_0007,
        0x8C63_5994,
        0x2402_0001,
        0x3C01_0007,
        0x1060_0009,
        0xAC22_59B4,
        0x3C04_0009,
        0x2484_B9E8,
        0x8C83_0000,
        0x0000_0000,
        0x2862_0096,
        0x1040_0002,
        0x2462_0001,
        0xAC82_0000,
        0x3C02_0007,
        0x8C42_5998,
        0x0000_0000,
        0x1440_0009,
        0x0000_0000,
        0x3C04_0009,
        0x2484_B9EC,
        0x8C83_0000,
        0x0000_0000,
        0x2862_0096,
        0x1040_0002,
        0x2462_0001,
        0xAC82_0000,
    ];
    for (index, expected) in words.into_iter().enumerate() {
        let pc = 0x68F48 + 4 * index as u32;
        assert_eq!(raw_word(&bytes, pc), expected, "PC {pc:05X}");
    }
    assert_eq!(raw_word(&bytes, POINTER), SIO);
    assert_eq!(raw_word(&bytes, 0x68FE0), 0x3C02_0007);
}

#[test]
fn early_control_reset_uses_actual_pointer_and_reads_no_timer_fields() {
    let mut memory = Memory::new(0xA102);
    assert_eq!(execute(&mut memory).unwrap(), Outcome::EarlyControlReset);
    assert_eq!(
        memory.events,
        [
            read(0x68F4C, POINTER, 4),
            read(0x68F58, CONTROL, 2),
            write(0x68F70, CONTROL, 2, 0),
        ]
    );
    assert_eq!(memory.get16(CONTROL), 0);
    assert!(!memory.bytes.contains_key(&FIRST_MODE));

    let mut alternate = Memory::default();
    alternate.put32(POINTER, 0x1F80_1100);
    alternate.put16(0x1F80_110A, 2);
    assert_eq!(execute(&mut alternate).unwrap(), Outcome::EarlyControlReset);
    assert_eq!(alternate.events[1], read(0x68F58, 0x1F80_110A, 2));
    assert_eq!(alternate.events[2], write(0x68F70, 0x1F80_110A, 2, 0));
}

#[test]
fn delay_slot_store_runs_when_first_mode_is_disabled_and_counters_stay_gated() {
    let mut memory = Memory::new(0);
    memory.put32(FIRST_MODE, 0);
    memory.put32(SECOND_MODE, 1);
    assert_eq!(execute(&mut memory).unwrap(), Outcome::TimersComplete);
    assert_eq!(
        memory.events,
        [
            read(0x68F4C, POINTER, 4),
            read(0x68F58, CONTROL, 2),
            read(0x68F78, FIRST_MODE, 4),
            write(0x68F88, DELAY, 4, 1),
            read(0x68FB0, SECOND_MODE, 4),
        ]
    );
    assert_eq!(memory.get32(DELAY), 1);
    assert!(!memory.bytes.contains_key(&FIRST_COUNTER));
    assert!(!memory.bytes.contains_key(&SECOND_COUNTER));
}

#[test]
fn signed_negative_wrapping_and_cap_150_apply_to_both_counters() {
    for (old, expected) in [
        (0xFFFF_FFFF, Some(0)),
        (0x8000_0000, Some(0x8000_0001)),
        (149, Some(150)),
        (150, None),
        (151, None),
        (0x7FFF_FFFF, None),
    ] {
        let mut first = Memory::new(0);
        first.put32(FIRST_MODE, 1);
        first.put32(FIRST_COUNTER, old);
        first.put32(SECOND_MODE, 1);
        execute(&mut first).unwrap();
        assert_eq!(first.get32(FIRST_COUNTER), expected.unwrap_or(old));
        assert_eq!(
            first
                .events
                .iter()
                .filter(|event| matches!(event, Event::Write(0x68FA8, ..)))
                .count(),
            usize::from(expected.is_some())
        );

        let mut second = Memory::new(0);
        second.put32(FIRST_MODE, 0);
        second.put32(SECOND_MODE, 0);
        second.put32(SECOND_COUNTER, old);
        execute(&mut second).unwrap();
        assert_eq!(second.get32(SECOND_COUNTER), expected.unwrap_or(old));
        assert_eq!(
            second
                .events
                .iter()
                .filter(|event| matches!(event, Event::Write(0x68FDC, ..)))
                .count(),
            usize::from(expected.is_some())
        );
    }
}

#[test]
fn second_mode_is_live_after_delay_and_first_counter_aliases() {
    for hook_pc in [0x68F88, 0x68FA8] {
        let mut memory = Memory::new(0);
        memory.put32(FIRST_MODE, 1);
        memory.put32(FIRST_COUNTER, 4);
        memory.put32(SECOND_MODE, 0);
        memory.write_hooks.push((hook_pc, SECOND_MODE, 1));
        assert_eq!(execute(&mut memory).unwrap(), Outcome::TimersComplete);
        assert!(!memory.bytes.contains_key(&SECOND_COUNTER));
        assert!(memory.events.contains(&read(0x68FB0, SECOND_MODE, 4)));
        assert!(!memory.events.contains(&read(0x68FC8, SECOND_COUNTER, 4)));
    }
}

#[test]
fn every_ordinary_failure_preserves_exact_access_prefix() {
    let expected = [
        read(0x68F4C, POINTER, 4),
        read(0x68F58, CONTROL, 2),
        read(0x68F78, FIRST_MODE, 4),
        write(0x68F88, DELAY, 4, 1),
        read(0x68F94, FIRST_COUNTER, 4),
        write(0x68FA8, FIRST_COUNTER, 4, 2),
        read(0x68FB0, SECOND_MODE, 4),
        read(0x68FC8, SECOND_COUNTER, 4),
        write(0x68FDC, SECOND_COUNTER, 4, 2),
    ];
    for (index, event) in expected.iter().copied().enumerate() {
        let mut memory = Memory::new(0);
        memory.put32(FIRST_MODE, 1);
        memory.put32(FIRST_COUNTER, 1);
        memory.put32(SECOND_MODE, 0);
        memory.put32(SECOND_COUNTER, 1);
        match event {
            Event::Read(pc, address, width) => {
                memory.fail_reads.insert((pc, address, width));
            }
            Event::Write(pc, address, width, _) => {
                memory.fail_writes.insert((pc, address, width));
            }
        }
        assert!(execute(&mut memory).is_err(), "event {index} must fail");
        assert_eq!(memory.events, expected[..=index], "event {index}");
        if index == 5 {
            assert_eq!(memory.get32(FIRST_COUNTER), 1);
            assert_eq!(memory.get32(DELAY), 1);
        }
        if index == 8 {
            assert_eq!(memory.get32(SECOND_COUNTER), 1);
            assert_eq!(memory.get32(FIRST_COUNTER), 2);
        }
    }
}

#[test]
fn early_and_strict_missing_inputs_never_gain_defaults_or_later_writes() {
    let mut missing_pointer = Memory::default();
    assert!(execute(&mut missing_pointer).is_err());
    assert_eq!(missing_pointer.events, [read(0x68F4C, POINTER, 4)]);

    let mut missing_control = Memory::default();
    missing_control.put32(POINTER, SIO);
    assert!(execute(&mut missing_control).is_err());
    assert_eq!(
        missing_control.events,
        [read(0x68F4C, POINTER, 4), read(0x68F58, CONTROL, 2)]
    );

    let mut failed_clear = Memory::new(2);
    failed_clear.fail_writes.insert((0x68F70, CONTROL, 2));
    assert!(execute(&mut failed_clear).is_err());
    assert_eq!(failed_clear.events.len(), 3);
    assert_eq!(failed_clear.get16(CONTROL), 2);

    let mut missing_second = Memory::new(0);
    missing_second.put32(FIRST_MODE, 0);
    missing_second.put32(SECOND_MODE, 0);
    assert!(execute(&mut missing_second).is_err());
    assert_eq!(missing_second.get32(DELAY), 1);
    assert!(!missing_second.bytes.contains_key(&FIRST_COUNTER));
}
