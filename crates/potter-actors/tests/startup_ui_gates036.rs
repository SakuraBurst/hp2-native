#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_ui_gates;

use startup_ui_gates::{
    Call, Engine, execute_2fc7c, execute_283bc, execute_295c0, execute_299a8, execute_2845c,
    execute_28770,
};

const CURRENT: u32 = 0x0007_DBB8;
const PAUSE: u32 = 0x0007_DBD0;
const STRINGS: u32 = 0x0008_034C;
const EDGES: u32 = 0x0007_DFBC;
const STATUS: u32 = 0x0007_EBCC;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(Call),
}

#[derive(Default)]
struct TestEngine {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    returns: Vec<(Call, u32)>,
    fail_writes: BTreeSet<(u32, u32, u8)>,
    on_call: Option<fn(&mut Self, Call)>,
}

impl TestEngine {
    fn put(&mut self, address: u32, value: u8) {
        self.bytes.insert(address, value);
    }

    fn put32(&mut self, address: u32, value: u32) {
        for (index, byte) in value.to_le_bytes().into_iter().enumerate() {
            self.put(address.wrapping_add(index as u32), byte);
        }
    }

    fn get32(&self, address: u32) -> u32 {
        let mut bytes = [0; 4];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = self
                .bytes
                .get(&address.wrapping_add(index as u32))
                .copied()
                .unwrap();
        }
        u32::from_le_bytes(bytes)
    }

    fn result(&mut self, call: Call, value: u32) {
        self.returns.push((call, value));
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

impl Engine for TestEngine {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.events.push(Event::Read(pc, address, 1));
        self.bytes
            .get(&address)
            .copied()
            .ok_or_else(|| ActorError::Range(format!("missing read8 {pc:05X}/{address:05X}")))
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.events.push(Event::Read(pc, address, 2));
        let mut bytes = [0; 2];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = self
                .bytes
                .get(&address.wrapping_add(index as u32))
                .copied()
                .ok_or_else(|| ActorError::Range(format!("missing read16 {pc:05X}")))?;
        }
        Ok(u16::from_le_bytes(bytes))
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.events.push(Event::Read(pc, address, 4));
        let mut bytes = [0; 4];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = self
                .bytes
                .get(&address.wrapping_add(index as u32))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!("missing read32 {pc:05X}/{address:05X}"))
                })?;
        }
        Ok(u32::from_le_bytes(bytes))
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if self.fail_writes.contains(&(pc, address, width)) {
            return Err(ActorError::Range(format!(
                "injected write failure {pc:05X}"
            )));
        }
        for index in 0..u32::from(width) {
            self.bytes.insert(
                address.wrapping_add(index),
                value.wrapping_shr(index.wrapping_mul(8)) as u8,
            );
        }
        self.events.push(Event::Write(pc, address, width, value));
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.events.push(Event::Call(call));
        if let Some(hook) = self.on_call {
            hook(self, call);
        }
        Ok(self
            .returns
            .iter()
            .find_map(|(candidate, value)| (*candidate == call).then_some(*value))
            .unwrap_or(0))
    }
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn gate_engine(mode: u32) -> TestEngine {
    let mut engine = TestEngine::default();
    engine.put32(CURRENT, 2);
    engine.put32(PAUSE, 0);
    engine.put32(0x0007_D148, 1);
    engine.put32(0x0007_D14C, 0x8000_0000);
    engine.put32(0x0007_DB5C, 0);
    engine.put(0x0008_44C3, 0);
    engine.put32(0x0007_DC68, 1);
    engine.put32(0x0007_DF68, mode);
    engine.put32(0x0007_DC64, 1);
    engine.put32(0x0008_4A88, 0);
    engine
}

fn no_action_engine() -> TestEngine {
    let mut engine = TestEngine::default();
    engine.put32(CURRENT, 2);
    engine.put(STATUS, 0);
    engine.put32(EDGES, 0);
    engine.put32(0x0007_DB5C, 0);
    engine.put32(0x0007_DC64, 0);
    engine
}

#[test]
fn raw_anchors_and_hud_delay_slot_match_us_gam() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    assert_eq!(Call::Call52B2C.pc(), 0x284CC);
    assert_eq!((Call::Call2FD98 { value: 1 }).pc(), 0x2FCC4);
    for (address, expected) in [
        (0x283C4, 0x8C63_DF68),
        (0x284CC, 0x0C01_4ACB),
        (0x2879C, 0x8042_EBCC),
        (0x295D8, 0x8F83_0834),
        (0x299A8, 0x8F82_0830),
        (0x2FCC4, 0x0C00_BF66),
        (0x2E9E8, 0x2403_0022),
        (0x2E9FC, 0x0065_2823),
    ] {
        assert_eq!(
            raw_word(&bytes, address),
            expected,
            "raw word {address:05X}"
        );
    }
}

