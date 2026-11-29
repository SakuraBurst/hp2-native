#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;

#[path = "../src/startup_hud_sprite.rs"]
mod startup_hud_sprite;

use startup_hud_sprite::{GenericOwner, execute_2bc68};

const GP: u32 = 0x0007_C918;
const DESCRIPTOR: u32 = 0x0007_D224;
const PACKET: u32 = 0x0001_2000;
const OT: u32 = 0x0008_0000;
const RECORD: u32 = 0x0009_0000;

const fn gp(offset: u32) -> u32 {
    GP + offset
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Masked(u32, u32, u32),
    Write(u32, u32, u8, u32),
}

fn r(pc: u32, address: u32, width: u8) -> Event {
    Event::Read(pc, address, width)
}

fn m(pc: u32, address: u32, mask: u32) -> Event {
    Event::Masked(pc, address, mask)
}

fn w(pc: u32, address: u32, width: u8, value: u32) -> Event {
    Event::Write(pc, address, width, value)
}

type ReadHook = fn(u32, u32) -> u32;

#[derive(Clone, Default)]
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
            value |= u32::from(self.bytes[&address.wrapping_add(u32::from(byte))])
                .wrapping_shl(u32::from(byte) * 8);
        }
        value
    }

    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.events.push(r(pc, address, width));
        self.read_value(pc, address, width)
    }

    fn read_value(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!("injected read {pc:05X}")));
        }
        let mut value = 0;
        for byte in 0..width {
            let part = self
                .bytes
                .get(&address.wrapping_add(u32::from(byte)))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!(
                        "missing read {pc:05X}/{address:05X}/{width}, byte {byte}"
                    ))
                })?;
            value |= u32::from(part).wrapping_shl(u32::from(byte) * 8);
        }
        if let Some(hook) = self.read_hook {
            value = hook(pc, value);
        }
        Ok(value)
    }

    fn fail_here(&self) -> bool {
        self.fail_at == Some(self.events.len() - 1)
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
        if self.fail_here() {
            return Err(ActorError::Range(format!("injected write {pc:05X}")));
        }
        self.put(address, width, value);
        self.completed_writes.push(w(pc, address, width, value));
        Ok(())
    }

    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.events.push(m(pc, address, mask));
        self.read_value(pc, address, 4).map(|value| value & mask)
    }
}

