#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::{ActorError, startup_gpu_environment};

use hp2_potter_actors::startup_gpu_draw_environment as port;

use port::{Call, Owner, execute_5eb78, execute_5f7f8, execute_5f41c, execute_5f68c};
use startup_gpu_environment::{Call as EnvironmentCall, Owner as EnvironmentOwner};

const DISPLAY: u32 = 0x90000;
const OUTPUT: u32 = 0x91000;
const DISPATCH: u32 = 0x74A78;
const TABLE: u32 = 0x74A38;
const WIDTH: u32 = 0x74A84;
const HEIGHT: u32 = 0x74A86;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Service(Call),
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
    service_result: u32,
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
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.events.push(r(pc, address, 4));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range("injected masked read".into()));
        }
        let mut value = 0u32;
        for i in 0..4 {
            if mask >> (i * 8) & 255 != 0 {
                value |= u32::from(
                    *self
                        .bytes
                        .get(&(address + i))
                        .ok_or_else(|| ActorError::Range("missing consumed byte".into()))?,
                ) << (i * 8);
            }
        }
        Ok(value & mask)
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

    fn call(&mut self, call: EnvironmentCall) -> Result<u32, ActorError> {
        match call {}
    }
}

impl Owner for Memory {
    fn service(&mut self, call: Call) -> Result<u32, ActorError> {
        self.events.push(Event::Service(call));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!(
                "injected service {:X}",
                call.pc()
            )));
        }
        Ok(self.service_result)
    }
}

fn fixture() -> Memory {
    let mut memory = Memory {
        service_result: 0xA5A5_5A5A,
        ..Memory::default()
    };
    for offset in 0..92 {
        memory.put(DISPLAY + offset, 1, 0);
    }
    memory.put(DISPLAY, 2, 16);
    memory.put(DISPLAY + 2, 2, 32);
    memory.put(DISPLAY + 4, 2, 64);
    memory.put(DISPLAY + 6, 2, 48);
    memory.put(DISPLAY + 8, 2, 3);
    memory.put(DISPLAY + 10, 2, 5);
    memory.put(DISPLAY + 12, 2, 8);
    memory.put(DISPLAY + 14, 2, 16);
    memory.put(DISPLAY + 16, 2, 32);
    memory.put(DISPLAY + 18, 2, 64);
    memory.put(DISPLAY + 20, 2, 0x123);
    memory.put(DISPLAY + 22, 1, 1);
    memory.put(DISPLAY + 23, 1, 1);
    memory.put(DISPLAY + 25, 1, 0x11);
    memory.put(DISPLAY + 26, 1, 0x22);
    memory.put(DISPLAY + 27, 1, 0x33);
    memory.put(WIDTH, 2, 640);
    memory.put(HEIGHT, 2, 240);
    memory.put(DISPATCH, 4, TABLE);
    memory.put(TABLE + 8, 4, 0x60154);
    memory.put(TABLE + 0x18, 4, 0x600B8);
    memory.put(0x74A7C, 4, 0x60D9C);
    memory.put(0x74A82, 1, 0);
    memory.put(OUTPUT, 4, 0xA112_3456);
    memory.put(DISPLAY + 0x1C, 4, 0xA112_3456);
    memory
}

fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn builder(memory: &mut Memory) -> Result<u32, ActorError> {
    execute_5f41c(memory, OUTPUT, DISPLAY)
}

fn wrapper(memory: &mut Memory) -> Result<u32, ActorError> {
    execute_5eb78(memory, DISPLAY)
}

