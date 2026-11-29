#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use hp2_potter_actors::ActorError;

mod effect_nodes {
    pub use hp2_potter_actors::effect_nodes::Store;
}

#[path = "../src/startup_outer_leaves.rs"]
mod startup_outer_leaves;

use effect_nodes::Store;
use startup_outer_leaves::{
    Call, Engine, execute_13af4, execute_28cfc, execute_29334, execute_59684,
};

const CURRENT: u32 = 0x0008_03F0;
const SAVED: u32 = 0x0008_4AFC;
const TABLE: u32 = 0x0007_D0B0;
const PROGRESS: u32 = 0x0008_4A98;
const FLAGS: u32 = 0x0008_4710;
const RESET_FLAG: u32 = 0x0008_4720;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(Store),
    Call(Call),
}

#[derive(Default)]
struct GenericEngine {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    fail_writes: BTreeSet<(u32, u32, u8)>,
    fail_call: Option<Call>,
}

impl GenericEngine {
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
        u16::from_le_bytes([
            self.bytes.get(&address).copied().unwrap(),
            self.bytes.get(&address.wrapping_add(1)).copied().unwrap(),
        ])
    }

    fn get32(&self, address: u32) -> u32 {
        u32::from_le_bytes([
            self.bytes.get(&address).copied().unwrap(),
            self.bytes.get(&address.wrapping_add(1)).copied().unwrap(),
            self.bytes.get(&address.wrapping_add(2)).copied().unwrap(),
            self.bytes.get(&address.wrapping_add(3)).copied().unwrap(),
        ])
    }

    fn reads(&self) -> Vec<Event> {
        self.events
            .iter()
            .filter(|event| matches!(event, Event::Read(..)))
            .copied()
            .collect()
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
}

impl Engine for GenericEngine {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.events.push(Event::Read(pc, address, 1));
        self.bytes.get(&address).copied().ok_or_else(|| {
            ActorError::Range(format!("missing read8 at {pc:05X} from {address:05X}"))
        })
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.events.push(Event::Read(pc, address, 2));
        let mut bytes = [0; 2];
        for (index, byte) in bytes.iter_mut().enumerate() {
            let at = address.wrapping_add(index as u32);
            *byte = self.bytes.get(&at).copied().ok_or_else(|| {
                ActorError::Range(format!("missing read16 at {pc:05X} from {address:05X}"))
            })?;
        }
        Ok(u16::from_le_bytes(bytes))
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.events.push(Event::Read(pc, address, 4));
        let mut bytes = [0; 4];
        for (index, byte) in bytes.iter_mut().enumerate() {
            let at = address.wrapping_add(index as u32);
            *byte = self.bytes.get(&at).copied().ok_or_else(|| {
                ActorError::Range(format!("missing read32 at {pc:05X} from {address:05X}"))
            })?;
        }
        Ok(u32::from_le_bytes(bytes))
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if self.fail_writes.contains(&(pc, address, width)) {
            return Err(ActorError::Range(format!(
                "injected write failure at {pc:05X}/{address:05X}/{width}"
            )));
        }
        let store = Store {
            pc,
            address,
            width,
            value,
        };
        for index in 0..u32::from(width) {
            let byte = value.wrapping_shr(index.wrapping_mul(8)) as u8;
            self.bytes.insert(address.wrapping_add(index), byte);
        }
        self.events.push(Event::Write(store));
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<(), ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_call == Some(call) {
            return Err(ActorError::Range(format!(
                "injected call failure at {:05X}",
                call.pc()
            )));
        }
        Ok(())
    }
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn store(pc: u32, address: u32, width: u8, value: u32) -> Store {
    Store {
        pc,
        address,
        width,
        value,
    }
}

fn run_13af4(engine: &mut GenericEngine) -> (Result<(), ActorError>, Vec<Store>) {
    let mut stores = Vec::new();
    let result = execute_13af4(engine, |store| stores.push(store));
    (result, stores)
}

fn run_29334(engine: &mut GenericEngine) -> (Result<(), ActorError>, Vec<Store>) {
    let mut stores = Vec::new();
    let result = execute_29334(engine, |store| stores.push(store));
    (result, stores)
}

fn selection_engine(previous: i16) -> GenericEngine {
    let mut engine = GenericEngine::default();
    engine.put16(CURRENT, previous as u16);
    engine.put(RESET_FLAG, 0);
    engine
}