fn base_owner() -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put(0x7E000, 4, 0);
    owner.put(0x80358, 4, RECORD);
    owner.put(DESCRIPTOR, 2, 0x0080);
    owner.put(DESCRIPTOR + 0x0C, 4, 0);
    owner.put(DESCRIPTOR + 5, 1, 0);
    owner.put(DESCRIPTOR + 0x14, 4, 0x0000_8000);
    owner.put(DESCRIPTOR + 0x18, 4, 0x0000_FFF0);
    owner.put(DESCRIPTOR + 0x1D, 1, 1);
    owner.put(DESCRIPTOR + 0x20, 4, 0x8000_0001);
    owner.put(DESCRIPTOR + 0x24, 4, 0xFFFF_FFFF);
    owner.put(DESCRIPTOR + 0x28, 4, 0x1234_5678);
    owner.put(DESCRIPTOR + 0x2E, 1, 1);
    owner.put(DESCRIPTOR + 0x2F, 1, 1);
    owner.put(DESCRIPTOR + 0x34, 1, 0);
    owner.put(RECORD, 1, 10);
    owner.put(RECORD + 1, 1, 20);
    owner.put(RECORD + 2, 2, 0x1234);
    owner.put(RECORD + 6, 2, 0xABCD);
    owner.put(RECORD + 0x0A, 1, 30);
    owner.put(RECORD + 0x0B, 1, 40);
    owner.put(gp(0x904), 4, PACKET);
    owner.put(gp(0xB08), 4, 0);
    owner.put(gp(0xB1C), 4, 0);
    owner.put(gp(0xB28), 4, 0);
    owner.put(0x7FC00, 4, OT);
    owner.put(PACKET, 4, 0xA987_6543);
    owner.put(OT, 4, 0x1234_5678);
    owner
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn raw_us_gam_anchors_cover_native_operations_and_delay_slots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x2BC68, 0x27BD_FFF8),
        (0x2BC7C, 0x8522_0000),
        (0x2BC84, 0x8C63_E000),
        (0x2BC88, 0x8D24_000C),
        (0x2BC8C, 0x0302_7804),
        (0x2BC9C, 0x8C63_0358),
        (0x2BCB4, 0x9124_0034),
        (0x2BCBC, 0x1080_0007),
        (0x2BCC4, 0x9122_0005),
        (0x2BCD0, 0x9043_0037),
        (0x2BCD8, 0x0003_1040),
        (0x2BCDC, 0x9123_0005),
        (0x2BCF8, 0x9182_000A),
        (0x2BD04, 0x0044_5824),
        (0x2BD24, 0x8F82_0B08),
        (0x2BD30, 0x0064_6824),
        (0x2BD34, 0x8F84_0B0C),
        (0x2BD38, 0x8F85_0B10),
        (0x2BD3C, 0x8F82_0B14),
        (0x2BD40, 0x8F83_0B18),
        (0x2BD64, 0xAD22_0014),
        (0x2BD68, 0xAD23_0018),
        (0x2BD6C, 0x8F82_0B1C),
        (0x2BD78, 0x014B_3823),
        (0x2BD80, 0x01AE_4023),
        (0x2BD84, 0x8F87_0B20),
        (0x2BD88, 0x8F88_0B24),
        (0x2BD8C, 0x8F82_0B28),
        (0x2BD9C, 0x8F83_0904),
        (0x2BDA0, 0x9522_0014),
        (0x2BDA8, 0xA462_0018),
        (0x2BDAC, 0xA462_0008),
        (0x2BDB4, 0x9522_0018),
        (0x2BDBC, 0xA462_0012),
        (0x2BDC0, 0xA462_000A),
        (0x2BDD0, 0xA462_0020),
        (0x2BDD4, 0xA462_0010),
        (0x2BDE4, 0xA462_0022),
        (0x2BDEC, 0xA462_001A),
        (0x2BDF0, 0x8F85_0B2C),
        (0x2BE14, 0x84C2_0000),
        (0x2BE24, 0x0047_0018),
        (0x2BE34, 0x0000_8012),
        (0x2BE38, 0x0010_1B03),
        (0x2BE40, 0xA482_0008),
        (0x2BEDC, 0x0002_1023),
        (0x2BF94, 0x9122_001D),
        (0x2BFA4, 0x8D22_0020),
        (0x2BFAC, 0x0302_1004),
        (0x2BFD8, 0x1300_0007),
        (0x2BFE0, 0x8522_0000),
        (0x2BFE8, 0x2842_0080),
        (0x2BFF4, 0x240F_00FF),
        (0x2C00C, 0x9122_002E),
        (0x2C054, 0x9062_000C),
        (0x2C064, 0xA062_000C),
        (0x2C068, 0x8F83_0904),
        (0x2C0BC, 0xA062_0024),
        (0x2C0F0, 0x9122_002F),
        (0x2C1D4, 0x8F82_0B1C),
        (0x2C1F4, 0x2442_FFFF),
        (0x2C214, 0x8F82_0B28),
        (0x2C254, 0x1300_0009),
        (0x2C264, 0xA462_000E),
        (0x2C268, 0x9582_0006),
        (0x2C270, 0x3042_FF9F),
        (0x2C278, 0x3442_0040),
        (0x2C280, 0x9582_0002),
        (0x2C290, 0x9582_0006),
        (0x2C294, 0x1320_0007),
        (0x2C298, 0xA462_0016),
        (0x2C2A4, 0xA062_0003),
        (0x2C2B0, 0x2402_002E),
        (0x2C2C4, 0x2402_002C),
        (0x2C2C8, 0xA062_0007),
        (0x2C2D8, 0x8F86_0904),
        (0x2C2E0, 0x8C84_FC00),
        (0x2C2E4, 0x8CC3_0000),
        (0x2C2E8, 0x8C82_0000),
        (0x2C2F8, 0xACC3_0000),
        (0x2C2FC, 0x8C83_0000),
        (0x2C300, 0x8F82_0904),
        (0x2C310, 0xAC83_0000),
        (0x2C314, 0x8F82_0904),
        (0x2C318, 0x8F83_0B08),
        (0x2C320, 0xAF82_0904),
        (0x2C344, 0xAD22_0014),
        (0x2C348, 0xAD23_0018),
        (0x2C350, 0x03E0_0008),
        (0x2C354, 0x27BD_0008),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw US.GAM word {pc:05X}");
    }
}