fn window(memory: &mut Memory) -> Result<u32, ActorError> {
    execute_5f7f8(memory, DISPLAY + 12)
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

fn fill_suffix(memory: &Memory) -> &[Event] {
    let start = memory
        .events
        .iter()
        .position(|event| *event == r(0x5F4D0, DISPLAY, 2))
        .unwrap();
    &memory.events[start..]
}

#[test]
fn raw_anchors_cover_delay_slots_widths_targets_and_source_order() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = source();
    for (pc, expected) in [
        (0x5EB94, 0x9242_0000),
        (0x5EBB4, 0x8C42_4A7C),
        (0x5EBBC, 0x0040_F809),
        (0x5EBCC, 0x0C01_7D07),
        (0x5EBD0, 0x0220_2821),
        (0x5EBE4, 0x8E22_001C),
        (0x5EBEC, 0x8C63_4A78),
        (0x5EBF0, 0x0044_1025),
        (0x5EBF4, 0xAE22_001C),
        (0x5EBF8, 0x8C64_0018),
        (0x5EBFC, 0x8C62_0008),
        (0x5EC04, 0x0040_F809),
        (0x5EC08, 0x0000_3821),
        (0x5EC14, 0x0C01_9657),
        (0x5EC18, 0x2406_005C),
        (0x5EC1C, 0x0220_1021),
        (0x5EC30, 0x03E0_0008),
        (0x5EC34, 0x27BD_0020),
        (0x5F434, 0x8604_0000),
        (0x5F438, 0x8605_0002),
        (0x5F444, 0xAE22_0004),
        (0x5F448, 0x9604_0004),
        (0x5F44C, 0x9602_0000),
        (0x5F450, 0x9605_0002),
        (0x5F460, 0x9602_0006),
        (0x5F478, 0x0005_2C03),
        (0x5F47C, 0xAE22_0008),
        (0x5F480, 0x8604_0008),
        (0x5F484, 0x8605_000A),
        (0x5F490, 0xAE22_000C),
        (0x5F494, 0x9204_0017),
        (0x5F498, 0x9205_0016),
        (0x5F49C, 0x9606_0014),
        (0x5F4AC, 0x0C01_7DFE),
        (0x5F4B0, 0xAE22_0010),
        (0x5F4B4, 0xAE22_0014),
        (0x5F4BC, 0xAE22_0018),
        (0x5F4C0, 0x9202_0018),
        (0x5F4C8, 0x1040_0069),
        (0x5F4CC, 0x2408_0007),
        (0x5F4D0, 0x9602_0000),
        (0x5F4DC, 0x9602_0002),
        (0x5F4E8, 0x9604_0004),
        (0x5F4F4, 0x9602_0006),
        (0x5F508, 0x0460_000B),
        (0x5F50C, 0x0000_1021),
        (0x5F514, 0x8442_4A84),
        (0x5F528, 0x9463_4A84),
        (0x5F52C, 0x1440_0002),
        (0x5F530, 0x2462_FFFF),
        (0x5F534, 0x0080_1021),
        (0x5F540, 0x0460_000C),
        (0x5F544, 0xA7A2_0014),
        (0x5F54C, 0x8442_4A86),
        (0x5F560, 0x9463_4A86),
        (0x5F564, 0x1440_0004),
        (0x5F568, 0x2462_FFFF),
        (0x5F570, 0x0080_1021),
        (0x5F574, 0x0000_1021),
        (0x5F584, 0x1440_0006),
        (0x5F588, 0x0008_3080),
        (0x5F58C, 0x97A2_0014),
        (0x5F598, 0x1040_001F),
        (0x5F59C, 0x0008_2880),
        (0x5F5B4, 0x9602_0008),
        (0x5F5C8, 0x9603_000A),
        (0x5F5D8, 0x9202_001B),
        (0x5F5DC, 0x9203_001A),
        (0x5F5EC, 0x9204_0019),
        (0x5F5F8, 0xACC2_0000),
        (0x5F604, 0xACE2_0000),
        (0x5F614, 0xACA2_0000),
        (0x5F634, 0x9202_001B),
        (0x5F638, 0x9203_001A),
        (0x5F648, 0x9204_0019),
        (0x5F654, 0xACA2_0000),
        (0x5F660, 0xACC2_0000),
        (0x5F66C, 0xACE2_0000),
        (0x5F670, 0x2502_FFFF),
        (0x5F674, 0xA222_0003),
        (0x5F684, 0x03E0_0008),
        (0x5F688, 0x27BD_0028),
        (0x5F68C, 0x10A0_0002),
        (0x5F690, 0x3C03_E100),
        (0x5F694, 0x3463_0200),
        (0x5F698, 0x1080_0002),
        (0x5F69C, 0x30C2_09FF),
        (0x5F6A0, 0x3442_0400),
        (0x5F6A4, 0x03E0_0008),
        (0x5F6A8, 0x0062_1025),
        (0x5F7F8, 0x1480_0003),
        (0x5F800, 0x0801_7E1C),
        (0x5F804, 0x0000_1021),
        (0x5F808, 0x9085_0000),
        (0x5F818, 0x8486_0004),
        (0x5F830, 0x9082_0002),
        (0x5F844, 0x8483_0006),
        (0x5F854, 0x0003_1823),
        (0x5F870, 0x03E0_0008),
        (0x5F874, 0x27BD_0010),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw word {pc:05X}");
    }
    assert_eq!(raw_word(&bytes, 0x74A40), 0x60154);
    assert_eq!(raw_word(&bytes, 0x74A50), 0x600B8);
    assert_eq!(raw_word(&bytes, 0x74A78), TABLE);
    assert_eq!(raw_word(&bytes, 0x74A7C), 0x60D9C);
}

