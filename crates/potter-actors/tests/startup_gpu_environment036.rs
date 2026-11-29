#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;

#[allow(dead_code)]
use hp2_potter_actors::startup_gpu_environment as port;

use port::{
    Call, Owner as EnvironmentOwner, execute_5f1e4, execute_5f164, execute_60dfc, execute_62bcc,
};

const ENVIRONMENT: u32 = 0x90000;
const RECTANGLE: u32 = 0x91000;
const WIDTH: u32 = 0x74A84;
const HEIGHT: u32 = 0x74A86;
const VIDEO: u32 = 0x75614;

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

#[derive(Clone, Default)]
struct Memory {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    completed_writes: Vec<Event>,
    fail_at: Option<usize>,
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

impl EnvironmentOwner for Memory {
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
        match call {}
    }
}

fn fixture() -> Memory {
    let mut memory = Memory::default();
    for (offset, value) in [16, 32, 64, 48].into_iter().enumerate() {
        memory.put(RECTANGLE + offset as u32 * 2, 2, value);
    }
    memory.put(WIDTH, 2, 640);
    memory.put(HEIGHT, 2, 240);
    memory.put(VIDEO, 4, 0);
    memory
}

fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn draw(memory: &mut Memory) -> Result<u32, ActorError> {
    execute_5f164(memory, ENVIRONMENT, RECTANGLE)
}

fn display(memory: &mut Memory) -> Result<u32, ActorError> {
    execute_5f1e4(memory, ENVIRONMENT, RECTANGLE)
}

fn draw_init(memory: &mut Memory) -> Result<u32, ActorError> {
    execute_60dfc(
        memory,
        [ENVIRONMENT, 0x1234_5678, 0xFFFF_0002, 0x8000_0001, 0x120],
    )
}

fn display_init(memory: &mut Memory) -> Result<u32, ActorError> {
    execute_62bcc(
        memory,
        [
            ENVIRONMENT,
            0x1234_5678,
            0xFFFF_0002,
            0x8000_0001,
            0xABCD_0003,
        ],
    )
}

fn assert_every_failure_preserves_prefix(
    template: Memory,
    execute: fn(&mut Memory) -> Result<u32, ActorError>,
) {
    let mut baseline_memory = template.clone();
    execute(&mut baseline_memory).unwrap();
    let baseline = baseline_memory.events;
    assert!(!baseline.is_empty());
    for fail_at in 0..baseline.len() {
        let mut memory = template.clone();
        memory.fail_at = Some(fail_at);
        assert!(execute(&mut memory).is_err(), "operation {fail_at}");
        assert_eq!(memory.events, baseline[..=fail_at], "operation {fail_at}");
        let completed: Vec<Event> = baseline[..fail_at]
            .iter()
            .filter(|event| matches!(event, Event::Write(..)))
            .copied()
            .collect();
        assert_eq!(memory.completed_writes, completed, "operation {fail_at}");
    }
}