#[test]
fn axis_aligned_route_preserves_shared_packet_pointer_order_and_masked_links() {
    let mut owner = base_owner();
    execute_2bc68(&mut owner, [DESCRIPTOR, 0xDEAD_BEEF, 0, 0]).unwrap();
    let start = owner
        .events
        .iter()
        .position(|event| *event == r(0x2BD6C, gp(0xB1C), 4))
        .unwrap();
    assert_eq!(
        &owner.events[start..start + 15],
        &[
            r(0x2BD6C, gp(0xB1C), 4),
            r(0x2BD8C, gp(0xB28), 4),
            r(0x2BD9C, gp(0x904), 4),
            r(0x2BDA0, DESCRIPTOR + 0x14, 2),
            w(0x2BDA8, PACKET + 0x18, 2, 0x8000),
            w(0x2BDAC, PACKET + 8, 2, 0x8000),
            r(0x2BDB0, gp(0x904), 4),
            r(0x2BDB4, DESCRIPTOR + 0x18, 2),
            w(0x2BDBC, PACKET + 0x12, 2, 0xFFF0),
            w(0x2BDC0, PACKET + 0x0A, 2, 0xFFF0),
            r(0x2BDC4, DESCRIPTOR + 0x14, 2),
            r(0x2BDC8, gp(0x904), 4),
            w(0x2BDD0, PACKET + 0x20, 2, 0x7FEC),
            w(0x2BDD4, PACKET + 0x10, 2, 0x7FEC),
            r(0x2BDD8, DESCRIPTOR + 0x18, 2),
        ]
    );
    assert_eq!(owner.get(PACKET + 0x0E, 2), 0x1234);
    assert_eq!(owner.get(PACKET + 0x16, 2), 0xABCD);
    assert_eq!(owner.get(PACKET + 3, 1), 9);
    assert_eq!(owner.get(PACKET + 7, 1), 0x2C);
    assert_eq!(owner.get(PACKET, 4), 0x0934_5678);
    assert_eq!(owner.get(OT, 4), 0x1201_2000);
    assert_eq!(owner.get(gp(0x904), 4), PACKET + 0x28);
    assert!(owner.events.contains(&m(0x2C2E4, PACKET, 0xFF00_0000)));
    assert!(owner.events.contains(&m(0x2C2E8, OT, 0x00FF_FFFF)));
    assert!(owner.events.contains(&m(0x2C2FC, OT, 0xFF00_0000)));
}

#[test]
fn direct_colors_texture_opcode_and_conditional_decrements_match_source() {
    let mut owner = base_owner();
    execute_2bc68(&mut owner, [DESCRIPTOR, 0xAAAA_AAAA, 4, 1]).unwrap();
    assert_eq!(owner.get(PACKET + 4, 1), 0x10);
    assert_eq!(owner.get(PACKET + 5, 1), 0xF0);
    assert_eq!(owner.get(PACKET + 6, 1), 0x80);
    assert_eq!(owner.get(PACKET + 0x0C, 1), 9);
    assert_eq!(owner.get(PACKET + 0x14, 1), 29);
    assert_eq!(owner.get(PACKET + 0x1C, 1), 9);
    assert_eq!(owner.get(PACKET + 0x24, 1), 29);
    assert_eq!(owner.get(PACKET + 0x0D, 1), 19);
    assert_eq!(owner.get(PACKET + 0x15, 1), 19);
    assert_eq!(owner.get(PACKET + 0x1D, 1), 39);
    assert_eq!(owner.get(PACKET + 0x25, 1), 39);
    assert_eq!(owner.get(PACKET + 0x0E, 2), 0x3FE0);
    assert_eq!(owner.get(PACKET + 0x16, 2), 0xABCD);
    assert_eq!(owner.get(PACKET + 7, 1), 0x2E);
    let p3_stores: Vec<Event> = owner
        .events
        .iter()
        .copied()
        .filter(|event| matches!(event, Event::Write(_, address, 1, 9) if *address == PACKET + 3))
        .collect();
    assert_eq!(p3_stores, [w(0x2C2A4, PACKET + 3, 1, 9)]);
    assert!(owner.events.contains(&r(0x2C068, gp(0x904), 4)));
    assert!(owner.events.contains(&r(0x2C084, gp(0x904), 4)));
    assert!(owner.events.contains(&r(0x2C0A0, gp(0x904), 4)));
}