#[test]
fn no_fill_matches_complete_source_sequence_and_distinct_delay_slot_values() {
    let mut memory = fixture();
    assert_eq!(builder(&mut memory), Ok(6));
    assert_eq!(
        memory.events,
        vec![
            r(0x5F434, DISPLAY, 2),
            r(0x5F438, DISPLAY + 2, 2),
            r(0x5F6C0, WIDTH, 2),
            r(0x5F6D4, WIDTH, 2),
            r(0x5F6FC, HEIGHT, 2),
            r(0x5F710, HEIGHT, 2),
            w(0x5F444, OUTPUT + 4, 4, 0xE300_8010),
            r(0x5F448, DISPLAY + 4, 2),
            r(0x5F44C, DISPLAY, 2),
            r(0x5F450, DISPLAY + 2, 2),
            r(0x5F460, DISPLAY + 6, 2),
            r(0x5F758, WIDTH, 2),
            r(0x5F76C, WIDTH, 2),
            r(0x5F794, HEIGHT, 2),
            r(0x5F7A8, HEIGHT, 2),
            w(0x5F47C, OUTPUT + 8, 4, 0xE401_3C4F),
            r(0x5F480, DISPLAY + 8, 2),
            r(0x5F484, DISPLAY + 10, 2),
            w(0x5F490, OUTPUT + 12, 4, 0xE500_2803),
            r(0x5F494, DISPLAY + 23, 1),
            r(0x5F498, DISPLAY + 22, 1),
            r(0x5F49C, DISPLAY + 20, 2),
            w(0x5F4B0, OUTPUT + 16, 4, 0xE100_0723),
            r(0x5F808, DISPLAY + 12, 1),
            r(0x5F818, DISPLAY + 16, 2),
            r(0x5F830, DISPLAY + 14, 1),
            r(0x5F844, DISPLAY + 18, 2),
            w(0x5F4B4, OUTPUT + 20, 4, 0xE201_071C),
            w(0x5F4BC, OUTPUT + 24, 4, 0xE600_0000),
            r(0x5F4C0, DISPLAY + 24, 1),
            w(0x5F674, OUTPUT + 3, 1, 6),
        ]
    );
    assert_eq!(memory.get(OUTPUT + 16, 4), 0xE100_0723);
    assert_eq!(memory.get(OUTPUT + 20, 4), 0xE201_071C);
}