fn direct_selection(previous: i16, high: u8, low: u8) -> GenericEngine {
    let mut engine = selection_engine(previous);
    let next = i32::from(previous).wrapping_add(1) as u32;
    let record = TABLE.wrapping_add(next.wrapping_mul(3));
    let progress = PROGRESS.wrapping_add(u32::from(high) * 10 + u32::from(low));
    engine.put(record, high);
    engine.put(record.wrapping_add(1), low);
    engine.put(record.wrapping_add(2), 0);
    engine.put(progress, 1);
    engine
}

#[test]
fn raw_all_four_helpers_match_immutable_us_gam() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    let functions: &[(u32, &[u32])] = &[
        (
            0x13AF4,
            &[
                0x8F83_1698,
                0x8F84_15FC,
                0x0003_1027,
                0x0044_1024,
                0xAF82_16A4,
                0x0004_1027,
                0x0062_1824,
                0xAF83_16A0,
                0xAF84_1698,
                0x03E0_0008,
                0x0000_0000,
            ],
        ),
        (
            0x29334,
            &[
                0x3C02_0008,
                0x2446_2F40,
                0x3C03_0008,
                0x8463_03F0,
                0x90C2_17E0,
                0x0000_0000,
                0x3042_0040,
                0x1040_0006,
                0x2464_0001,
                0x2402_FFFF,
                0x3C01_0008,
                0xA422_03F0,
                0x03E0_0008,
                0xA4C2_1BBC,
                0x2882_0032,
                0x1040_0020,
                0x0004_1040,
                0x3C03_0008,
                0x2463_D0B0,
                0x0044_1021,
                0x0043_2821,
                0x90A3_0000,
                0x0000_0000,
                0x0003_1080,
                0x0043_1021,
                0x90A3_0001,
                0x0002_1040,
                0x0062_1821,
                0x0066_1821,
                0x9062_1B58,
                0x0000_0000,
                0x1040_0010,
                0x0000_0000,
                0x90A3_0002,
                0x0000_0000,
                0x3062_00FF,
                0x1040_0008,
                0x0002_10C2,
                0x0046_1021,
                0x9042_17D0,
                0x3063_0007,
                0x0062_1007,
                0x3042_0001,
                0x1040_0004,
                0x0000_0000,
                0x3C01_0008,
                0xA424_03F0,
                0xA4C4_1BBC,
                0x03E0_0008,
                0x0000_0000,
            ],
        ),
        (
            0x28CFC,
            &[
                0x27BD_FFE8,
                0x3C03_0008,
                0x8C63_DBB8,
                0x2402_0002,
                0x1462_0017,
                0xAFBF_0010,
                0x3C02_0008,
                0x8C42_DBD0,
                0x0000_0000,
                0x1443_0012,
                0x0000_0000,
                0x0C00_D7B2,
                0x0000_0000,
                0x3C02_0008,
                0x9042_DC08,
                0x0000_0000,
                0x1040_0005,
                0x2404_0001,
                0x2405_00D0,
                0x2406_0058,
                0x0C00_D292,
                0x2407_0080,
                0x0C00_9B03,
                0x0000_0000,
                0x2404_00FF,
                0x0080_2821,
                0x0C00_A57F,
                0x0080_3021,
                0x8FBF_0010,
                0x0000_0000,
                0x03E0_0008,
                0x27BD_0018,
            ],
        ),
        (
            0x59684,
            &[
                0x27BD_FFE8,
                0x3C04_0008,
                0x2484_E558,
                0xAFBF_0010,
                0x0C01_6418,
                0x0000_0000,
                0x3C04_0008,
                0x2484_EBCC,
                0x0C01_6418,
                0x0000_0000,
                0x8FBF_0010,
                0x0000_0000,
                0x03E0_0008,
                0x27BD_0018,
            ],
        ),
    ];
    let mut count = 0;
    for (base, words) in functions {
        for (index, expected) in words.iter().enumerate() {
            let pc = base + 4 * index as u32;
            assert_eq!(raw_word(&bytes, pc), *expected, "PC {pc:05X}");
            count += 1;
        }
    }
    assert_eq!(count, 107);
}

