#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_glyph_packet::{GenericOwner, Touch5B1B0, execute_197bc};

const FONT: u32 = 0x0007_DB6C;
const GLYPHS: u32 = 0x0007_DB70;
const CURSOR_INDEX: u32 = 0x0007_DB50;
const CURSORS: u32 = 0x0007_F77C;
const TEXTURE_X: u32 = 0x0007_DCD8;
const TEXTURE_Y: u32 = 0x0007_DCDC;
const OT: u32 = 0x0007_FC00;
const FONT_PTR: u32 = 0x0001_0000;
const GLYPH_PTR: u32 = 0x0002_0000;
const PACKET: u32 = 0x0012_3456;
const FIRST_OT: u32 = 0x0013_4560;
const SECOND_OT: u32 = 0x0014_5670;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Mask(u32, u32, u32),
    Write(u32, u32, u8, u32),
    Call(Touch5B1B0),
}

#[derive(Default)]
struct Owner {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    completed: Vec<Event>,
    fail_at: Option<usize>,
    dynamic: bool,
    mutate_on_call: bool,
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

    fn fail(&self) -> bool {
        self.fail_at == Some(self.events.len() - 1)
    }

    fn error(&self) -> ActorError {
        ActorError::Range(format!("injected operation {}", self.events.len() - 1))
    }

    fn finish(&mut self, event: Event) {
        self.completed.push(event);
    }

    fn read(&mut self, event: Event, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.events.push(event);
        if self.fail() {
            return Err(self.error());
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
        if self.dynamic && pc == 0x19868 {
            value = 1;
        } else if self.dynamic && pc == 0x19A00 {
            value = 2;
        } else if self.dynamic && pc == 0x199CC {
            value = SECOND_OT;
        }
        self.finish(event);
        Ok(value)
    }
}

impl GenericOwner for Owner {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(Event::Read(pc, address, 1), pc, address, 1)
            .map(|value| value as u8)
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(Event::Read(pc, address, 2), pc, address, 2)
            .map(|value| value as u16)
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(Event::Read(pc, address, 4), pc, address, 4)
    }

    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.events.push(Event::Mask(pc, address, mask));
        if self.fail() {
            return Err(self.error());
        }
        let mut value = 0;
        for byte in 0..4u32 {
            let shift = byte * 8;
            if (mask >> shift) & 0xFF == 0 {
                continue;
            }
            let part = self
                .bytes
                .get(&address.wrapping_add(byte))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!("missing mask {pc:X}/{address:X}/{byte}"))
                })?;
            value |= u32::from(part).wrapping_shl(shift);
        }
        self.finish(Event::Mask(pc, address, mask));
        Ok(value)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        let event = Event::Write(pc, address, width, value);
        self.events.push(event);
        if self.fail() {
            return Err(self.error());
        }
        self.put(address, width, value);
        self.finish(event);
        Ok(())
    }

    fn call(&mut self, call: Touch5B1B0) -> Result<(), ActorError> {
        self.events.push(Event::Call(call));
        if self.fail() {
            return Err(self.error());
        }
        if self.mutate_on_call {
            let glyph = GLYPH_PTR.wrapping_add(call.code.wrapping_shl(3));
            for (offset, value) in [(0, 0x37), (2, 0x81), (3, 0x63), (6, 0x29), (7, 0x42)] {
                self.put(glyph.wrapping_add(offset), 1, value);
            }
        }
        self.finish(Event::Call(call));
        Ok(())
    }
}

fn fixture(code: u32) -> Owner {
    let mut owner = Owner::default();
    owner.put(FONT, 4, FONT_PTR);
    owner.put(GLYPHS, 4, GLYPH_PTR);
    owner.put(FONT_PTR + 4, 2, 0x100);
    owner.put(FONT_PTR + 1, 1, 3);
    owner.put(CURSOR_INDEX, 4, 0);
    owner.put(CURSORS, 4, PACKET);
    owner.put(CURSORS + 4, 4, PACKET);
    owner.put(TEXTURE_X, 4, 0x143);
    owner.put(TEXTURE_Y, 4, 0x242);
    owner.put(OT, 4, FIRST_OT);
    owner.put(FIRST_OT, 4, 0xAA00_0111);
    owner.put(SECOND_OT, 4, 0xBB00_0222);
    let glyph = GLYPH_PTR + code * 8;
    for (offset, value) in [
        (0, 9),
        (1, 0),
        (2, 1),
        (3, 2),
        (4, 0),
        (5, 0),
        (6, 12),
        (7, 0x41),
    ] {
        owner.put(glyph + offset, 1, value);
    }
    owner.put(0x20 * 8 + GLYPH_PTR, 1, 7);
    owner
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn out_of_range_and_space_have_original_early_exits() {
    let mut out = fixture(1);
    assert_eq!(execute_197bc(&mut out, [0x100, 0, 0, 0]).unwrap(), 0);
    assert_eq!(out.events.len(), 2);

    let mut space = fixture(1);
    assert_eq!(
        execute_197bc(&mut space, [0x20, 0x1234, 0x5678, 0xAABBCCDD]).unwrap(),
        7
    );
    assert!(
        !space
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(_) | Event::Write(..)))
    );
    assert_eq!(
        space.events.last(),
        Some(&Event::Read(0x19A28, GLYPH_PTR + 0x100, 1))
    );
}