#[test]
fn raw_instruction_words_cover_boundaries_widths_branches_and_delay_slots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = source();
    for (pc, expected) in [
        (0x5F164, 0x27BDFFE0),
        (0x5F180, 0xA2220003),
        (0x5F184, 0x86040000),
        (0x5F188, 0x86050002),
        (0x5F18C, 0x0C017DAB),
        (0x5F194, 0xAE220004),
        (0x5F198, 0x96040000),
        (0x5F19C, 0x96020004),
        (0x5F1A0, 0x96050002),
        (0x5F1B0, 0x96020006),
        (0x5F1C4, 0x0C017DD1),
        (0x5F1C8, 0x00052C03),
        (0x5F1CC, 0xAE220008),
        (0x5F1DC, 0x03E00008),
        (0x5F1E0, 0x27BD0020),
        (0x5F1F8, 0xA2020003),
        (0x5F1FC, 0x84A40000),
        (0x5F200, 0x84A50002),
        (0x5F204, 0x0C017DF7),
        (0x5F20C, 0xAE020004),
        (0x5F210, 0xAE000008),
        (0x5F6C0, 0x84424A84),
        (0x5F6D4, 0x94C64A84),
        (0x5F6E0, 0x00801021),
        (0x5F6FC, 0x84424A86),
        (0x5F710, 0x94C64A86),
        (0x5F718, 0x30A303FF),
        (0x5F740, 0x00621025),
        (0x5F758, 0x84424A84),
        (0x5F76C, 0x94C64A84),
        (0x5F794, 0x84424A86),
        (0x5F7A8, 0x94C64A86),
        (0x5F7DC, 0x30A507FF),
        (0x5F7F4, 0x00A21025),
        (0x60DFC, 0x27BDFFD8),
        (0x60E04, 0x8FB20038),
        (0x60E28, 0x0C019E82),
        (0x60E2C, 0x00E08021),
        (0x60E34, 0xA6330000),
        (0x60E60, 0x10400003),
        (0x60E64, 0xA6320006),
        (0x60E6C, 0x2A420121),
        (0x60E70, 0x2A420101),
        (0x60E74, 0xA2220017),
        (0x60E78, 0x02201021),
        (0x60E88, 0xA4430014),
        (0x60EA8, 0x03E00008),
        (0x60EAC, 0x27BD0028),
        (0x62BCC, 0x8FA30010),
        (0x62BD0, 0x00801021),
        (0x62BF0, 0xA0400011),
        (0x62BF4, 0xA0400010),
        (0x62BF8, 0xA0400013),
        (0x62BFC, 0xA0400012),
        (0x62C00, 0x03E00008),
        (0x62C04, 0xA4430006),
        (0x67A0C, 0x8C425614),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw word {pc:05X}");
    }
}

#[test]
fn draw_environment_matches_exact_read_store_sequence() {
    let mut memory = fixture();
    assert_eq!(draw(&mut memory).unwrap(), 0xE401_3C4F);
    assert_eq!(
        memory.events,
        vec![
            w(0x5F180, ENVIRONMENT + 3, 1, 2),
            r(0x5F184, RECTANGLE, 2),
            r(0x5F188, RECTANGLE + 2, 2),
            r(0x5F6C0, WIDTH, 2),
            r(0x5F6D4, WIDTH, 2),
            r(0x5F6FC, HEIGHT, 2),
            r(0x5F710, HEIGHT, 2),
            w(0x5F194, ENVIRONMENT + 4, 4, 0xE300_8010),
            r(0x5F198, RECTANGLE, 2),
            r(0x5F19C, RECTANGLE + 4, 2),
            r(0x5F1A0, RECTANGLE + 2, 2),
            r(0x5F1B0, RECTANGLE + 6, 2),
            r(0x5F758, WIDTH, 2),
            r(0x5F76C, WIDTH, 2),
            r(0x5F794, HEIGHT, 2),
            r(0x5F7A8, HEIGHT, 2),
            w(0x5F1CC, ENVIRONMENT + 8, 4, 0xE401_3C4F),
        ]
    );
    assert_eq!(memory.get(ENVIRONMENT + 4, 4), 0xE300_8010);
    assert_eq!(memory.get(ENVIRONMENT + 8, 4), 0xE401_3C4F);
}

#[test]
fn draw_negative_coordinates_skip_only_their_dimension_reads() {
    let mut memory = fixture();
    memory.put(RECTANGLE, 2, 0xFFFF);
    memory.put(RECTANGLE + 2, 2, 0x8000);
    memory.put(RECTANGLE + 4, 2, 32);
    memory.put(RECTANGLE + 6, 2, 16);
    assert_eq!(draw(&mut memory).unwrap(), 0xE400_001E);
    assert_eq!(memory.get(ENVIRONMENT + 4, 4), 0xE300_0000);
    let dimension_reads: Vec<_> = memory
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Read(pc, WIDTH | HEIGHT, 2) => Some(*pc),
            _ => None,
        })
        .collect();
    assert_eq!(dimension_reads, [0x5F758, 0x5F76C]);
}