#[test]
fn edge_helper_uses_confirmed_gp_addresses_and_full_word_bitwise_operations() {
    let mut engine = GenericEngine::default();
    engine.put32(0x7DFB0, 0xF0F0_00FF);
    engine.put32(0x7DF14, 0x0FF0_F00F);
    engine.put32(0x7DFBC, 0xDEAD_BEEF);
    engine.put32(0x7DFB8, 0x1234_5678);
    let (result, stores) = run_13af4(&mut engine);
    result.unwrap();
    assert_eq!(
        stores,
        [
            store(0x13B04, 0x7DFBC, 4, 0x0F00_F000),
            store(0x13B10, 0x7DFB8, 4, 0xF000_00F0),
            store(0x13B14, 0x7DFB0, 4, 0x0FF0_F00F),
        ]
    );
    assert_eq!(engine.get32(0x7DFBC), 0x0F00_F000);
    assert_eq!(engine.get32(0x7DFB8), 0xF000_00F0);
    assert_eq!(engine.get32(0x7DFB0), 0x0FF0_F00F);
    assert_eq!(
        engine.reads(),
        [
            Event::Read(0x13AF4, 0x7DFB0, 4),
            Event::Read(0x13AF8, 0x7DF14, 4)
        ]
    );
}

#[test]
fn edge_helper_read_and_every_write_failure_preserve_exact_completed_prefix() {
    let mut missing = GenericEngine::default();
    missing.put32(0x7DFB0, 1);
    assert!(run_13af4(&mut missing).0.is_err());
    assert!(
        missing
            .events
            .iter()
            .all(|event| !matches!(event, Event::Write(_)))
    );

    let expected = [
        store(0x13B04, 0x7DFBC, 4, 2),
        store(0x13B10, 0x7DFB8, 4, 0),
        store(0x13B14, 0x7DFB0, 4, 6),
    ];
    for (index, failing) in expected.iter().enumerate() {
        let mut engine = GenericEngine::default();
        engine.put32(0x7DFB0, 4);
        engine.put32(0x7DF14, 6);
        engine.put32(0x7DFBC, 0xAAAA_AAAA);
        engine.put32(0x7DFB8, 0xBBBB_BBBB);
        engine
            .fail_writes
            .insert((failing.pc, failing.address, failing.width));
        let (result, stores) = run_13af4(&mut engine);
        assert!(result.is_err());
        assert_eq!(stores, expected[..index]);
        assert_eq!(engine.get32(0x7DFB0), 4);
        if index == 0 {
            assert_eq!(engine.get32(0x7DFBC), 0xAAAA_AAAA);
        }
    }
}

#[test]
fn reset_and_signed_limit_branches_do_not_touch_selection_table() {
    let mut reset = selection_engine(23);
    reset.put(RESET_FLAG, 0x40);
    reset.put16(SAVED, 0x1234);
    let (result, stores) = run_29334(&mut reset);
    result.unwrap();
    assert_eq!(
        stores,
        [
            store(0x29360, CURRENT, 2, 0xFFFF),
            store(0x29368, SAVED, 2, 0xFFFF),
        ]
    );
    assert_eq!(reset.get16(CURRENT), 0xFFFF);
    assert_eq!(reset.get16(SAVED), 0xFFFF);
    assert_eq!(reset.reads().len(), 2);

    for previous in [49, 50, i16::MAX] {
        let mut engine = selection_engine(previous);
        let (result, stores) = run_29334(&mut engine);
        result.unwrap();
        assert!(stores.is_empty());
        assert_eq!(engine.get16(CURRENT), previous as u16);
        assert_eq!(engine.reads().len(), 2);
    }
}

#[test]
fn actual_resource_record_drives_direct_advance_with_progress_from_engine() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    let mut engine = selection_engine(-1);
    for index in 0..150u32 {
        engine.put(TABLE + index, bytes[(TABLE + index - 0xF800) as usize]);
    }
    assert_eq!((engine.bytes[&TABLE], engine.bytes[&(TABLE + 1)]), (2, 1));
    engine.put(PROGRESS + 21, 1);
    let (result, stores) = run_29334(&mut engine);
    result.unwrap();
    assert_eq!(
        stores,
        [store(0x293EC, CURRENT, 2, 0), store(0x293F0, SAVED, 2, 0)]
    );
    assert!(engine.events.contains(&Event::Read(0x29388, TABLE, 1)));
    assert!(engine.events.contains(&Event::Read(0x29398, TABLE + 1, 1)));
    assert!(
        engine
            .events
            .contains(&Event::Read(0x293A8, PROGRESS + 21, 1))
    );
}

#[test]
fn negative_next_index_uses_wrapping_guest_address_without_invented_bounds() {
    let mut engine = direct_selection(-2, 0, 0);
    let (result, stores) = run_29334(&mut engine);
    result.unwrap();
    assert_eq!(engine.get16(CURRENT), 0xFFFF);
    assert_eq!(engine.get16(SAVED), 0xFFFF);
    assert_eq!(
        stores,
        [
            store(0x293EC, CURRENT, 2, 0xFFFF),
            store(0x293F0, SAVED, 2, 0xFFFF),
        ]
    );
    assert!(engine.events.contains(&Event::Read(0x29388, TABLE - 3, 1)));

    let mut missing = selection_engine(-2);
    let (result, stores) = run_29334(&mut missing);
    assert!(result.is_err());
    assert!(stores.is_empty());
    assert_eq!(
        missing.reads().last(),
        Some(&Event::Read(0x29388, TABLE - 3, 1))
    );
}

