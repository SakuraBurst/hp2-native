#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::VecDeque;

use hp2_potter_actors::{ActorError, engine_globals::Globals};

use hp2_potter_actors::startup_ui_counters;

use startup_ui_counters::{Call, Owner, execute_2fbb0, execute_2fd98};

const COUNTER: u32 = 0x0007_DC68;
const TICKS: u32 = 0x0007_FBF8;
const GATE: u32 = 0x0007_E148;
const DELAY: u32 = 0x0008_0224;
const PAUSE: u32 = 0x0007_DBD0;
const CURRENT: u32 = 0x0007_DBB8;
const ENABLED: u32 = 0x0007_E548;
const DB58: u32 = 0x0007_DB58;
const GP_908: u32 = 0x0007_D220;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(Call),
}

#[derive(Default)]
struct TestOwner {
    globals: Globals,
    events: Vec<Event>,
    results: VecDeque<u32>,
    fail_call_pc: Option<u32>,
    call_hook: Option<fn(&mut Self, Call)>,
    write_hook: Option<fn(&mut Self, u32)>,
}

impl TestOwner {
    fn put32(&mut self, address: u32, value: u32) {
        self.globals.insert(address, value);
    }

    fn put8(&mut self, address: u32, value: u8) {
        self.globals.write(0, address, 1, u32::from(value)).unwrap();
    }

    fn get32(&self, address: u32) -> u32 {
        self.globals.read(0, address, 4).unwrap()
    }

    fn get8(&self, address: u32) -> u8 {
        self.globals.read(0, address, 1).unwrap() as u8
    }

    fn calls(&self) -> Vec<Call> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Call(call) => Some(*call),
                _ => None,
            })
            .collect()
    }

    fn has_read(&self, pc: u32) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, Event::Read(at, ..) if *at == pc))
    }
}

impl Owner for TestOwner {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.events.push(Event::Read(pc, address, 1));
        self.globals.read(pc, address, 1).map(|value| value as u8)
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.events.push(Event::Read(pc, address, 4));
        self.globals.read(pc, address, 4)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.globals.write(pc, address, width, value)?;
        self.events.push(Event::Write(pc, address, width, value));
        if let Some(hook) = self.write_hook {
            hook(self, pc);
        }
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.events.push(Event::Call(call));
        if let Some(hook) = self.call_hook {
            hook(self, call);
        }
        if self.fail_call_pc == Some(call.pc()) {
            return Err(ActorError::Range(format!(
                "injected call failure {:05X}",
                call.pc()
            )));
        }
        self.results.pop_front().ok_or_else(|| {
            ActorError::Range(format!("no explicit call result at {:05X}", call.pc()))
        })
    }
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn counter_owner(counter: u32, gate: u32) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put32(COUNTER, counter);
    owner.put32(GATE, gate);
    owner
}

fn delay_owner(delay: u8, pause: u32, state: u32) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put8(DELAY, delay);
    owner.put32(PAUSE, pause);
    owner.put32(CURRENT, state);
    owner
}

fn mutate_counter_after_first_call(owner: &mut TestOwner, call: Call) {
    if call.pc() == 0x2FE64 {
        owner.put32(COUNTER, 0x2222);
    }
}

fn mutate_counter_after_stores(owner: &mut TestOwner, pc: u32) {
    match pc {
        0x2FDF8 => owner.put32(COUNTER, 31),
        0x2FE18 => owner.put32(COUNTER, 100),
        _ => {}
    }
}