#[test]
fn signed_color_boundary_and_wrapping_uv_offsets_are_not_clamped_implicitly() {
    let mut owner = base_owner();
    owner.put(DESCRIPTOR, 2, 0x8000);
    owner.put(DESCRIPTOR + 0x1D, 1, 0);
    owner.put(DESCRIPTOR + 0x2E, 1, 0);
    owner.put(DESCRIPTOR + 0x2F, 1, 0);
    owner.put(gp(0xB08), 4, 1);
    owner.put(gp(0xB0C), 4, 0xFFFF_FFF0);
    owner.put(gp(0xB10), 4, 0x8000_0000);
    owner.put(gp(0xB14), 4, 0xFFFF_FFFF);
    owner.put(gp(0xB18), 4, 1);
    execute_2bc68(&mut owner, [DESCRIPTOR, 0, 1, 0]).unwrap();
    assert_eq!(owner.get(PACKET + 4, 1), 0);
    assert_eq!(owner.get(DESCRIPTOR + 0x14, 4), 0x7FE0);
    assert_eq!(owner.get(DESCRIPTOR + 0x18, 4), 0xFFF0);
    assert_eq!(owner.get(PACKET + 0x0C, 1), 0x0E);
    assert_eq!(owner.get(PACKET + 0x14, 1), 0x0B);
    assert!(
        owner
            .events
            .contains(&w(0x2BD64, DESCRIPTOR + 0x14, 4, 0x7FF0))
    );
    assert!(
        owner
            .events
            .contains(&w(0x2C344, DESCRIPTOR + 0x14, 4, 0x7FE0))
    );

    let mut clamped = base_owner();
    clamped.put(DESCRIPTOR + 0x1D, 1, 0);
    execute_2bc68(&mut clamped, [DESCRIPTOR, 0, 1, 0]).unwrap();
    assert_eq!(clamped.get(PACKET + 4, 1), 0xFF);
}

fn expected_delta(value: u32, scale: u32) -> u32 {
    (value.wrapping_mul(scale) as i32 >> 12) as u32
}

#[test]
fn rotated_signed_extremes_and_explicit_sizes_cover_all_eight_corners() {
    let rotation_base = 0x000A_0000;
    let sine = 0x0007_18F8;
    let cosine = sine + 0x800;
    let mut owner = base_owner();
    owner.put(gp(0xB1C), 4, 1);
    owner.put(gp(0xB20), 4, 0x8000_0002);
    owner.put(gp(0xB24), 4, 0xFFFF_FFFE);
    owner.put(gp(0xB28), 4, rotation_base);
    owner.put(gp(0xB2C), 4, 0);
    owner.put(sine, 2, 0x8000);
    owner.put(cosine, 2, 0x7FFF);
    owner.put(DESCRIPTOR + 0x2E, 1, 0);
    owner.put(DESCRIPTOR + 0x2F, 1, 0);
    execute_2bc68(&mut owner, [DESCRIPTOR, 0, 0, 0]).unwrap();
    let hw = 0x8000_0002_u32 >> 1;
    let hh = 0xFFFF_FFFE_u32 >> 1;
    assert_eq!(
        owner.get(PACKET + 8, 2),
        0x8000_u32
            .wrapping_add(hw)
            .wrapping_add(expected_delta(0xFFFF_8000_u32.wrapping_sub(0x7FFF), hw))
            & 0xFFFF
    );
    assert_eq!(
        owner.get(PACKET + 0x0A, 2),
        0xFFF0_u32
            .wrapping_add(hh)
            .wrapping_add(expected_delta(0xFFFF_8000_u32.wrapping_add(0x7FFF), hh))
            & 0xFFFF
    );
    assert_eq!(owner.get(PACKET + 0x14, 1), 9);
    assert_eq!(owner.get(PACKET + 0x24, 1), 9);
    assert_eq!(owner.get(PACKET + 0x1D, 1), 0x13);
    assert_eq!(owner.get(PACKET + 0x25, 1), 0x13);
    for pc in [
        0x2BE40, 0x2BE70, 0x2BEA0, 0x2BED0, 0x2BF00, 0x2BF30, 0x2BF60, 0x2BF90,
    ] {
        assert!(
            owner
                .events
                .iter()
                .any(|event| matches!(event, Event::Write(site, ..) if *site == pc)),
            "missing corner {pc:05X}"
        );
    }
}

