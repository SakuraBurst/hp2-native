#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::startup_font_cache_init;

pub use hp2_potter_actors::ActorError;
use startup_font_cache_init::{Owner, execute};

const FONT: u32 = 0x0007_DB6C;
const GLYPHS: u32 = 0x0007_DB70;
const SLOTS: u32 = 0x0007_DB7C;
const DIRTY: u32 = 0x0007_DCE0;
const SLOT_BASE: u32 = 0x0001_0000;
const FONT_BASE: u32 = 0x0002_0000;
const GLYPH_BASE: u32 = 0x0003_0000;
const TEXTURE_BASE: u32 = 0x0004_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Clone, Default)]
struct Memory {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    completed_writes: Vec<Event>,
    fail_write: Option<usize>,
    write_attempts: usize,
    after_write: BTreeMap<usize, Vec<(u32, u8, u32)>>,
}

impl Memory {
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

impl Owner for Memory {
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
        let attempt = self.write_attempts;
        self.write_attempts += 1;
        self.events.push(w(pc, address, width, value));
        if self.fail_write == Some(attempt) {
            return Err(ActorError::Range(format!(
                "injected write {attempt} at {pc:X}/{address:X}"
            )));
        }
        self.put(address, width, value);
        self.completed_writes.push(w(pc, address, width, value));
        if let Some(actions) = self.after_write.get(&attempt).cloned() {
            for (address, width, value) in actions {
                self.put(address, width, value);
            }
        }
        Ok(())
    }
}

fn fixture(height: u8, count: u16) -> Memory {
    let mut memory = Memory::default();
    memory.put(SLOTS, 4, SLOT_BASE);
    memory.put(FONT, 4, FONT_BASE);
    memory.put(GLYPHS, 4, GLYPH_BASE);
    memory.put(FONT_BASE, 1, u32::from(height));
    memory.put(FONT_BASE + 4, 2, u32::from(count));
    memory.put(DIRTY, 1, 0x5A);
    for slot in 0..96_u32 {
        for offset in 0..8_u32 {
            memory.put(SLOT_BASE + slot * 8 + offset, 1, 0xCC);
        }
        memory.put(SLOT_BASE + slot * 8 + 3, 1, 0xA5);
    }
    for glyph in 0..u32::from(count).max(1) {
        for offset in 0..8_u32 {
            memory.put(GLYPH_BASE + glyph * 8 + offset, 1, 0x6D);
        }
    }
    for offset in 0..0x100_u32 {
        memory.put(TEXTURE_BASE + offset, 1, 0x39);
    }
    memory
}

fn expected_events(height: u8, count: u16) -> Vec<Event> {
    let mut expected = Vec::new();
    for slot in 0..96_u32 {
        expected.push(r(0x5B080, SLOTS, 4));
        expected.push(w(0x5B08C, SLOT_BASE + slot * 8 + 2, 1, 0));
    }
    let mut slot = 0_u32;
    for row in 0..12_u32 {
        for column in 0..8_u32 {
            let address = SLOT_BASE + slot * 8;
            expected.push(r(0x5B0B4, SLOTS, 4));
            expected.push(r(0x5B0BC, FONT, 4));
            expected.push(w(0x5B0C4, address + 4, 2, column * 0x18));
            expected.push(r(0x5B0C8, FONT_BASE, 1));
            expected.push(w(0x5B0E0, address, 2, 0));
            expected.push(w(0x5B0E4, address + 2, 1, 0));
            expected.push(w(0x5B0F4, address + 6, 2, row * u32::from(height)));
            slot += 1;
        }
    }
    expected.push(r(0x5B10C, FONT, 4));
    expected.push(r(0x5B114, FONT_BASE + 4, 2));
    for glyph in 0..u32::from(count) {
        expected.push(r(0x5B12C, GLYPHS, 4));
        expected.push(w(0x5B138, GLYPH_BASE + glyph * 8 + 2, 1, 0xFF));
        expected.push(r(0x5B140, FONT, 4));
        expected.push(r(0x5B148, FONT_BASE + 4, 2));
    }
    expected
}

#[test]
fn exact_order_width_geometry_and_poison_preservation() {
    let mut memory = fixture(16, 3);
    execute(&mut memory).unwrap();
    assert_eq!(memory.events, expected_events(16, 3));
    assert_eq!(memory.events.len(), 878);
    assert_eq!(memory.completed_writes.len(), 483);

    for slot in 0..96_u32 {
        let address = SLOT_BASE + slot * 8;
        let row = slot / 8;
        let column = slot % 8;
        assert_eq!(memory.get(address, 2), 0);
        assert_eq!(memory.get(address + 2, 1), 0);
        assert_eq!(memory.get(address + 3, 1), 0xA5);
        assert_eq!(memory.get(address + 4, 2), column * 0x18);
        assert_eq!(memory.get(address + 6, 2), row * 16);
    }
    for glyph in 0..3_u32 {
        assert_eq!(memory.get(GLYPH_BASE + glyph * 8 + 2, 1), 0xFF);
        assert_eq!(memory.get(GLYPH_BASE + glyph * 8 + 3, 1), 0x6D);
    }
    for offset in 0..0x100_u32 {
        assert_eq!(memory.get(TEXTURE_BASE + offset, 1), 0x39);
    }
    assert_eq!(memory.get(DIRTY, 1), 0x5A);
}

