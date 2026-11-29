#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

pub use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_post_state;

use startup_post_state::{Call, Engine, execute};

const GATE: u32 = 0x0007_DB58;
const STATE: u32 = 0x0007_E160;
const NEXT_STATE: u32 = 0x0007_DBC0;
const SAVED_STATE: u32 = 0x0007_DBB8;
const PENDING: u32 = 0x0007_FBB0;
const POST_MODE: u32 = 0x0007_DB54;
const FIELD_A0: u32 = 0x0008_44C2;
const FIELD_A1: u32 = 0x0008_44C4;
const FIELD_A0_WORD: u32 = 0x0007_DBA0;
const MODE: u32 = 0x0007_DBD0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(Call),
}

fn read8(pc: u32, address: u32) -> Event {
    Event::Read(pc, address, 1)
}

fn read32(pc: u32, address: u32) -> Event {
    Event::Read(pc, address, 4)
}

fn write(pc: u32, address: u32, width: u8, value: u32) -> Event {
    Event::Write(pc, address, width, value)
}

#[derive(Clone, Default)]
struct GenericEngine {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    fail_reads: BTreeSet<(u32, u32, u8)>,
    fail_writes: BTreeSet<(u32, u32, u8)>,
    fail_calls: BTreeSet<u32>,
    call_returns: BTreeMap<u32, u32>,
    call_mutations: BTreeMap<u32, Vec<(u32, u8, u32)>>,
}

impl GenericEngine {
    fn put(&mut self, address: u32, value: u8) {
        self.bytes.insert(address, value);
    }

    fn put32(&mut self, address: u32, value: u32) {
        self.apply_write(address, 4, value);
    }

    fn apply_write(&mut self, address: u32, width: u8, value: u32) {
        for index in 0..u32::from(width) {
            let byte = value.wrapping_shr(index.wrapping_mul(8)) as u8;
            self.bytes.insert(address.wrapping_add(index), byte);
        }
    }

    fn operations(&self) -> Vec<Event> {
        self.events
            .iter()
            .filter(|event| !matches!(event, Event::Read(..)))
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
        self.events.push(read8(pc, address));
        if self.fail_reads.contains(&(pc, address, 1)) {
            return Err(ActorError::Range(format!(
                "injected read8 failure at {pc:05X}/{address:05X}"
            )));
        }
        self.bytes.get(&address).copied().ok_or_else(|| {
            ActorError::Range(format!("missing read8 at {pc:05X} from {address:05X}"))
        })
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.events.push(Event::Read(pc, address, 2));
        if self.fail_reads.contains(&(pc, address, 2)) {
            return Err(ActorError::Range("injected read16 failure".into()));
        }
        let mut bytes = [0; 2];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = *self
                .bytes
                .get(&(address + i as u32))
                .ok_or_else(|| ActorError::Range("missing read16".into()))?;
        }
        Ok(u16::from_le_bytes(bytes))
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.events.push(read32(pc, address));
        if self.fail_reads.contains(&(pc, address, 4)) {
            return Err(ActorError::Range(format!(
                "injected read32 failure at {pc:05X}/{address:05X}"
            )));
        }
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
        assert!(matches!(width, 1 | 4));
        self.apply_write(address, width, value);
        self.events.push(write(pc, address, width, value));
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_calls.contains(&call.pc()) {
            return Err(ActorError::Unsupported {
                what: format!("injected post-state callee failure at {:05X}", call.pc()),
                site: None,
            });
        }
        if let Some(mutations) = self.call_mutations.get(&call.pc()).cloned() {
            for (address, width, value) in mutations {
                self.apply_write(address, width, value);
            }
        }
        Ok(self.call_returns.get(&call.pc()).copied().unwrap_or(0))
    }
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn zero_gate(state: u32) -> GenericEngine {
    let mut engine = GenericEngine::default();
    engine.put32(GATE, 0);
    engine.put32(STATE, state);
    engine
}

fn nonzero_gate(mode: u8) -> GenericEngine {
    let mut engine = GenericEngine::default();
    engine.put32(GATE, 1);
    engine.put(POST_MODE, mode);
    engine.call_returns.insert(0x26674, 1);
    engine
}