#[test]
fn progress_zero_and_gate_bit_zero_return_without_advancing() {
    let mut zero = selection_engine(0);
    zero.put(TABLE + 3, 2);
    zero.put(TABLE + 4, 3);
    zero.put(PROGRESS + 23, 0);
    let (result, stores) = run_29334(&mut zero);
    result.unwrap();
    assert!(stores.is_empty());
    assert_eq!(zero.reads().len(), 5);

    for (gate, flags, advances) in [(8, 0, false), (8, 1, true), (15, 0x80, true), (9, 1, false)] {
        let mut engine = selection_engine(0);
        engine.put(TABLE + 3, 2);
        engine.put(TABLE + 4, 3);
        engine.put(TABLE + 5, gate);
        engine.put(PROGRESS + 23, 1);
        engine.put(FLAGS + u32::from(gate >> 3), flags);
        let (result, stores) = run_29334(&mut engine);
        result.unwrap();
        assert_eq!(!stores.is_empty(), advances, "gate={gate} flags={flags}");
        assert_eq!(engine.get16(CURRENT), u16::from(advances));
        assert_eq!(engine.reads().len(), 7);
    }
}

#[test]
fn selection_read_failures_stop_before_any_store_or_later_read() {
    let mut no_current = GenericEngine::default();
    assert!(run_29334(&mut no_current).0.is_err());
    assert_eq!(no_current.reads(), [Event::Read(0x29340, CURRENT, 2)]);

    let mut no_reset = GenericEngine::default();
    no_reset.put16(CURRENT, 0);
    assert!(run_29334(&mut no_reset).0.is_err());
    assert_eq!(no_reset.reads().len(), 2);

    for missing_offset in [0, 1] {
        let mut engine = selection_engine(0);
        engine.put(TABLE + 3, 2);
        engine.put(TABLE + 4, 3);
        engine.bytes.remove(&(TABLE + 3 + missing_offset));
        let (result, stores) = run_29334(&mut engine);
        assert!(result.is_err());
        assert!(stores.is_empty());
        assert_eq!(engine.reads().len(), 3 + missing_offset as usize);
    }

    let mut no_progress = selection_engine(0);
    no_progress.put(TABLE + 3, 2);
    no_progress.put(TABLE + 4, 3);
    let (result, stores) = run_29334(&mut no_progress);
    assert!(result.is_err());
    assert!(stores.is_empty());
    assert_eq!(
        no_progress.reads().last(),
        Some(&Event::Read(0x293A8, PROGRESS + 23, 1))
    );

    let mut no_gate = selection_engine(0);
    no_gate.put(TABLE + 3, 2);
    no_gate.put(TABLE + 4, 3);
    no_gate.put(PROGRESS + 23, 1);
    let (result, stores) = run_29334(&mut no_gate);
    assert!(result.is_err());
    assert!(stores.is_empty());
    assert_eq!(
        no_gate.reads().last(),
        Some(&Event::Read(0x293B8, TABLE + 5, 1))
    );

    let mut no_flags = no_gate;
    no_flags.put(TABLE + 5, 8);
    let (result, stores) = run_29334(&mut no_flags);
    assert!(result.is_err());
    assert!(stores.is_empty());
    assert_eq!(
        no_flags.reads().last(),
        Some(&Event::Read(0x293D0, FLAGS + 1, 1))
    );
}

#[test]
fn reset_and_advance_partial_writes_keep_only_completed_halfwords() {
    for (reset, failing_pc, expected_count) in [
        (true, 0x29360, 0),
        (true, 0x29368, 1),
        (false, 0x293EC, 0),
        (false, 0x293F0, 1),
    ] {
        let mut engine = if reset {
            let mut engine = selection_engine(7);
            engine.put(RESET_FLAG, 0x40);
            engine
        } else {
            direct_selection(0, 2, 3)
        };
        engine.put16(SAVED, 0x4567);
        let address = if failing_pc == 0x29360 || failing_pc == 0x293EC {
            CURRENT
        } else {
            SAVED
        };
        engine.fail_writes.insert((failing_pc, address, 2));
        let (result, stores) = run_29334(&mut engine);
        assert!(result.is_err());
        assert_eq!(stores.len(), expected_count);
        if reset {
            assert_eq!(
                engine.get16(CURRENT),
                if expected_count == 1 { 0xFFFF } else { 7 }
            );
            assert_eq!(engine.get16(SAVED), 0x4567);
        } else {
            assert_eq!(
                engine.get16(CURRENT),
                u16::try_from(expected_count).unwrap()
            );
            assert_eq!(engine.get16(SAVED), 0x4567);
        }
    }
}

