#![allow(clippy::unwrap_used)]
use hp2_potter_actors::startup_ui_gates::{self as ui, Call, Engine};
use hp2_potter_actors::{ActorError, engine_globals::Globals};
#[derive(Default)]
struct Owner {
    data: Globals,
    calls: Vec<Call>,
    reads: Vec<u32>,
    sound: u32,
    reject_pc: Option<u32>,
}
impl Owner {
    fn new(state: u32, pause: u32) -> Self {
        let data = [
            (0x7DBB8, state),
            (0x7DBD0, pause),
            (0x7D148, 1),
            (0x7D14C, u32::MAX),
            (0x7DB5C, 0),
            (0x844C0, 0),
            (0x7DF68, 2),
        ]
        .into_iter()
        .collect();
        Self {
            data,
            ..Default::default()
        }
    }
    fn read(&mut self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.reads.push(pc);
        if self.reject_pc == Some(pc) {
            return Err(ActorError::Range("unreached load".into()));
        }
        self.data.read(pc, a, w)
    }
}
impl Engine for Owner {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.read(p, a, 1).map(|x| x as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.read(p, a, 2).map(|x| x as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.data.write(p, a, w, v)
    }
    fn call(&mut self, c: Call) -> Result<u32, ActorError> {
        self.calls.push(c);
        Ok(if c == Call::Call52B2C { self.sound } else { 0 })
    }
}
#[test]
fn mode_one_text_keeps_first_argument_from_283e4_delay_slot() {
    let mut o = Owner::new(2, 0);
    o.data.insert(0x7DF68, 1);
    o.data.insert(0x8034C, 0x1000);
    o.data.insert(0x13D4, 0x2000);
    assert_eq!(ui::execute_283bc(&mut o, 160, 180).unwrap(), 1);
    assert_eq!(
        o.calls,
        [Call::Call1A340 {
            pc: 0x28440,
            text: 0x2000,
            y: 160
        }]
    );
}
#[test]
fn ordinary_state_two_advances_counter_without_blink_branch_or_dc64_load() {
    let mut o = Owner::new(2, 0);
    o.data.insert(0x84A88, 42);
    assert_eq!(ui::execute_2845c(&mut o).unwrap(), 1);
    assert_eq!(o.data.get(&0x84A88), Some(43));
    assert!(!o.reads.contains(&0x285B0));
    assert!(!o.reads.contains(&0x285C4));
}
#[test]
fn state_three_blinks_using_db58_then_rereads_state() {
    let mut o = Owner::new(3, 0);
    o.data.insert(0x7DB58, 0);
    o.data.insert(0x7FBF4, 0x20);
    o.data.insert(0x8034C, 0x1000);
    o.data.insert(0x1098, 0x2000);
    o.data.insert(0x109C, 0x3000);
    assert_eq!(ui::execute_2845c(&mut o).unwrap(), 1);
    assert_eq!(
        o.calls,
        [
            Call::Call52B2C,
            Call::Call1A340 {
                pc: 0x285E8,
                text: 0x2000,
                y: 50
            },
            Call::Call1A340 {
                pc: 0x28618,
                text: 0x3000,
                y: 72
            }
        ]
    );
    assert!(o.reads.contains(&0x28624));
    assert!(!o.reads.contains(&0x28638));
}
#[test]
fn sound_16_clears_result_even_when_pause_branches_over_edge_store() {
    let mut o = Owner::new(2, 1);
    o.sound = 16;
    o.data.insert(0x7DC68, 0);
    o.data.insert(0x7DC64, 1);
    o.data.insert(0x8034C, 0x1000);
    o.data.insert(0x1268, 0x2000);
    assert_eq!(ui::execute_2845c(&mut o).unwrap(), 0);
    assert!(!o.reads.contains(&0x28510));
}
#[test]
fn optional_ui_prefix_uses_actual_f178_and_f176_not_f188_and_f186() {
    let mut o = Owner::new(2, 0);
    o.data.write(1, 0x7EBCC, 1, 0x80).unwrap();
    o.data.insert(0x7F190, 1);
    o.data.insert(0x7DF98, 0x8000);
    o.data.insert(0x7DF94, 0);
    o.data.write(1, 0x7F178, 2, 0).unwrap();
    o.data.insert(0x7DFBC, 0);
    o.data.insert(0x7DC64, 0);
    ui::execute_28770(&mut o, 1).unwrap();
    assert_eq!(o.data.read(2, 0x7F176, 2).unwrap(), 0x2000);
    assert!(o.data.read(2, 0x7F186, 2).is_err());
}
#[test]
fn branch_289f8_goes_directly_to_pause_test_without_second_db5c_load() {
    let mut o = Owner::new(2, 1);
    o.data.write(1, 0x7EBCC, 1, 0).unwrap();
    o.data.insert(0x7DFBC, 8);
    o.data.write(1, 0x7F3B8, 1, 0).unwrap();
    o.data.write(1, 0x7E159, 1, 0).unwrap();
    o.data.insert(0x7DB5C, 1);
    o.data.insert(0x7DC64, 0);
    o.reject_pc = Some(0x28B10);
    ui::execute_28770(&mut o, 1).unwrap();
    assert_eq!(o.data.get(&0x7DBD0), Some(0));
    assert!(!o.reads.contains(&0x28B10));
}