#[test]
fn draw_mode_delay_slots_cover_all_four_gates_and_texture_mask() {
    for (dfe, dtd, expected) in [
        (0, 0, 0xE100_0123),
        (0, 1, 0xE100_0323),
        (1, 0, 0xE100_0523),
        (1, 1, 0xE100_0723),
        (2, 3, 0xE100_0723),
    ] {
        assert_eq!(execute_5f68c(dfe, dtd, 0xA123), expected);
    }
}

#[test]
fn texture_window_null_and_signed_size_paths_are_exact() {
    let mut memory = fixture();
    assert_eq!(execute_5f7f8(&mut memory, 0), Ok(0));
    assert!(memory.events.is_empty());
    assert_eq!(window(&mut memory), Ok(0xE201_071C));
    assert_eq!(
        memory.events,
        [
            r(0x5F808, DISPLAY + 12, 1),
            r(0x5F818, DISPLAY + 16, 2),
            r(0x5F830, DISPLAY + 14, 1),
            r(0x5F844, DISPLAY + 18, 2),
        ]
    );
    let mut memory = fixture();
    memory.put(DISPLAY + 16, 2, 0xFFFF);
    memory.put(DISPLAY + 18, 2, 0x8000);
    assert_eq!(window(&mut memory), Ok(0xE201_0400));
}

#[test]
fn aligned_fill_uses_02_packet_without_coordinate_offset_reads() {
    let mut memory = fixture();
    memory.put(DISPLAY, 2, 0);
    memory.put(DISPLAY + 24, 1, 1);
    assert_eq!(builder(&mut memory), Ok(9));
    assert_eq!(
        fill_suffix(&memory),
        [
            r(0x5F4D0, DISPLAY, 2),
            r(0x5F4DC, DISPLAY + 2, 2),
            r(0x5F4E8, DISPLAY + 4, 2),
            r(0x5F4F4, DISPLAY + 6, 2),
            r(0x5F514, WIDTH, 2),
            r(0x5F528, WIDTH, 2),
            r(0x5F54C, HEIGHT, 2),
            r(0x5F560, HEIGHT, 2),
            r(0x5F634, DISPLAY + 27, 1),
            r(0x5F638, DISPLAY + 26, 1),
            r(0x5F648, DISPLAY + 25, 1),
            w(0x5F654, OUTPUT + 28, 4, 0x0233_2211),
            w(0x5F660, OUTPUT + 32, 4, 0x0020_0000),
            w(0x5F66C, OUTPUT + 36, 4, 0x0030_0040),
            w(0x5F674, OUTPUT + 3, 1, 9),
        ]
    );
    assert!(!memory.events.contains(&r(0x5F5B4, DISPLAY + 8, 2)));
}

#[test]
fn unaligned_fill_uses_60_packet_and_wrapping_coordinate_subtraction() {
    let mut memory = fixture();
    memory.put(DISPLAY, 2, 1);
    memory.put(DISPLAY + 2, 2, 2);
    memory.put(DISPLAY + 24, 1, 1);
    assert_eq!(builder(&mut memory), Ok(9));
    assert_eq!(
        fill_suffix(&memory),
        [
            r(0x5F4D0, DISPLAY, 2),
            r(0x5F4DC, DISPLAY + 2, 2),
            r(0x5F4E8, DISPLAY + 4, 2),
            r(0x5F4F4, DISPLAY + 6, 2),
            r(0x5F514, WIDTH, 2),
            r(0x5F528, WIDTH, 2),
            r(0x5F54C, HEIGHT, 2),
            r(0x5F560, HEIGHT, 2),
            r(0x5F5B4, DISPLAY + 8, 2),
            r(0x5F5C8, DISPLAY + 10, 2),
            r(0x5F5D8, DISPLAY + 27, 1),
            r(0x5F5DC, DISPLAY + 26, 1),
            r(0x5F5EC, DISPLAY + 25, 1),
            w(0x5F5F8, OUTPUT + 28, 4, 0x6033_2211),
            w(0x5F604, OUTPUT + 32, 4, 0xFFFD_FFFE),
            w(0x5F614, OUTPUT + 36, 4, 0x0030_0040),
            w(0x5F674, OUTPUT + 3, 1, 9),
        ]
    );

    let mut width_unaligned = fixture();
    width_unaligned.put(DISPLAY, 2, 0);
    width_unaligned.put(DISPLAY + 4, 2, 63);
    width_unaligned.put(DISPLAY + 24, 1, 1);
    builder(&mut width_unaligned).unwrap();
    assert!(width_unaligned.events.contains(&r(0x5F5B4, DISPLAY + 8, 2)));
    assert_eq!(width_unaligned.get(OUTPUT + 28, 4) >> 24, 0x60);
}