fn all_fixtures() -> Vec<(&'static str, GenericEngine)> {
    let mut state1_nonzero = zero_gate(1);
    state1_nonzero.put32(PENDING, 7);
    let mut state1_zero = zero_gate(1);
    state1_zero.put32(PENDING, 0);
    let mut zero_return = nonzero_gate(0);
    zero_return.call_returns.insert(0x26674, 0);
    let mut mode0_state6 = nonzero_gate(0);
    mode0_state6.put32(STATE, 6);
    let mut mode0_state8 = nonzero_gate(0);
    mode0_state8.put32(STATE, 8);
    let mut mode0_state4 = nonzero_gate(0);
    mode0_state4.put32(STATE, 4);
    let mut mode0_other = nonzero_gate(0);
    mode0_other.put32(STATE, 2);
    mode0_other.put32(NEXT_STATE, 0xDEAD_BEEF);
    let mut mode1 = nonzero_gate(1);
    mode1.put(FIELD_A0, 0xAB);
    mode1.put(FIELD_A1, 0xEF);
    mode1.put(FIELD_A1 + 1, 0xBE);
    vec![
        ("state2", zero_gate(2)),
        ("state1 nonzero", state1_nonzero),
        ("state1 zero", state1_zero),
        ("state6", zero_gate(6)),
        ("state8", zero_gate(8)),
        ("state3", zero_gate(3)),
        ("state7", zero_gate(7)),
        ("299A8 zero", zero_return),
        ("other mode", nonzero_gate(2)),
        ("mode0 state6", mode0_state6),
        ("mode0 state8", mode0_state8),
        ("mode0 state4", mode0_state4),
        ("mode0 other", mode0_other),
        ("mode1", mode1),
    ]
}

#[test]
fn raw_135_instructions_match_immutable_us_gam() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    const WORDS: [u32; 135] = [
        0x3C020008, 0x8C42DB58, 0x27BDFFE8, 0xAFBF0014, 0x1440003E, 0xAFB00010, 0x3C100008,
        0x8E10E160, 0x24020001, 0x16020010, 0x00000000, 0x0C00AD4D, 0x00402021, 0x3C020008,
        0x8C42FBB0, 0x00000000, 0x10400005, 0x24020006, 0x3C010008, 0xAC30DBC0, 0x08009972,
        0x00000000, 0x3C010008, 0xAC22DBC0, 0x3C010008, 0xAC20FBB0, 0x3C030008, 0x8C63E160,
        0x24020006, 0x14620009, 0x24020008, 0x0C00AD4D, 0x24040001, 0x24020001, 0x3C010008,
        0xAC22DBC0, 0x3C030008, 0x8C63E160, 0x24020008, 0x14620006, 0x00000000, 0x0C00AD4D,
        0x24040001, 0x24020009, 0x3C010008, 0xAC22DBC0, 0x3C030008, 0x8C63E160, 0x24020003,
        0x14620006, 0x00000000, 0x0C00AD4D, 0x24040001, 0x24020002, 0x3C010008, 0xAC22DBC0,
        0x3C100008, 0x8E10E160, 0x24020007, 0x16020047, 0x00001021, 0x0C00AD4D, 0x24040001,
        0x3C010008, 0xAC30DBC0, 0x080099DD, 0x00001021, 0x0C00A66A, 0x00000000, 0x1040003D,
        0x00001021, 0x3C030008, 0x9063DB54, 0x00000000, 0x1060001B, 0x24020001, 0x14620036,
        0x00001021, 0x3C020008, 0x24422F40, 0x24030002, 0x90441582, 0x94451584, 0x24020002,
        0x3C010008, 0xA023DB54, 0x3C010008, 0xAC20DBA0, 0x3C010008, 0xAC22DBD0, 0x0C005D66,
        0x00000000, 0x0C014922, 0x00000000, 0x0C0149A1, 0x00000000, 0x0C00D24C, 0x00000000,
        0x0C00D3B1, 0x00000000, 0x080099DD, 0x00001021, 0x0C00ADEC, 0x00000000, 0x3C030008,
        0x8C63E160, 0x24020006, 0x14620004, 0x24020008, 0x24020001, 0x080099CE, 0x00401821,
        0x14620009, 0x24020004, 0x24020001, 0x24030009, 0x3C010008, 0xAC23DBC0, 0x3C010008,
        0xAC23DBB8, 0x080099DD, 0x00000000, 0x10620007, 0x24020001, 0x3C030008, 0x8C63DBC0,
        0x3C010008, 0xAC23DBB8, 0x080099DD, 0x00000000, 0x00001021, 0x8FBF0014, 0x8FB00010,
        0x03E00008, 0x27BD0018,
    ];
    let bytes = hp2_test_data::us_gam().unwrap();
    for (index, expected) in WORDS.into_iter().enumerate() {
        let pc = 0x26568 + 4 * index as u32;
        assert_eq!(raw_word(&bytes, pc), expected, "PC {pc:05X}");
    }
}