#[test]
fn outer_gate_skips_all_calls_unless_both_words_equal_two() {
    for (mode, pause, reads) in [(0, 0, 1), (2, 0, 2), (u32::MAX, 2, 1), (2, u32::MAX, 2)] {
        let mut engine = GenericEngine::default();
        engine.put32(0x7DBB8, mode);
        engine.put32(0x7DBD0, pause);
        assert!(!execute_28cfc(&mut engine).unwrap());
        assert!(engine.calls().is_empty());
        assert_eq!(engine.reads().len(), reads);
    }

    let mut no_mode = GenericEngine::default();
    assert!(execute_28cfc(&mut no_mode).is_err());
    let mut no_pause = GenericEngine::default();
    no_pause.put32(0x7DBB8, 2);
    assert!(execute_28cfc(&mut no_pause).is_err());
    assert_eq!(no_pause.reads().len(), 2);
}

#[test]
fn outer_gate_optional_call_and_fixed_arguments_match_source() {
    let optional = Call::Call34A48 {
        a0: 1,
        a1: 0xD0,
        a2: 0x58,
        a3: 0x80,
    };
    let final_call = Call::Call295FC {
        red: 0xFF,
        green: 0xFF,
        blue: 0xFF,
    };
    for flag in [0, 1, 0x80] {
        let mut engine = GenericEngine::default();
        engine.put32(0x7DBB8, 2);
        engine.put32(0x7DBD0, 2);
        engine.put(0x7DC08, flag);
        assert!(execute_28cfc(&mut engine).unwrap());
        let expected = if flag == 0 {
            vec![Call::Call35EC8, Call::Call26C0C, final_call]
        } else {
            vec![Call::Call35EC8, optional, Call::Call26C0C, final_call]
        };
        assert_eq!(engine.calls(), expected);
        assert_eq!(optional.pc(), 0x28D4C);
        assert_eq!(final_call.pc(), 0x28D64);
    }
}

#[test]
fn every_outer_call_failure_preserves_call_and_read_prefix() {
    let optional = Call::Call34A48 {
        a0: 1,
        a1: 0xD0,
        a2: 0x58,
        a3: 0x80,
    };
    let final_call = Call::Call295FC {
        red: 0xFF,
        green: 0xFF,
        blue: 0xFF,
    };
    let all = [Call::Call35EC8, optional, Call::Call26C0C, final_call];
    for (index, failing) in all.into_iter().enumerate() {
        let mut engine = GenericEngine::default();
        engine.put32(0x7DBB8, 2);
        engine.put32(0x7DBD0, 2);
        engine.put(0x7DC08, 1);
        engine.fail_call = Some(failing);
        assert!(execute_28cfc(&mut engine).is_err());
        assert_eq!(engine.calls(), all[..=index]);
        assert_eq!(engine.reads().len(), if index == 0 { 2 } else { 3 });
    }

    let mut flag_failure = GenericEngine::default();
    flag_failure.put32(0x7DBB8, 2);
    flag_failure.put32(0x7DBD0, 2);
    assert!(execute_28cfc(&mut flag_failure).is_err());
    assert_eq!(flag_failure.calls(), [Call::Call35EC8]);
    assert_eq!(flag_failure.reads().len(), 3);
}

#[test]
fn two_update_calls_have_exact_bases_pcs_and_failure_prefixes() {
    let first = Call::Call59060 {
        pc: 0x59694,
        base: 0x7E558,
    };
    let second = Call::Call59060 {
        pc: 0x596A4,
        base: 0x7EBCC,
    };
    let mut success = GenericEngine::default();
    execute_59684(&mut success).unwrap();
    assert_eq!(success.calls(), [first, second]);
    assert_eq!((first.pc(), second.pc()), (0x59694, 0x596A4));

    for (failing, expected) in [(first, vec![first]), (second, vec![first, second])] {
        let mut engine = GenericEngine {
            fail_call: Some(failing),
            ..GenericEngine::default()
        };
        assert!(execute_59684(&mut engine).is_err());
        assert_eq!(engine.calls(), expected);
    }
}
