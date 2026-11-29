#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_hud_init::{
    Call, GenericOwner, execute_2c7a0, execute_2c7c8, execute_2c714,
};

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
                "injected read {pc:05X}/{address:05X}/{width}"
            )));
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
                "injected write {pc:05X}/{address:05X}/{width}"
            )));
        }
        self.put(address, width, value);
        self.completed_writes.push(w(pc, address, width, value));
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<(), ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!(
                "injected call {:05X}",
                call.pc()
            )));
        }
        Ok(())
    }
}

fn loop_events() -> Vec<Event> {
    let mut events = Vec::new();
    for index in 0..11u32 {
        events.push(w(0x2C774, 0x7D480 + index * 2, 2, 0x50));
        events.push(w(0x2C788, 0x7D4B0 + index, 1, 0x10));
        events.push(w(0x2C794, 0x7D4BC + index, 1, 0));
    }
    events
}

fn initialized(health: u32) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put(0x84A7C, 4, health);
    owner.put(0x84850, 4, 0x1122_3344);
    owner.put(0x84500, 1, 0x80);
    owner.put(0x84860, 4, 0xA0B0_C0D0);
    owner.put(0x84722, 1, 0x80);
    owner
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn raw_us_gam_anchors_cover_every_distinct_operation() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x2C714, 0x1080_000C),
        (0x2C718, 0x2402_0010),
        (0x2C720, 0x8C42_E378),
        (0x2C734, 0x8C42_F794),
        (0x2C748, 0xA780_0B42),
        (0x2C74C, 0xA382_0B44),
        (0x2C774, 0xA4A9_0000),
        (0x2C788, 0xA047_0000),
        (0x2C794, 0xA060_0000),
        (0x2C7A4, 0x9042_4722),
        (0x2C7AC, 0xAF83_0B50),
        (0x2C7BC, 0xAF80_0B50),
        (0x2C7D0, 0x0C00_AEF9),
        (0x2C7D8, 0x0C00_AF02),
        (0x2C7E0, 0x0C00_AF0D),
        (0x2C7E8, 0x0C00_AF17),
        (0x2C7F8, 0x8E04_1B3C),
        (0x2C800, 0x0481_0002),
        (0x2C804, 0x3403_8000),
        (0x2C80C, 0x0064_102A),
        (0x2C818, 0x0060_2021),
        (0x2C81C, 0x0064_1823),
        (0x2C820, 0x0003_1040),
        (0x2C824, 0x0043_1021),
        (0x2C828, 0x0002_1080),
        (0x2C82C, 0x0043_1021),
        (0x2C830, 0x0002_1080),
        (0x2C834, 0x0441_0002),
        (0x2C83C, 0x2442_7FFF),
        (0x2C840, 0x0002_13C3),
        (0x2C844, 0x2442_0001),
        (0x2C848, 0xA382_0B40),
        (0x2C854, 0xAC22_E45C),
        (0x2C88C, 0xAC22_DC6C),
        (0x2C890, 0x0C00_B1C5),
        (0x2C898, 0x8E03_1910),
        (0x2C8DC, 0x8202_15C0),
        (0x2C8E0, 0x8E03_1920),
        (0x2C8E4, 0x0002_1300),
        (0x2C8E8, 0xAF82_0B4C),
        (0x2C8EC, 0xAF83_0B48),
        (0x2C8F0, 0x0C00_B1E8),
        (0x2C904, 0xAC20_F714),
        (0x2C90C, 0xAC20_E538),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw US.GAM word {pc:05X}");
    }
}

#[test]
fn helper_2c714_covers_all_four_argument_and_gate_branches() {
    let cases: &[(u32, u32, u32, Vec<Event>)] = &[
        (0, 0, 0, vec![]),
        (1, 1, 0, vec![r(0x2C720, 0x7E378, 4)]),
        (
            1,
            0,
            1,
            vec![r(0x2C720, 0x7E378, 4), r(0x2C734, 0x7F794, 4)],
        ),
        (
            1,
            0,
            0,
            vec![r(0x2C720, 0x7E378, 4), r(0x2C734, 0x7F794, 4)],
        ),
    ];
    for (case, (argument, first, second, prefix)) in cases.iter().enumerate() {
        let mut owner = TestOwner::default();
        owner.put(0x7E378, 4, *first);
        owner.put(0x7F794, 4, *second);
        execute_2c714(&mut owner, *argument).unwrap();
        let mut expected = prefix.clone();
        if case == 0 || case == 3 {
            expected.push(w(0x2C748, 0x7D45A, 2, 0));
            expected.push(w(0x2C74C, 0x7D45C, 1, 0x10));
        }
        expected.extend(loop_events());
        assert_eq!(owner.events, expected, "branch case {case}");
    }
}

#[test]
fn helper_2c7a0_preserves_both_display_flag_paths() {
    for (flags, extra) in [(0x7F, vec![]), (0x80, vec![w(0x2C7BC, 0x7D468, 4, 0)])] {
        let mut owner = TestOwner::default();
        owner.put(0x84722, 1, flags);
        execute_2c7a0(&mut owner).unwrap();
        let mut expected = vec![r(0x2C7A4, 0x84722, 1), w(0x2C7AC, 0x7D468, 4, 0x40)];
        expected.extend(extra);
        assert_eq!(owner.events, expected);
    }
}