#[test]
fn physical_sprite_preserves_low16_coordinates_and_wrapping() {
    let mut owner = fixture(1);
    let color = 0xF123_4567;
    assert_eq!(
        execute_197bc(&mut owner, [0x1234_0001, 0x0001_2345, 0xFFFF_FFFC, color]).unwrap(),
        9
    );
    assert_eq!(owner.get(PACKET + 8, 2), 0x2345);
    assert_eq!(owner.get(PACKET + 0x0A, 2), 0xFFF9);
    assert_eq!(owner.get(PACKET + 4, 4), 0x6423_4567);
    assert_eq!(owner.get(PACKET + 0x10, 2), 9);
    assert_eq!(owner.get(PACKET + 0x12, 2), 12);
    assert_eq!(owner.get(PACKET + 0x0C, 1), 0x0D);
    assert_eq!(owner.get(PACKET + 0x0D, 1), 0x44);
    assert_eq!(owner.get(PACKET + 0x14 + 3, 1), 2);
    assert_eq!(owner.get(PACKET + 0x14 + 8, 4), 0);
    assert_eq!(owner.get(CURSORS, 4), PACKET + 0x20);
    let write_pcs: Vec<u32> = owner
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Write(pc, ..) => Some(*pc),
            _ => None,
        })
        .collect();
    assert_eq!(
        write_pcs,
        [
            0x19880, 0x19888, 0x1988C, 0x198AC, 0x198BC, 0x198C8, 0x198D4, 0x198F0, 0x19914,
            0x1996C, 0x19990, 0x199A8, 0x62AB0, 0x62ACC, 0x62B24, 0x199E4, 0x199F8, 0x19A10,
        ]
    );
}

#[test]
fn icon_at_and_other_icon_use_distinct_y_adjustments_without_touch() {
    let mut at = fixture(0x40);
    at.put(GLYPH_PTR + 0x40 * 8 + 7, 1, 0);
    assert_eq!(execute_197bc(&mut at, [0x40, 11, 100, 0]).unwrap(), 9);
    assert_eq!(at.get(PACKET + 0x0A, 2), 92);
    assert!(
        !at.events
            .iter()
            .any(|event| matches!(event, Event::Call(_)))
    );

    let mut other = fixture(2);
    other.put(GLYPH_PTR + 2 * 8 + 7, 1, 0);
    assert_eq!(execute_197bc(&mut other, [2, 11, 100, 0]).unwrap(), 9);
    assert_eq!(other.get(PACKET + 0x0A, 2), 98);
    assert!(
        !other
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(_)))
    );
}

#[test]
fn cached_font_calls_touch_and_reloads_mutated_glyph_ot_and_toggle() {
    let mut owner = fixture(1);
    owner.dynamic = true;
    owner.mutate_on_call = true;
    owner.put(GLYPH_PTR + 8 + 2, 1, 0x22);
    assert_eq!(
        execute_197bc(&mut owner, [1, 0x8001, 50, 0x808080]).unwrap(),
        0x37
    );
    assert!(owner.events.contains(&Event::Call(Touch5B1B0 {
        pc: 0x19838,
        code: 1
    })));
    assert_eq!(owner.get(PACKET + 0x10, 2), 0x37);
    assert_eq!(owner.get(PACKET + 0x12, 2), 0x29);
    assert_eq!(owner.get(PACKET + 0x0C, 1), 0x8D);
    assert_eq!(owner.get(PACKET + 0x0D, 1), 0xA5);
    assert_eq!(
        owner.get(PACKET + 0x0E, 2),
        ((0x242 + 0x42) << 6 | 0x13) & 0xFFFF
    );
    assert_eq!(owner.get(PACKET, 4), 0x0400_0111);
    assert_eq!(owner.get(FIRST_OT, 4), 0xAA12_3456);
    assert_eq!(owner.get(PACKET + 0x14, 4), 0x0200_0222);
    assert_eq!(owner.get(SECOND_OT, 4), 0xBB12_346A);
    assert_eq!(owner.get(CURSORS + 8, 4), PACKET + 0x20);
    assert_eq!(owner.get(PACKET + 0x14 + 4, 4), 0xE100_0A05);
}