#[test]
fn zero_glyph_count_stops_before_glyph_loop() {
    let mut memory = fixture(7, 0);
    execute(&mut memory).unwrap();
    assert_eq!(memory.events, expected_events(7, 0));
    assert_eq!(memory.events.len(), 866);
    assert_eq!(memory.completed_writes.len(), 480);
    assert!(memory.events.iter().all(|event| match event {
        Event::Read(pc, _, _) => ![0x5B12C, 0x5B140, 0x5B148].contains(pc),
        Event::Write(pc, _, _, _) => *pc != 0x5B138,
    }));
}

#[test]
fn glyph_store_alias_changes_the_next_live_glyph_base() {
    let mut memory = fixture(16, 3);
    memory.put(GLYPHS, 4, GLYPHS - 2);
    execute(&mut memory).unwrap();
    let glyph_writes: Vec<u32> = memory
        .completed_writes
        .iter()
        .filter_map(|event| match event {
            Event::Write(0x5B138, address, 1, 0xFF) => Some(*address),
            _ => None,
        })
        .collect();
    assert_eq!(glyph_writes, [GLYPHS, GLYPHS + 0x99, GLYPHS + 0xA1]);
    assert_eq!(memory.get(GLYPHS, 4), GLYPHS + 0x8F);
}

#[test]
fn glyph_store_alias_changes_the_live_count() {
    let mut memory = fixture(16, 2);
    memory.put(GLYPHS, 4, FONT_BASE + 2);
    execute(&mut memory).unwrap();
    let glyph_writes = memory
        .completed_writes
        .iter()
        .filter(|event| matches!(event, Event::Write(0x5B138, _, _, _)))
        .count();
    assert_eq!(glyph_writes, 255);
    assert_eq!(memory.get(FONT_BASE + 4, 2), 255);
}

#[test]
fn height_is_reloaded_for_every_slot() {
    let mut memory = fixture(16, 0);
    memory.after_write.insert(127, vec![(FONT_BASE, 1, 32)]);
    execute(&mut memory).unwrap();
    assert_eq!(memory.get(SLOT_BASE + 7 * 8 + 6, 2), 0);
    assert_eq!(memory.get(SLOT_BASE + 8 * 8 + 6, 2), 32);
    assert_eq!(memory.get(SLOT_BASE + 16 * 8 + 6, 2), 64);
}

#[test]
fn every_failed_store_preserves_exact_completed_prefix() {
    let template = fixture(16, 3);
    let mut baseline = template.clone();
    execute(&mut baseline).unwrap();
    let write_events: Vec<usize> = baseline
        .events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| matches!(event, Event::Write(..)).then_some(index))
        .collect();
    assert_eq!(write_events.len(), baseline.completed_writes.len());

    for (failure, event_index) in write_events.into_iter().enumerate() {
        let mut memory = template.clone();
        memory.fail_write = Some(failure);
        assert!(execute(&mut memory).is_err(), "write {failure}");
        assert_eq!(
            memory.events,
            baseline.events[..=event_index],
            "write {failure}"
        );
        assert_eq!(
            memory.completed_writes,
            baseline.completed_writes[..failure],
            "write {failure}"
        );
    }
}

#[test]
fn raw_words_cover_loop_delay_slots_and_prefix_boundary() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x5B064, 0x0C0195EF),
        (0x5B074, 0xA7A20036),
        (0x5B080, 0x8C63DB7C),
        (0x5B08C, 0xA0400002),
        (0x5B094, 0x1440FFF9),
        (0x5B098, 0x000510C0),
        (0x5B0B4, 0x8C42DB7C),
        (0x5B0BC, 0x8C84DB6C),
        (0x5B0C4, 0xA4660004),
        (0x5B0C8, 0x90820000),
        (0x5B0D0, 0x01020018),
        (0x5B0E0, 0xA4600000),
        (0x5B0E4, 0xA0600002),
        (0x5B0F0, 0x1440FFEE),
        (0x5B0F4, 0xA4690006),
        (0x5B100, 0x1440FFE8),
        (0x5B10C, 0x8C42DB6C),
        (0x5B114, 0x94420004),
        (0x5B11C, 0x1040000F),
        (0x5B120, 0x00002821),
        (0x5B12C, 0x8C63DB70),
        (0x5B138, 0xA0440002),
        (0x5B140, 0x8C42DB6C),
        (0x5B148, 0x94420004),
        (0x5B150, 0x00A2102A),
        (0x5B154, 0x1440FFF4),
        (0x5B158, 0x00000000),
    ] {
        let offset = (pc - 0xF800) as usize;
        let actual = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected, "PC {pc:X}");
    }
}