#[test]
fn raw_instruction_anchors_including_actual_gp_match_immutable_us_gam() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x2FDAC, 0x8C42_DC68),
        (0x2FDB4, 0x1840_003B),
        (0x2FDB8, 0x2442_FFFC),
        (0x2FDC0, 0xAC22_DC68),
        (0x2FDC4, 0x0441_001E),
        (0x2FDD0, 0xAC20_DC68),
        (0x2FDE0, 0x8C42_FBF8),
        (0x2FDE8, 0x2C42_0005),
        (0x2FDF8, 0xAC22_DC68),
        (0x2FE00, 0x8C63_DC68),
        (0x2FE08, 0x2862_0020),
        (0x2FE10, 0x2462_0004),
        (0x2FE18, 0xAC22_DC68),
        (0x2FE20, 0x8C42_DC68),
        (0x2FE28, 0x2842_0021),
        (0x2FE3C, 0xAC22_DC68),
        (0x2FE44, 0x2406_0200),
        (0x2FE4C, 0x8CE7_DC68),
        (0x2FE54, 0xAFA0_0010),
        (0x2FE58, 0xAFA0_0014),
        (0x2FE5C, 0xAFA0_0018),
        (0x2FE60, 0xAFB0_001C),
        (0x2FE64, 0x0C00_B172),
        (0x2FE68, 0x0207_3804),
        (0x2FE70, 0x8C63_E148),
        (0x2FE74, 0x2402_00FF),
        (0x2FE78, 0x1462_000A),
        (0x2FE84, 0x8CA5_DC68),
        (0x2FE9C, 0x0C00_B172),
        (0x2FEA0, 0x00A0_3821),
        (0x2FBB4, 0x9042_0224),
        (0x2FBC4, 0x2442_FFFF),
        (0x2FBCC, 0xA022_0224),
        (0x2FBD4, 0x8C42_DBD0),
        (0x2FBE8, 0xA022_0224),
        (0x2FBF0, 0x8C63_DBB8),
        (0x2FBF8, 0x1462_001C),
        (0x2FC04, 0x8C42_E548),
        (0x2FC18, 0x8C42_DB58),
        (0x2FC20, 0x1440_0011),
        (0x2FC2C, 0x9042_0224),
        (0x2FC3C, 0x8F82_0908),
        (0x2FC44, 0x1040_0005),
        (0x2FC48, 0x2402_0001),
        (0x2FC4C, 0x0C00_BE82),
        (0x2FC50, 0x2404_007F),
        (0x2FC5C, 0xAF82_0908),
        (0x2FC68, 0xAF80_0908),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw word {pc:05X}");
    }
}

#[test]
fn zero_argument_signed_early_exit_preserves_wrapping_delay_slot_without_stores() {
    for (initial, expected) in [(0, 0xFFFF_FFFC), (0x8000_0000, 0x7FFF_FFFC)] {
        let mut owner = counter_owner(initial, 0xFF);
        assert_eq!(execute_2fd98(&mut owner, 0).unwrap(), expected);
        assert_eq!(owner.get32(COUNTER), initial);
        assert_eq!(owner.events, [Event::Read(0x2FDAC, COUNTER, 4)]);
        assert!(!owner.has_read(0x2FDE0));
        assert!(!owner.has_read(0x2FE70));
    }
}

#[test]
fn zero_argument_negative_subtraction_skips_the_zero_store() {
    let mut owner = counter_owner(1, 0);
    owner.results.push_back(0x1234_5678);
    assert_eq!(execute_2fd98(&mut owner, 0).unwrap(), 0xFF);
    assert_eq!(owner.get32(COUNTER), 0xFFFF_FFFD);
    assert_eq!(
        owner.events[..3],
        [
            Event::Read(0x2FDAC, COUNTER, 4),
            Event::Write(0x2FDC0, COUNTER, 4, 0xFFFF_FFFD),
            Event::Read(0x2FE4C, COUNTER, 4),
        ]
    );
    assert!(!owner.events.contains(&Event::Write(0x2FDD0, COUNTER, 4, 0)));
}

#[test]
fn nonzero_path_uses_unsigned_tick_gate_and_signed_counter_clamps() {
    let mut saturated = counter_owner(31, 0);
    saturated.put32(TICKS, u32::MAX);
    saturated.results.push_back(7);
    assert_eq!(execute_2fd98(&mut saturated, 1).unwrap(), 0xFF);
    assert_eq!(saturated.get32(COUNTER), 32);
    assert!(
        saturated
            .events
            .contains(&Event::Write(0x2FE18, COUNTER, 4, 35))
    );
    assert!(
        saturated
            .events
            .contains(&Event::Write(0x2FE3C, COUNTER, 4, 32))
    );
    assert!(
        !saturated
            .events
            .contains(&Event::Write(0x2FDF8, COUNTER, 4, 32))
    );

    let mut delayed = counter_owner(100, 0);
    delayed.put32(TICKS, 4);
    delayed.results.push_back(8);
    assert_eq!(execute_2fd98(&mut delayed, 9).unwrap(), 0xFF);
    assert_eq!(delayed.get32(COUNTER), 32);
    assert!(
        delayed
            .events
            .contains(&Event::Write(0x2FDF8, COUNTER, 4, 32))
    );
    assert!(!delayed.has_read(0x2FDAC));
}