fn mutate_ot_second_read(pc: u32, value: u32) -> u32 {
    if pc == 0x2C2FC { 0xFE12_3456 } else { value }
}

#[test]
fn packet_link_uses_the_actual_second_ot_read_not_a_saved_copy() {
    let mut owner = base_owner();
    owner.read_hook = Some(mutate_ot_second_read);
    execute_2bc68(&mut owner, [DESCRIPTOR, 0, 0, 0]).unwrap();
    assert_eq!(owner.get(PACKET, 4), 0x0934_5678);
    assert_eq!(owner.get(OT, 4), 0xFE01_2000);
}

#[test]
fn missing_input_stops_at_the_exact_partial_read_without_inferred_zero() {
    let mut owner = base_owner();
    for byte in 0..4 {
        owner.bytes.remove(&(0x80358 + byte));
    }
    owner.put(0x80358, 1, 0x58);
    let error = execute_2bc68(&mut owner, [DESCRIPTOR, 0, 0, 0]).unwrap_err();
    assert!(matches!(error, ActorError::Range(message) if message.contains("byte 1")));
    assert_eq!(owner.events.len(), 4);
    assert!(owner.completed_writes.is_empty());
}

fn check_failure_prefix(base: &TestOwner) -> usize {
    let mut reference = base.clone();
    execute_2bc68(&mut reference, [DESCRIPTOR, 0xFFFF_FFFF, 4, 1]).unwrap();
    let expected = reference.events;
    for index in 0..expected.len() {
        let mut owner = base.clone();
        owner.fail_at = Some(index);
        assert!(
            execute_2bc68(&mut owner, [DESCRIPTOR, 0xFFFF_FFFF, 4, 1]).is_err(),
            "operation {index} unexpectedly succeeded"
        );
        assert_eq!(owner.events, expected[..=index], "attempted prefix {index}");
        let completed: Vec<Event> = expected[..index]
            .iter()
            .copied()
            .filter(|event| matches!(event, Event::Write(..)))
            .collect();
        assert_eq!(
            owner.completed_writes, completed,
            "completed writes {index}"
        );
    }
    expected.len()
}

#[test]
fn every_full_route_read_write_and_masked_failure_preserves_exact_prefix() {
    let mut owner = base_owner();
    owner.put(gp(0xB08), 4, 1);
    owner.put(gp(0xB0C), 4, 2);
    owner.put(gp(0xB10), 4, 3);
    owner.put(gp(0xB14), 4, 4);
    owner.put(gp(0xB18), 4, 5);
    owner.put(gp(0xB1C), 4, 1);
    owner.put(gp(0xB20), 4, 20);
    owner.put(gp(0xB24), 4, 22);
    let rotation = 0x000A_0000;
    owner.put(gp(0xB28), 4, rotation);
    owner.put(gp(0xB2C), 4, 0);
    owner.put(0x0007_18F8, 2, 0x8000);
    owner.put(0x0007_18F8 + 0x800, 2, 0x7FFF);
    let count = check_failure_prefix(&owner);
    assert_eq!(count, 156, "full-route operation coverage changed");
}