#[test]
fn draw_clamps_to_unsigned_dimension_minus_one_with_wrapping() {
    let mut memory = fixture();
    memory.put(RECTANGLE, 2, 1000);
    memory.put(RECTANGLE + 2, 2, 500);
    memory.put(RECTANGLE + 4, 2, 1);
    memory.put(RECTANGLE + 6, 2, 1);
    draw(&mut memory).unwrap();
    assert_eq!(memory.get(ENVIRONMENT + 4, 4), 0xE303_BE7F);
    assert_eq!(memory.get(ENVIRONMENT + 8, 4), 0xE403_BE7F);

    let mut memory = fixture();
    memory.put(RECTANGLE, 2, 0);
    memory.put(RECTANGLE + 2, 2, 0);
    memory.put(RECTANGLE + 4, 2, 1);
    memory.put(RECTANGLE + 6, 2, 1);
    memory.put(WIDTH, 2, 0);
    memory.put(HEIGHT, 2, 0xFFFF);
    draw(&mut memory).unwrap();
    assert_eq!(memory.get(ENVIRONMENT + 4, 4), 0xE30F_FBFF);
}

#[test]
fn draw_lower_right_sum_is_truncated_to_a_signed_halfword() {
    let mut memory = fixture();
    memory.put(RECTANGLE, 2, 0x7FFF);
    memory.put(RECTANGLE + 2, 2, 0);
    memory.put(RECTANGLE + 4, 2, 2);
    memory.put(RECTANGLE + 6, 2, 1);
    draw(&mut memory).unwrap();
    assert_eq!(memory.get(ENVIRONMENT + 8, 4) & 0x3FF, 0);
}

#[test]
fn display_environment_masks_signed_origins_to_eleven_bits() {
    let mut memory = fixture();
    memory.put(RECTANGLE, 2, 0xFFFF);
    memory.put(RECTANGLE + 2, 2, 0xFFFE);
    assert_eq!(display(&mut memory).unwrap(), 0xE53F_F7FF);
    assert_eq!(
        memory.events,
        [
            w(0x5F1F8, ENVIRONMENT + 3, 1, 2),
            r(0x5F1FC, RECTANGLE, 2),
            r(0x5F200, RECTANGLE + 2, 2),
            w(0x5F20C, ENVIRONMENT + 4, 4, 0xE53F_F7FF),
            w(0x5F210, ENVIRONMENT + 8, 4, 0),
        ]
    );
    assert_eq!(memory.get(ENVIRONMENT + 4, 4), 0xE53F_F7FF);
    assert_eq!(memory.get(ENVIRONMENT + 8, 4), 0);
}

#[test]
fn draw_initializer_matches_all_seventeen_stores_in_source_order() {
    let mut memory = fixture();
    assert_eq!(draw_init(&mut memory).unwrap(), ENVIRONMENT);
    assert_eq!(
        memory.events,
        vec![
            r(0x67A0C, VIDEO, 4),
            w(0x60E34, ENVIRONMENT, 2, 0x1234_5678),
            w(0x60E38, ENVIRONMENT + 2, 2, 0xFFFF_0002),
            w(0x60E3C, ENVIRONMENT + 4, 2, 0x8000_0001),
            w(0x60E40, ENVIRONMENT + 0x0C, 2, 0),
            w(0x60E44, ENVIRONMENT + 0x0E, 2, 0),
            w(0x60E48, ENVIRONMENT + 0x10, 2, 0),
            w(0x60E4C, ENVIRONMENT + 0x12, 2, 0),
            w(0x60E50, ENVIRONMENT + 0x19, 1, 0),
            w(0x60E54, ENVIRONMENT + 0x1A, 1, 0),
            w(0x60E58, ENVIRONMENT + 0x1B, 1, 0),
            w(0x60E5C, ENVIRONMENT + 0x16, 1, 1),
            w(0x60E64, ENVIRONMENT + 6, 2, 0x120),
            w(0x60E74, ENVIRONMENT + 0x17, 1, 0),
            w(0x60E80, ENVIRONMENT + 8, 2, 0x1234_5678),
            w(0x60E84, ENVIRONMENT + 0x0A, 2, 0xFFFF_0002),
            w(0x60E88, ENVIRONMENT + 0x14, 2, 10),
            w(0x60E8C, ENVIRONMENT + 0x18, 1, 0),
        ]
    );
    assert_eq!(memory.get(ENVIRONMENT, 2), 0x5678);
    assert_eq!(memory.get(ENVIRONMENT + 2, 2), 2);
    assert_eq!(memory.get(ENVIRONMENT + 4, 2), 1);
    assert_eq!(memory.get(ENVIRONMENT + 6, 2), 0x120);
    assert_eq!(memory.get(ENVIRONMENT + 8, 2), 0x5678);
    assert_eq!(memory.get(ENVIRONMENT + 0x0A, 2), 2);
}