#[test]
fn small_leaves_preserve_signed_result_and_short_circuit() {
    let mut engine = TestEngine::default();
    engine.put32(0x0007_D148, 7);
    assert_eq!(execute_299a8(&mut engine).unwrap(), 7);
    engine.put32(0x0007_D14C, 0x8000_0000);
    assert_eq!(execute_295c0(&mut engine).unwrap(), 1);
    engine.put32(0x0007_D14C, 0);
    assert_eq!(execute_295c0(&mut engine).unwrap(), 0);
    engine.put32(0x0007_D148, 0);
    engine.bytes.remove(&0x0007_D14C);
    assert_eq!(execute_295c0(&mut engine).unwrap(), 0);
}

#[test]
fn text_mode_zero_stores_between_entry_read_and_call() {
    let mut engine = TestEngine::default();
    engine.put32(0x0007_DF68, 0);
    engine.put32(STRINGS, 0x0009_0000);
    engine.put32(0x0009_0234, 0x1111_2222);
    engine.put32(0x0009_0238, 0x3333_4444);
    assert_eq!(execute_283bc(&mut engine, 160, 180).unwrap(), 1);
    let first_call = Call::Call1A340 {
        pc: 0x28408,
        text: 0x1111_2222,
        y: 160,
    };
    let write = Event::Write(0x28404, 0x0008_02B4, 4, 0);
    let write_index = engine
        .events
        .iter()
        .position(|event| *event == write)
        .unwrap();
    let call_index = engine
        .events
        .iter()
        .position(|event| *event == Event::Call(first_call))
        .unwrap();
    assert!(write_index < call_index);
    assert_eq!(
        engine.calls(),
        vec![
            first_call,
            Call::Call1A340 {
                pc: 0x28440,
                text: 0x3333_4444,
                y: 180,
            },
        ]
    );
}

#[test]
fn gate_special_branch_preserves_delay_store_result_and_wrapping_increment() {
    let mut engine = gate_engine(2);
    engine.result(Call::Call52B2C, 16);
    engine.put32(0x0007_DC68, 0);
    engine.put32(STRINGS, 0x0009_0000);
    engine.put32(0x0009_0268, 0x1234_5678);
    engine.put32(EDGES, 0x100);
    engine.put32(0x0008_4A88, u32::MAX);
    assert_eq!(execute_2845c(&mut engine).unwrap(), 0);
    assert_eq!(engine.get32(0x0008_02B4), 0);
    assert_eq!(engine.get32(EDGES), 0x108);
    assert_eq!(engine.get32(0x0008_4A88), 0);
    assert_eq!(
        engine.calls(),
        vec![
            Call::Call52B2C,
            Call::Call1A340 {
                pc: 0x28534,
                text: 0x1234_5678,
                y: 60,
            },
        ]
    );
}

#[test]
fn gate_early_state_and_pause_reads_do_not_touch_unknown_inputs() {
    let mut engine = TestEngine::default();
    engine.put32(CURRENT, 4);
    assert_eq!(execute_2845c(&mut engine).unwrap(), 1);
    assert_eq!(engine.events.len(), 1);

    let mut engine = TestEngine::default();
    engine.put32(CURRENT, 2);
    engine.put32(PAUSE, 2);
    assert_eq!(execute_2845c(&mut engine).unwrap(), 1);
    assert_eq!(engine.events.len(), 2);
}

fn set_pause_on_2fd98(engine: &mut TestEngine, call: Call) {
    if call == (Call::Call2FD98 { value: 0 }) {
        engine.put32(PAUSE, 3);
    }
}

#[test]
fn outer_calls_can_modify_the_same_gate_owner() {
    let mut engine = TestEngine::default();
    engine.put32(CURRENT, 2);
    engine.put32(0x0007_DC64, 0);
    engine.put(STATUS, 0);
    engine.put32(PAUSE, 0);
    engine.on_call = Some(set_pause_on_2fd98);
    execute_2fc7c(&mut engine).unwrap();
    assert_eq!(
        engine.calls(),
        vec![
            Call::Call2FD98 { value: 0 },
            Call::Call30CCC,
            Call::Call2FBB0
        ]
    );
    assert!(!engine.has_read(0x2FD10));
}

#[test]
fn outer_no_input_path_and_partial_store_prefix_are_exact() {
    let mut engine = TestEngine::default();
    engine.put32(CURRENT, 2);
    engine.put32(0x0007_DC64, 0);
    engine.put(STATUS, 0x80);
    engine.put32(PAUSE, 0);
    engine.put(0x0007_E158, 0);
    execute_2fc7c(&mut engine).unwrap();
    assert_eq!(
        engine.calls(),
        vec![
            Call::Call2FD98 { value: 1 },
            Call::Call2E050,
            Call::Call2FBB0
        ]
    );
    assert!(engine.events.contains(&Event::Read(0x2FCB0, STATUS, 1)));

    let mut failing = TestEngine::default();
    failing.put32(CURRENT, 2);
    failing.put32(0x0007_DC64, 1);
    failing.put32(PAUSE, 0);
    failing.put(0x0007_E158, 1);
    failing.fail_writes.insert((0x2FD7C, 0x0007_D570, 4));
    assert!(execute_2fc7c(&mut failing).is_err());
    assert_eq!(failing.get32(0x0007_D574), 0);
    assert!(!failing.calls().contains(&Call::Call2FBB0));
}