#[test]
fn signed_increment_wraps_and_first_call_shifts_the_actual_reloaded_word() {
    let mut owner = counter_owner(0x8000_0000, 0);
    owner.put32(TICKS, 5);
    owner.results.push_back(0x55);
    assert_eq!(execute_2fd98(&mut owner, 1).unwrap(), 0xFF);
    assert!(
        owner
            .events
            .contains(&Event::Write(0x2FE18, COUNTER, 4, 0x8000_0004))
    );
    assert_eq!(
        owner.calls(),
        [Call::Call2C5C8 {
            pc: 0x2FE64,
            args: [0, 240, 512, 8, 0, 0, 0, 1],
        }]
    );
}

#[test]
fn rectangle_arguments_gate_and_return_values_are_exact() {
    let mut first_only = counter_owner(0x1234_567C, 0xFE);
    first_only.results.push_back(0xAABB_CCDD);
    assert_eq!(execute_2fd98(&mut first_only, 0).unwrap(), 0xFF);
    assert_eq!(
        first_only.calls(),
        [Call::Call2C5C8 {
            pc: 0x2FE64,
            args: [0, 240, 512, 0, 0, 0, 0, 1],
        }]
    );
    assert!(!first_only.has_read(0x2FE84));

    let mut both = counter_owner(8, 0xFF);
    both.call_hook = Some(mutate_counter_after_first_call);
    both.results.extend([0x1111, 0x2222_3333]);
    assert_eq!(execute_2fd98(&mut both, 0).unwrap(), 0x2222_3333);
    assert_eq!(
        both.calls(),
        [
            Call::Call2C5C8 {
                pc: 0x2FE64,
                args: [0, 240, 512, 0, 0, 0, 0, 1],
            },
            Call::Call2C5C8 {
                pc: 0x2FE9C,
                args: [0, 0x2222, 512, 0x2222, 0, 0, 0, 1],
            },
        ]
    );
}

#[test]
fn caller_mutated_counter_is_reloaded_after_every_store() {
    let mut owner = counter_owner(100, 0);
    owner.put32(TICKS, 0);
    owner.write_hook = Some(mutate_counter_after_stores);
    owner.results.push_back(0);
    execute_2fd98(&mut owner, 1).unwrap();
    assert_eq!(
        owner
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Write(pc, COUNTER, 4, value) => Some((*pc, *value)),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [(0x2FDF8, 32), (0x2FE18, 35), (0x2FE3C, 32)]
    );
}

#[test]
fn each_rectangle_call_failure_preserves_only_its_completed_prefix() {
    let mut first = counter_owner(8, 0xFF);
    first.fail_call_pc = Some(0x2FE64);
    assert!(execute_2fd98(&mut first, 0).is_err());
    assert_eq!(first.get32(COUNTER), 0);
    assert!(!first.has_read(0x2FE70));
    assert_eq!(first.calls().len(), 1);

    let mut second = counter_owner(8, 0xFF);
    second.results.push_back(0x1234);
    second.fail_call_pc = Some(0x2FE9C);
    assert!(execute_2fd98(&mut second, 0).is_err());
    assert_eq!(second.get32(COUNTER), 0);
    assert!(second.has_read(0x2FE70));
    assert!(second.has_read(0x2FE84));
    assert_eq!(second.calls().len(), 2);
}

#[test]
fn missing_reached_gate_is_not_replaced_with_success_but_unreached_inputs_stay_unknown() {
    let mut owner = TestOwner::default();
    owner.put32(COUNTER, 8);
    owner.results.push_back(0x7777);
    let error = execute_2fd98(&mut owner, 0).unwrap_err();
    assert!(error.to_string().contains("engine global missing byte"));
    assert_eq!(owner.get32(COUNTER), 0);
    assert_eq!(owner.calls().len(), 1);
}