#[test]
fn fill_clamps_signed_sizes_and_wraps_unsigned_zero_dimensions() {
    let mut negative = fixture();
    negative.put(DISPLAY, 2, 0);
    negative.put(DISPLAY + 4, 2, 0xFFFF);
    negative.put(DISPLAY + 6, 2, 0x8000);
    negative.put(DISPLAY + 24, 1, 1);
    builder(&mut negative).unwrap();
    assert_eq!(negative.get(OUTPUT + 36, 4), 0);
    for pc in [0x5F514, 0x5F528, 0x5F54C, 0x5F560] {
        assert!(
            !negative
                .events
                .iter()
                .any(|event| matches!(event, Event::Read(p, ..) if *p == pc))
        );
    }

    let mut above = fixture();
    above.put(DISPLAY + 4, 2, 1000);
    above.put(DISPLAY + 6, 2, 500);
    above.put(DISPLAY + 24, 1, 1);
    builder(&mut above).unwrap();
    assert_eq!(above.get(OUTPUT + 36, 4), 0x00EF_027F);

    let mut zero = fixture();
    zero.put(WIDTH, 2, 0);
    zero.put(HEIGHT, 2, 0);
    zero.put(DISPLAY + 24, 1, 1);
    builder(&mut zero).unwrap();
    assert_eq!(zero.get(OUTPUT + 36, 4), 0xFFFF_FFFF);
}

#[test]
fn aliased_stores_are_visible_to_later_source_reloads() {
    let mut display_alias = fixture();
    execute_5f41c(&mut display_alias, DISPLAY, DISPLAY).unwrap();
    assert_eq!(display_alias.get(DISPLAY + 8, 4), 0xE400_0000);
    let store = display_alias
        .events
        .iter()
        .position(|event| *event == w(0x5F444, DISPLAY + 4, 4, 0xE300_8010))
        .unwrap();
    let reload = display_alias
        .events
        .iter()
        .position(|event| *event == r(0x5F448, DISPLAY + 4, 2))
        .unwrap();
    assert!(store < reload);

    let mut bounds_alias = fixture();
    bounds_alias.put(DISPLAY + 24, 1, 1);
    execute_5f41c(&mut bounds_alias, WIDTH - 4, DISPLAY).unwrap();
    assert_eq!(bounds_alias.get(WIDTH, 2), 0x8010);
    assert_eq!(bounds_alias.get(HEIGHT, 2), 0xE300);
    assert_eq!(bounds_alias.get(WIDTH - 4 + 36, 4), 0xE2FF_800F);
}