#[test]
fn no_action_tail_uses_actual_pause_owner() {
    let mut engine = no_action_engine();
    engine.put32(0x0007_DB5C, 1);
    engine.put32(PAUSE, 1);
    execute_28770(&mut engine, 1).unwrap();
    assert_eq!(engine.get32(PAUSE), 0);
    assert_eq!(
        engine
            .events
            .iter()
            .filter(|event| matches!(event, Event::Write(..)))
            .count(),
        1
    );

    let mut second = no_action_engine();
    second.put32(0x0007_DC64, 1);
    second.put32(PAUSE, 1);
    execute_28770(&mut second, 0).unwrap();
    assert_eq!(second.get32(PAUSE), 0);
}

#[test]
fn selected_start_enters_and_retains_a_real_release_wait() {
    let mut engine = no_action_engine();
    engine.put32(EDGES, 8);
    engine.put(0x0007_F3B8, 0);
    engine.put(0x0007_E159, 0);
    engine.put32(0x0007_D148, 1);
    engine.put32(0x0007_D14C, 0xFFFF_FFFF);
    engine.put32(PAUSE, 0);
    engine.put(0x0007_E480, 0);
    engine.put(0x0008_44C3, 0);
    engine.put32(0x0007_DC68, 0);
    engine.put32(0x7DF94, 0);
    assert!(execute_28770(&mut engine, 1).unwrap().is_none());
    assert_eq!(engine.get32(PAUSE), 1);
    assert!(engine.calls().contains(&Call::OptionsInit));
    assert!(engine.calls().contains(&Call::PauseTipInit));
    assert_eq!(engine.get32(0x7E484), 9);
    engine.events.clear();
    let wait = execute_28770(&mut engine, 1).unwrap().unwrap();
    assert_eq!(wait.gate_result, 1);
    assert!(!wait.select);
    assert_eq!(engine.get32(PAUSE), 1);
    assert!(!engine.has_read(0x28B10));
    assert!(!engine.calls().contains(&Call::StopDialogue));
    engine.result(Call::ReleaseInput(0x4000), 1);
    engine.events.clear();
    assert!(execute_28770(&mut engine, 1).unwrap().is_none());
    assert_eq!(engine.get32(PAUSE), 0);
    assert_eq!(engine.bytes.get(&0x7F1C4), Some(&7));
    assert!(engine.calls().contains(&Call::StopDialogue));
}

#[test]
fn optional_prefix_uses_signed_gates_and_delay_slot_halfword() {
    let mut engine = no_action_engine();
    engine.put(STATUS, 0x80);
    engine.put32(0x0007_F190, 0xFFFF_FFFF);
    execute_28770(&mut engine, 0).unwrap();
    assert!(!engine.has_read(0x287C4));

    let mut engine = no_action_engine();
    engine.put(STATUS, 1);
    engine.put32(0x0007_F190, 1);
    engine.put32(0x0007_DF98, 0x8000);
    engine.put32(0x0007_DF94, 0);
    engine.put(0x0007_F178, 0);
    engine.put(0x0007_F179, 0);
    execute_28770(&mut engine, 0).unwrap();
    assert_eq!(engine.bytes.get(&0x0007_F176), Some(&0));
    assert_eq!(engine.bytes.get(&0x0007_F177), Some(&0x20));
}

#[test]
fn lesson047_triangle_open_gate_runs_resume_and_preserves_pause_mode() {
    let mut e = no_action_engine();
    e.put32(EDGES, 0x1000);
    e.put32(PAUSE, 0);
    e.put32(0x7D148, 1);
    e.put32(0x7D14C, u32::MAX);
    e.put(0x7F3B8, 0);
    e.put(0x7E159, 0);
    e.put(0x7E480, 0);
    e.put32(0x7DBC4, 0x4000);
    e.put32(0x7DF94, 0x5000);
    execute_28770(&mut e, 1).unwrap();
    assert_eq!(e.calls(), [Call::Call524D4]);
    assert_eq!(e.get32(PAUSE), 0);
    assert_eq!(e.get32(0x7DF94), 0x4000);
    assert_eq!(
        e.events
            .iter()
            .filter_map(|e| match e {
                Event::Write(pc, ..) => Some(*pc),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [0x2873C, 0x28744, 0x2874C, 0x28754]
    );
    for a in [0x7DF8C, 0x7DF98, 0x7DF88] {
        assert_eq!(e.get32(a), 0);
    }
    let mut e = no_action_engine();
    e.put32(PAUSE, 3);
    e.put32(0x7DF94, 0x8123);
    startup_ui_gates::execute_286fc(&mut e).unwrap();
    assert_eq!(e.calls(), [Call::Call52488]);
    assert_eq!(e.get32(0x7DBC4), 0x8123);
    assert_eq!(e.get32(PAUSE), 3);
}