#[test]
fn full_initializer_has_exact_calls_reads_writes_and_signed_load_order() {
    let mut owner = initialized(0);
    execute_2c7c8(&mut owner).unwrap();
    let mut expected = vec![
        Event::Call(Call::Call2BBE4),
        Event::Call(Call::Call2BC08),
        Event::Call(Call::Call2BC34),
        Event::Call(Call::Call2BC5C),
        r(0x2C7F8, 0x84A7C, 4),
        w(0x2C848, 0x7D458, 1, 53),
        w(0x2C854, 0x7E45C, 4, 0x1000),
        w(0x2C860, 0x7F794, 4, 0),
        w(0x2C868, 0x7E548, 4, 0),
        w(0x2C870, 0x7E378, 4, 0),
        w(0x2C878, 0x7F710, 4, 0),
        w(0x2C87C, 0x7D47C, 1, 0),
        w(0x2C880, 0x7D47D, 1, 0),
        w(0x2C884, 0x7D47E, 1, 0),
        w(0x2C88C, 0x7DC6C, 4, 0x1100),
        w(0x2C748, 0x7D45A, 2, 0),
        w(0x2C74C, 0x7D45C, 1, 0x10),
    ];
    expected.extend(loop_events());
    expected.extend([
        r(0x2C898, 0x84850, 4),
        w(0x2C8A0, 0x7D47F, 1, 1),
        w(0x2C8A8, 0x7D270, 4, 0),
        w(0x2C8AC, 0x7D274, 4, 0),
        w(0x2C8B0, 0x7D278, 4, 0),
        w(0x2C8B4, 0x7D27C, 4, 0),
        w(0x2C8B8, 0x7D280, 4, 0),
        w(0x2C8BC, 0x7D474, 2, 0),
        w(0x2C8C0, 0x7D476, 2, 0),
        w(0x2C8C4, 0x7D478, 2, 0),
        w(0x2C8C8, 0x7D47A, 2, 0),
        w(0x2C8CC, 0x7D46C, 4, 0x40),
        w(0x2C8D0, 0x7D470, 4, 0x40),
        w(0x2C8D8, 0x7E458, 4, 0x1122_3344),
        r(0x2C8DC, 0x84500, 1),
        r(0x2C8E0, 0x84860, 4),
        w(0x2C8E8, 0x7D464, 4, 0xFFF8_0000),
        w(0x2C8EC, 0x7D460, 4, 0xA0B0_C0D0),
        r(0x2C7A4, 0x84722, 1),
        w(0x2C7AC, 0x7D468, 4, 0x40),
        w(0x2C7BC, 0x7D468, 4, 0),
        w(0x2C904, 0x7F714, 4, 0),
        w(0x2C90C, 0x7E538, 4, 0),
    ]);
    assert_eq!(owner.events, expected);
    assert_eq!(owner.get(0x7E45C, 4), 0x1000);
    assert_eq!(owner.get(0x7D464, 4), 0xFFF8_0000);
    assert_eq!(owner.get(0x7D468, 4), 0);
    assert_eq!(owner.get(0x7D494, 2), 0x50);
    assert_eq!(owner.get(0x7D4BA, 1), 0x10);
    assert_eq!(owner.get(0x7D4C6, 1), 0);
}

#[test]
fn health_clamp_wrapping_and_signed_division_match_boundaries() {
    for health in [i32::MIN, -1, 0, 1, 0x4000, 0x7FFF, 0x8000, 0x8001, i32::MAX] {
        let mut owner = initialized(health as u32);
        execute_2c7c8(&mut owner).unwrap();
        let clamped = i64::from(health.clamp(0, 0x8000));
        let expected = ((0x8000i64 - clamped) * 52 / 0x8000 + 1) as u32;
        assert_eq!(owner.get(0x7D458, 1), expected, "health {health}");
    }
}

#[test]
fn each_of_four_leading_call_failures_preserves_exact_prefix() {
    for fail_at in 0..4 {
        let mut owner = initialized(0);
        owner.fail_at = Some(fail_at);
        assert!(execute_2c7c8(&mut owner).is_err());
        let calls = [
            Event::Call(Call::Call2BBE4),
            Event::Call(Call::Call2BC08),
            Event::Call(Call::Call2BC34),
            Event::Call(Call::Call2BC5C),
        ];
        assert_eq!(owner.events, calls[..=fail_at]);
        assert!(owner.completed_writes.is_empty());
    }
}

#[test]
fn every_read_write_and_nested_failure_stops_before_later_source_effects() {
    let mut baseline = initialized(0);
    execute_2c7c8(&mut baseline).unwrap();
    for fail_at in 0..baseline.events.len() {
        let mut owner = initialized(0);
        owner.fail_at = Some(fail_at);
        assert!(execute_2c7c8(&mut owner).is_err(), "operation {fail_at}");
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

#[test]
fn failed_byte_store_retains_completed_halfword_and_untouched_neighbors() {
    let mut baseline = initialized(0);
    execute_2c7c8(&mut baseline).unwrap();
    let fail_at = baseline
        .events
        .iter()
        .position(|event| *event == w(0x2C74C, 0x7D45C, 1, 0x10))
        .unwrap();
    let mut owner = initialized(0);
    owner.put(0x7D45A, 2, 0xAABB);
    owner.put(0x7D45C, 1, 0xCC);
    owner.put(0x7D480, 2, 0xDDEE);
    owner.fail_at = Some(fail_at);
    assert!(execute_2c7c8(&mut owner).is_err());
    assert_eq!(owner.get(0x7D45A, 2), 0);
    assert_eq!(owner.get(0x7D45C, 1), 0xCC);
    assert_eq!(owner.get(0x7D480, 2), 0xDDEE);
}

#[test]
fn malformed_missing_health_halfword_fails_before_any_store() {
    let mut owner = initialized(0);
    owner.bytes.remove(&0x84A7E);
    owner.bytes.remove(&0x84A7F);
    assert!(execute_2c7c8(&mut owner).is_err());
    assert_eq!(owner.events.len(), 5);
    assert_eq!(owner.events[4], r(0x2C7F8, 0x84A7C, 4));
    assert!(owner.completed_writes.is_empty());
}