#[test]
fn state2_zero_gate_has_no_side_effects_or_extra_reads() {
    let mut engine = zero_gate(2);
    assert_eq!(execute(&mut engine).unwrap(), 0);
    assert_eq!(
        engine.events,
        [
            read32(0x2656C, GATE),
            read32(0x26584, STATE),
            read32(0x265D4, STATE),
            read32(0x26624, STATE),
            read32(0x2664C, STATE),
        ]
    );
    assert!(!engine.bytes.contains_key(&POST_MODE));
    assert!(!engine.bytes.contains_key(&MODE));
}

#[test]
fn state1_pending_branches_include_the_265ac_delay_slot() {
    for (pending, store_pc, stored) in [(1, 0x265B4, 1), (0, 0x265C4, 6)] {
        let mut engine = zero_gate(1);
        engine.put32(PENDING, pending);
        assert_eq!(execute(&mut engine).unwrap(), 0);
        assert_eq!(
            engine.operations(),
            [
                Event::Call(Call::Source2B534 { pc: 0x26594, a0: 1 }),
                write(store_pc, NEXT_STATE, 4, stored),
                write(0x265CC, PENDING, 4, 0),
            ]
        );
        assert!(engine.events.contains(&read32(0x265A0, PENDING)));
    }
}

#[test]
fn states_6_8_3_and_7_call_and_store_in_source_order() {
    for (state, call_pc, store_pc, value) in [
        (6, 0x265E4, 0x265F4, 1),
        (8, 0x2660C, 0x2661C, 9),
        (3, 0x26634, 0x26644, 2),
        (7, 0x2665C, 0x26668, 7),
    ] {
        let mut engine = zero_gate(state);
        assert_eq!(execute(&mut engine).unwrap(), 0);
        assert_eq!(
            engine.operations(),
            [
                Event::Call(Call::Source2B534 { pc: call_pc, a0: 1 }),
                write(store_pc, NEXT_STATE, 4, value),
            ]
        );
    }
}

#[test]
fn every_conditional_state_reload_observes_live_call_mutations() {
    let mut engine = zero_gate(1);
    engine.put32(PENDING, 1);
    for (pc, state) in [(0x26594, 6), (0x265E4, 8), (0x2660C, 3), (0x26634, 7)] {
        engine.call_mutations.insert(pc, vec![(STATE, 4, state)]);
    }
    assert_eq!(execute(&mut engine).unwrap(), 0);
    assert_eq!(
        engine.calls(),
        [
            Call::Source2B534 { pc: 0x26594, a0: 1 },
            Call::Source2B534 { pc: 0x265E4, a0: 1 },
            Call::Source2B534 { pc: 0x2660C, a0: 1 },
            Call::Source2B534 { pc: 0x26634, a0: 1 },
            Call::Source2B534 { pc: 0x2665C, a0: 1 },
        ]
    );
    let state_reads: Vec<_> = engine
        .events
        .iter()
        .filter(|event| matches!(event, Event::Read(_, STATE, 4)))
        .copied()
        .collect();
    assert_eq!(
        state_reads,
        [
            read32(0x26584, STATE),
            read32(0x265D4, STATE),
            read32(0x265FC, STATE),
            read32(0x26624, STATE),
            read32(0x2664C, STATE),
        ]
    );
}

#[test]
fn nonzero_gate_zero_return_and_other_mode_stop_without_db54_side_effects() {
    let mut zero = nonzero_gate(0);
    zero.call_returns.insert(0x26674, 0);
    assert_eq!(execute(&mut zero).unwrap(), 0);
    assert_eq!(
        zero.events,
        [read32(0x2656C, GATE), Event::Call(Call::Source299A8)]
    );

    let mut other = nonzero_gate(2);
    assert_eq!(execute(&mut other).unwrap(), 0);
    assert_eq!(
        other.events,
        [
            read32(0x2656C, GATE),
            Event::Call(Call::Source299A8),
            read8(0x26688, POST_MODE),
        ]
    );
    assert!(!other.bytes.contains_key(&MODE));
}