#[test]
fn draw_initializer_height_flag_uses_signed_full_word_and_video_branch() {
    for (video, height, expected) in [
        (0, 256, 1),
        (0, 257, 0),
        (1, 288, 1),
        (1, 289, 0),
        (2, 288, 1),
        (0, 0xFFFF_FFFF, 1),
        (0, 0x0001_0001, 0),
    ] {
        let mut memory = fixture();
        memory.put(VIDEO, 4, video);
        execute_60dfc(&mut memory, [ENVIRONMENT, 0, 0, 512, height]).unwrap();
        assert_eq!(
            memory.get(ENVIRONMENT + 0x17, 1),
            expected,
            "video {video}, height {height:08X}"
        );
        assert_eq!(memory.get(ENVIRONMENT + 6, 2), height & 0xFFFF);
    }
}

#[test]
fn display_initializer_has_twelve_truncating_stores_and_no_owner_reads() {
    let mut memory = fixture();
    assert_eq!(display_init(&mut memory).unwrap(), ENVIRONMENT);
    assert_eq!(
        memory.events,
        vec![
            w(0x62BD4, ENVIRONMENT, 2, 0x1234_5678),
            w(0x62BD8, ENVIRONMENT + 2, 2, 0xFFFF_0002),
            w(0x62BDC, ENVIRONMENT + 4, 2, 0x8000_0001),
            w(0x62BE0, ENVIRONMENT + 8, 2, 0),
            w(0x62BE4, ENVIRONMENT + 0x0A, 2, 0),
            w(0x62BE8, ENVIRONMENT + 0x0C, 2, 0),
            w(0x62BEC, ENVIRONMENT + 0x0E, 2, 0),
            w(0x62BF0, ENVIRONMENT + 0x11, 1, 0),
            w(0x62BF4, ENVIRONMENT + 0x10, 1, 0),
            w(0x62BF8, ENVIRONMENT + 0x13, 1, 0),
            w(0x62BFC, ENVIRONMENT + 0x12, 1, 0),
            w(0x62C04, ENVIRONMENT + 6, 2, 0xABCD_0003),
        ]
    );
    assert_eq!(memory.get(ENVIRONMENT, 2), 0x5678);
    assert_eq!(memory.get(ENVIRONMENT + 2, 2), 2);
    assert_eq!(memory.get(ENVIRONMENT + 4, 2), 1);
    assert_eq!(memory.get(ENVIRONMENT + 6, 2), 3);
    assert_eq!(memory.get(ENVIRONMENT + 8, 8), 0);
    assert_eq!(memory.get(ENVIRONMENT + 0x10, 4), 0);
}

#[test]
fn every_owner_failure_preserves_exact_completed_store_prefix() {
    assert_every_failure_preserves_prefix(fixture(), draw);
    assert_every_failure_preserves_prefix(fixture(), display);
    assert_every_failure_preserves_prefix(fixture(), draw_init);
    assert_every_failure_preserves_prefix(fixture(), display_init);
}