#[test]
fn wrapper_preserves_packet_table_order_and_returns_display_not_service_v0() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut memory = fixture();
    assert_eq!(wrapper(&mut memory), Ok(DISPLAY));
    let tail = memory
        .events
        .iter()
        .position(|event| *event == r(0x5EBE4, DISPLAY + 0x1C, 4))
        .unwrap();
    assert_eq!(
        &memory.events[tail..],
        [
            r(0x5EBE4, DISPLAY + 0x1C, 4),
            r(0x5EBEC, DISPATCH, 4),
            w(0x5EBF4, DISPLAY + 0x1C, 4, 0x06FF_FFFF),
            r(0x5EBF8, TABLE + 0x18, 4),
            r(0x5EBFC, TABLE + 8, 4),
            Event::Service(Call::Queue60154 {
                pc: 0x5EC04,
                callback: 0x600B8,
                ot: DISPLAY + 0x1C,
                copy_count: 0x40,
                payload: 0,
            }),
            Event::Service(Call::Memcpy6595C {
                pc: 0x5EC14,
                destination: 0x74A90,
                source: DISPLAY,
                length: 0x5C,
            }),
        ]
    );
    assert_eq!(memory.get(DISPLAY + 0x1C, 4), 0x06FF_FFFF);
}

#[test]
fn wrapper_report_precedes_builder_and_has_actual_format() {
    let mut memory = fixture();
    memory.put(0x74A82, 1, 2);
    wrapper(&mut memory).unwrap();
    assert_eq!(
        memory.events[..4],
        [
            r(0x5EB94, 0x74A82, 1),
            r(0x5EBB4, 0x74A7C, 4),
            Event::Service(Call::Report60D9C {
                pc: 0x5EBBC,
                format: 0x7BD7C,
                display: DISPLAY,
            }),
            r(0x5F434, DISPLAY, 2),
        ]
    );
}

#[test]
fn foreign_typed_targets_stop_without_fake_nested_success() {
    let mut report = fixture();
    report.put(0x74A82, 1, 2);
    report.put(0x74A7C, 4, 0x1234_5678);
    assert!(matches!(
        wrapper(&mut report),
        Err(ActorError::Unsupported { .. })
    ));
    assert!(report.completed_writes.is_empty());
    assert!(
        !report
            .events
            .iter()
            .any(|event| matches!(event, Event::Service(_)))
    );

    for (address, value) in [(TABLE + 0x18, 0x1234_5678), (TABLE + 8, 0x1234_5678)] {
        let mut memory = fixture();
        memory.put(address, 4, value);
        assert!(matches!(
            wrapper(&mut memory),
            Err(ActorError::Unsupported { .. })
        ));
        assert_eq!(
            memory.completed_writes.last(),
            Some(&w(0x5EBF4, DISPLAY + 0x1C, 4, 0x06FF_FFFF))
        );
        assert!(!memory.events.iter().any(|event| matches!(
            event,
            Event::Service(Call::Queue60154 { .. } | Call::Memcpy6595C { .. })
        )));
    }
}

#[test]
fn every_read_write_and_service_failure_preserves_completed_store_prefix() {
    assert_every_failure_preserves_prefix(fixture(), builder);
    assert_every_failure_preserves_prefix(fixture(), wrapper);
    assert_every_failure_preserves_prefix(fixture(), window);

    let mut reported = fixture();
    reported.put(0x74A82, 1, 0xFF);
    assert_every_failure_preserves_prefix(reported, wrapper);

    let mut aligned = fixture();
    aligned.put(DISPLAY, 2, 0);
    aligned.put(DISPLAY + 24, 1, 1);
    assert_every_failure_preserves_prefix(aligned, builder);

    let mut unaligned = fixture();
    unaligned.put(DISPLAY, 2, 1);
    unaligned.put(DISPLAY + 24, 1, 1);
    assert_every_failure_preserves_prefix(unaligned, builder);
}

#[test]
fn wrapper_consumes_only_length_before_or_replaces_all_link_bytes() {
    let mut m = fixture();
    for i in 0..4 {
        m.bytes.remove(&(DISPLAY + 0x1C + i));
    }
    // 5F674 supplies length. The subsequent OR replaces all other bits, so no old link is input.
    assert_eq!(execute_5eb78(&mut m, DISPLAY).unwrap(), DISPLAY);
    assert_eq!(m.get(DISPLAY + 0x1C, 4), 0x06FFFFFF);
}