#[test]
fn pause_overwrites_the_decremented_delay_before_state_gate() {
    let mut owner = delay_owner(3, 7, 3);
    assert_eq!(execute_2fbb0(&mut owner).unwrap(), 2);
    assert_eq!(owner.get8(DELAY), 2);
    assert_eq!(
        owner.events,
        [
            Event::Read(0x2FBB4, DELAY, 1),
            Event::Write(0x2FBCC, DELAY, 1, 2),
            Event::Read(0x2FBD4, PAUSE, 4),
            Event::Write(0x2FBE8, DELAY, 1, 2),
            Event::Read(0x2FBF0, CURRENT, 4),
        ]
    );
    assert!(!owner.has_read(0x2FC04));
}

#[test]
fn disabled_state_two_stops_before_db58_with_actual_zero_result() {
    let mut owner = delay_owner(0, 0, 2);
    owner.put32(ENABLED, 0);
    assert_eq!(execute_2fbb0(&mut owner).unwrap(), 0);
    assert!(!owner.has_read(0x2FC18));
    assert!(!owner.has_read(0x2FC2C));
}

#[test]
fn nonzero_db58_clears_actual_gp_908_and_preserves_v0() {
    let mut owner = delay_owner(0, 0, 2);
    owner.put32(ENABLED, 1);
    owner.put32(DB58, 0xDEAD_BEEF);
    owner.put32(GP_908, 0x1234_5678);
    assert_eq!(execute_2fbb0(&mut owner).unwrap(), 0xDEAD_BEEF);
    assert_eq!(owner.get32(GP_908), 0);
    assert!(owner.events.contains(&Event::Write(0x2FC68, GP_908, 4, 0)));
    assert!(!owner.has_read(0x2FC2C));
    assert!(!owner.has_read(0x2FC3C));
}

#[test]
fn zero_db58_reloads_decremented_delay_before_gp_read() {
    let mut owner = delay_owner(4, 0, 2);
    owner.put32(ENABLED, 1);
    owner.put32(DB58, 0);
    assert_eq!(execute_2fbb0(&mut owner).unwrap(), 3);
    assert_eq!(owner.get8(DELAY), 3);
    assert!(!owner.has_read(0x2FC3C));
}

#[test]
fn sequential_zero_delay_calls_set_the_latch_then_invoke_the_typed_service() {
    let mut owner = delay_owner(0, 0, 2);
    owner.put32(ENABLED, 1);
    owner.put32(DB58, 0);
    owner.put32(GP_908, 0);
    assert_eq!(execute_2fbb0(&mut owner).unwrap(), 1);
    assert_eq!(owner.get32(GP_908), 1);
    assert!(owner.events.contains(&Event::Write(0x2FC5C, GP_908, 4, 1)));
    assert!(owner.calls().is_empty());

    owner.results.push_back(0xCAFE_BABE);
    assert_eq!(execute_2fbb0(&mut owner).unwrap(), 0xCAFE_BABE);
    assert_eq!(owner.get32(GP_908), 1);
    assert_eq!(
        owner.calls(),
        [Call::Call2FA08 {
            pc: 0x2FC4C,
            value: 127,
        }]
    );
}

#[test]
fn service_call_failure_preserves_the_previously_set_latch() {
    let mut owner = delay_owner(0, 0, 2);
    owner.put32(ENABLED, 1);
    owner.put32(DB58, 0);
    owner.put32(GP_908, 0);
    owner.fail_call_pc = Some(0x2FC4C);
    assert_eq!(execute_2fbb0(&mut owner).unwrap(), 1);
    assert!(execute_2fbb0(&mut owner).is_err());
    assert_eq!(owner.get8(DELAY), 0);
    assert_eq!(owner.get32(GP_908), 1);
    assert!(!owner.events.contains(&Event::Write(0x2FBE8, DELAY, 1, 2)));
    assert_eq!(owner.calls().len(), 1);
}

#[test]
fn fixture_rejects_unaligned_and_unknown_reads_instead_of_inventing_bytes() {
    let mut owner = TestOwner::default();
    assert!(owner.read32(0x1234, 0x1002).is_err());
    assert!(owner.read8(0x1238, 0x1001).is_err());
    assert!(owner.events.contains(&Event::Read(0x1234, 0x1002, 4)));
    assert!(owner.events.contains(&Event::Read(0x1238, 0x1001, 1)));
}