#[test]
fn post_mode_zero_branches_return_actual_v0_and_store_selected_state() {
    for (state, expected_v0, expected_operations) in [
        (
            6,
            1,
            vec![
                write(0x2673C, NEXT_STATE, 4, 1),
                write(0x26744, SAVED_STATE, 4, 1),
            ],
        ),
        (
            8,
            1,
            vec![
                write(0x2673C, NEXT_STATE, 4, 9),
                write(0x26744, SAVED_STATE, 4, 9),
            ],
        ),
        (4, 0, vec![]),
        (2, 1, vec![write(0x26764, SAVED_STATE, 4, 0xDEAD_BEEF)]),
    ] {
        let mut engine = nonzero_gate(0);
        engine.put32(STATE, state);
        engine.put32(NEXT_STATE, 0xDEAD_BEEF);
        assert_eq!(execute(&mut engine).unwrap(), expected_v0, "state {state}");
        assert_eq!(engine.calls(), [Call::Source299A8, Call::Source2B7B0]);
        let writes: Vec<_> = engine
            .events
            .iter()
            .filter(|event| matches!(event, Event::Write(..)))
            .copied()
            .collect();
        assert_eq!(writes, expected_operations, "state {state}");
        assert_eq!(
            engine.events.contains(&read32(0x2675C, NEXT_STATE)),
            state == 2
        );
    }
}

#[test]
fn post_mode_one_has_strict_source_reads_exact_arguments_and_completed_stores() {
    let mut engine = nonzero_gate(1);
    engine.put(FIELD_A0, 0xAB);
    engine.put(FIELD_A1, 0xEF);
    engine.put(FIELD_A1 + 1, 0xBE);
    assert_eq!(execute(&mut engine).unwrap(), 0);
    assert_eq!(
        engine.events,
        [
            read32(0x2656C, GATE),
            Event::Call(Call::Source299A8),
            read8(0x26688, POST_MODE),
            read8(0x266AC, FIELD_A0),
            Event::Read(0x266B0, FIELD_A1, 2),
            write(0x266BC, POST_MODE, 1, 2),
            write(0x266C4, FIELD_A0_WORD, 4, 0),
            write(0x266CC, MODE, 4, 2),
            Event::Call(Call::Source17598 {
                a0: 0xAB,
                a1: 0xBEEF,
            }),
            Event::Call(Call::Source52488),
            Event::Call(Call::Source52684),
            Event::Call(Call::Source34930),
            Event::Call(Call::Source34EC4),
        ]
    );
    assert_eq!(engine.bytes.get(&POST_MODE), Some(&2));
    assert!(!engine.events.iter().any(|event| matches!(
        event,
        Event::Read(_, MODE, _) | Event::Read(_, NEXT_STATE, _)
    )));
}

#[test]
fn every_read_write_and_call_failure_preserves_only_the_completed_prefix() {
    let fixtures = all_fixtures();
    let mut covered_calls = BTreeSet::new();
    let mut covered_writes = BTreeSet::new();
    for (name, baseline) in &fixtures {
        let mut expected = baseline.clone();
        assert!(execute(&mut expected).is_ok(), "baseline {name}");
        for (index, event) in expected.events.iter().enumerate() {
            let mut actual = baseline.clone();
            let end = match event {
                Event::Read(pc, address, width) => {
                    actual.fail_reads.insert((*pc, *address, *width));
                    index + 1
                }
                Event::Call(call) => {
                    actual.fail_calls.insert(call.pc());
                    covered_calls.insert(call.pc());
                    index + 1
                }
                Event::Write(pc, address, width, _) => {
                    actual.fail_writes.insert((*pc, *address, *width));
                    covered_writes.insert(*pc);
                    index
                }
            };
            assert!(execute(&mut actual).is_err(), "{name} event {index}");
            assert_eq!(
                actual.events,
                expected.events[..end],
                "{name} event {index}"
            );
            let mut expected_bytes = baseline.bytes.clone();
            for event in &expected.events[..end] {
                if let Event::Write(_, address, width, value) = event {
                    for byte in 0..u32::from(*width) {
                        expected_bytes.insert(
                            address.wrapping_add(byte),
                            value.wrapping_shr(byte.wrapping_mul(8)) as u8,
                        );
                    }
                }
            }
            assert_eq!(actual.bytes, expected_bytes, "{name} event {index}");
        }
    }
    assert_eq!(
        covered_calls.into_iter().collect::<Vec<_>>(),
        [
            0x26594, 0x265E4, 0x2660C, 0x26634, 0x2665C, 0x26674, 0x266D0, 0x266D8, 0x266E0,
            0x266E8, 0x266F0, 0x26700,
        ]
    );
    assert_eq!(
        covered_writes.into_iter().collect::<Vec<_>>(),
        [
            0x265B4, 0x265C4, 0x265CC, 0x265F4, 0x2661C, 0x26644, 0x26668, 0x266BC, 0x266C4,
            0x266CC, 0x2673C, 0x26744, 0x26764,
        ]
    );
}