#[test]
fn every_read_write_mask_and_call_failure_retains_exact_completed_prefix() {
    let mut baseline = fixture(1);
    baseline.dynamic = true;
    baseline.mutate_on_call = true;
    execute_197bc(&mut baseline, [1, 0x12345, 0xFFFF_FFFF, 0x123456]).unwrap();
    assert_eq!(baseline.events, baseline.completed);
    assert!(baseline.events.len() > 45);

    for failure in 0..baseline.events.len() {
        let mut owner = fixture(1);
        owner.dynamic = true;
        owner.mutate_on_call = true;
        owner.fail_at = Some(failure);
        assert!(execute_197bc(&mut owner, [1, 0x12345, 0xFFFF_FFFF, 0x123456]).is_err());
        assert_eq!(
            owner.completed,
            baseline.completed[..failure],
            "failure {failure}"
        );
    }
}

#[test]
fn masked_tag_reads_do_not_require_discarded_packet_bytes() {
    let mut owner = fixture(1);
    owner.put(FIRST_OT + 3, 1, 0x5A);
    execute_197bc(&mut owner, [1, 0, 0, 0]).unwrap();
    assert!(
        owner
            .events
            .contains(&Event::Mask(0x1994C, PACKET, 0xFF00_0000))
    );
    assert!(
        owner
            .events
            .contains(&Event::Mask(0x199D0, PACKET + 0x14, 0xFF00_0000))
    );
    assert!(!owner.events.contains(&Event::Read(0x1994C, PACKET, 4)));
    assert!(
        !owner
            .events
            .contains(&Event::Read(0x199D0, PACKET + 0x14, 4))
    );
}

#[test]
fn raw_us_gam_anchors_cover_emitter_and_inlined_helpers() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x197C0, 0x8C42_DB6C),
        (0x197F0, 0x9442_0004),
        (0x197F4, 0x32A4_FFFF),
        (0x19828, 0x9043_0007),
        (0x19838, 0x0C01_6C6C),
        (0x19880, 0xA202_0003),
        (0x19888, 0xAE12_0004),
        (0x198AC, 0xA613_0008),
        (0x198BC, 0xA602_000A),
        (0x1994C, 0x8E03_0000),
        (0x1996C, 0xA602_000E),
        (0x19990, 0xAE03_0000),
        (0x199A4, 0x0C01_956F),
        (0x199C0, 0x0C01_8AA7),
        (0x199E4, 0xAE03_0014),
        (0x19A00, 0x8C42_DB50),
        (0x19A28, 0x9042_0000),
        (0x62AB0, 0xA102_0003),
        (0x62ACC, 0xAD02_0004),
        (0x62B24, 0xAD00_0008),
        (0x62BAC, 0x0005_1180),
        (0x62BBC, 0x03E0_0008),
        (0x655BC, 0x3082_0003),
        (0x655F4, 0x0047_1025),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw US.GAM word {pc:05X}");
    }
}

#[test]
fn text_box_emits_tile_then_draw_mode_in_shared_packet_order() {
    use hp2_potter_actors::startup_glyph_packet::execute_19a50;
    for semi in [false, true] {
        let mut owner = fixture(0x41);
        execute_19a50(&mut owner, [0x12345, 2, 0x87654321, 0x23456, 0x34567], semi).unwrap();
        assert_eq!(owner.get(PACKET, 4), 0x03000111);
        assert_eq!(
            owner.get(PACKET + 4, 4),
            (if semi { 0x62000000 } else { 0x60000000 }) | 0x654321
        );
        assert_eq!(owner.get(PACKET + 8, 4), 0xFFFF2345);
        assert_eq!(owner.get(PACKET + 12, 4), 0x45673456);
        assert_eq!(owner.get(PACKET + 16, 4), 0x02000000 | (PACKET & 0xFFFFFF));
        assert_eq!(owner.get(PACKET + 20, 4), 0xE1000208);
        assert_eq!(owner.get(PACKET + 24, 4), 0);
        assert_eq!(
            owner.get(FIRST_OT, 4),
            0xAA000000 | ((PACKET + 16) & 0xFFFFFF)
        );
        assert_eq!(owner.get(CURSORS, 4), PACKET + 28);
        let commands = hp2_psx_gpu_subset::decode_all(&[
            owner.get(PACKET + 20, 4),
            owner.get(PACKET + 24, 4),
            owner.get(PACKET + 4, 4),
            owner.get(PACKET + 8, 4),
            owner.get(PACKET + 12, 4),
        ])
        .unwrap();
        assert!(matches!(
            commands.last(),
            Some(hp2_psx_gpu_subset::Gp0::Rectangle(_))
        ));
    }
    let mut owner = fixture(0x41);
    owner.bytes.remove(&(FONT_PTR + 1));
    assert!(execute_19a50(&mut owner, [1, 2, 3, 4, 5], true).is_err());
    assert_eq!(owner.get(PACKET + 7, 1), 0x62);
    assert_eq!(owner.get(PACKET + 8, 2), 1);
    assert_eq!(owner.get(CURSORS, 4), PACKET);
}
