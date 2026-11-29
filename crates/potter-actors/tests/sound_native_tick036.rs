use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use hp2_potter_actors::sound_native_tick::{
    Call, DispatchOwner, Error, Limits, MODE0_HANDLER_TABLE, MODE1_HANDLER_TABLE, Owner,
    dispatch_4f22c, dispatch_4fde8, tick_52684,
};

const C: u32 = 0x1000;
const C2: u32 = 0x2000;
const D1: u32 = 0x5000;
const D2: u32 = 0x6000;
const CB: u32 = 0x4F22C;
const HANDLER: u32 = 0x4DE54;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Failure(&'static str);
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Failure {}

#[derive(Default)]
struct Mock {
    global: u32,
    context: BTreeMap<(u32, u32), u32>,
    drivers: BTreeMap<(u32, u32), u32>,
    current: BTreeMap<u32, u16>,
    handlers: BTreeMap<(u32, u16), u32>,
    pops: VecDeque<Option<u32>>,
    calls: Vec<(u32, Call)>,
    reads: Vec<u32>,
    delay_stores: Vec<u32>,
    callback_delay: u32,
    callback_mutation: bool,
    mutate_next: bool,
    cd_clears_head: bool,
    fail_call_pc: Option<u32>,
}

impl Mock {
    fn limits() -> Limits {
        Limits {
            nodes: 8,
            callbacks_per_node: 8,
            dispatch: 8,
        }
    }

    fn context(&mut self, context: u32, offset: u32, value: u32) {
        self.context.insert((context, offset), value);
    }

    fn driver(&mut self, driver: u32, offset: u32, value: u32) {
        self.drivers.insert((driver, offset), value);
    }

    fn basic_clock(&mut self) {
        self.global = C;
        self.context(C, 0xA8, 0);
        self.context(C, 0xAC, 10);
        self.context(C, 0xBC, 0);
        self.context(C, 0, D1);
        self.driver(D1, 0x54, 10);
        self.driver(D1, 0x0C, CB);
        self.driver(D1, 0, 0);
    }

    fn callback(&mut self, driver: u32) {
        if self.callback_mutation {
            self.driver(driver, 0x54, 7);
            self.global = C2;
            self.context(C2, 0xA8, 9);
        }
        if self.mutate_next {
            self.driver(driver, 0, D2);
        }
    }
}

impl Owner for Mock {
    type Error = Failure;

    fn global_context(&mut self, pc: u32) -> Result<u32, Failure> {
        self.reads.push(pc);
        Ok(self.global)
    }

    fn context_word(&mut self, pc: u32, context: u32, offset: u32) -> Result<u32, Failure> {
        self.reads.push(pc);
        self.context
            .get(&(context, offset))
            .copied()
            .ok_or(Failure("missing context"))
    }

    fn context_store(
        &mut self,
        pc: u32,
        context: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Failure> {
        self.reads.push(pc);
        self.context(context, offset, value);
        Ok(())
    }

    fn driver_word(&mut self, pc: u32, driver: u32, offset: u32) -> Result<u32, Failure> {
        self.reads.push(pc);
        self.drivers
            .get(&(driver, offset))
            .copied()
            .ok_or(Failure("missing driver"))
    }

    fn driver_store(
        &mut self,
        pc: u32,
        driver: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Failure> {
        self.reads.push(pc);
        if offset == 0x60 {
            self.delay_stores.push(value);
        }
        self.driver(driver, offset, value);
        Ok(())
    }

    fn call(&mut self, pc: u32, call: Call) -> Result<Option<u32>, Failure> {
        self.calls.push((pc, call));
        if self.fail_call_pc == Some(pc) {
            return Err(Failure("injected callee failure"));
        }
        match call {
            Call::Cd4CB1C { context } => {
                if self.cd_clears_head {
                    self.context(context, 0, 0);
                }
                Ok(None)
            }
            Call::Callback { driver, .. } => {
                self.callback(driver);
                Ok(Some(self.callback_delay))
            }
            Call::Handler { address, .. } => {
                assert_ne!(address, 0);
                Ok(None)
            }
            Call::Hardware4D8AC { .. } => Ok(None),
        }
    }
}

impl DispatchOwner for Mock {
    fn current_half(&mut self, pc: u32, driver: u32, offset: u32) -> Result<u16, Failure> {
        self.reads.push(pc);
        assert_eq!(offset, 0);
        self.current
            .get(&driver)
            .copied()
            .ok_or(Failure("missing current"))
    }

    fn pop_current(&mut self, pc: u32, _driver: u32) -> Result<Option<u32>, Failure> {
        self.reads.push(pc);
        self.pops.pop_front().ok_or(Failure("missing pop"))
    }

    fn handler_word(&mut self, pc: u32, table: u32, opcode: u16) -> Result<u32, Failure> {
        self.reads.push(pc);
        assert!(table == MODE0_HANDLER_TABLE || table == MODE1_HANDLER_TABLE);
        self.handlers
            .get(&(table, opcode))
            .copied()
            .ok_or(Failure("missing handler"))
    }
}

fn hardware_called(mock: &Mock) -> bool {
    mock.calls
        .iter()
        .any(|(_, call)| matches!(call, Call::Hardware4D8AC { .. }))
}

#[test]
fn empty_initial_head_skips_cd_and_hardware() {
    let mut mock = Mock::default();
    mock.basic_clock();
    mock.context(C, 0, 0);
    tick_52684(&mut mock, Mock::limits()).unwrap();
    assert_eq!(mock.context[&(C, 0xA8)], 10);
    assert!(mock.calls.is_empty());
}

#[test]
fn head_cleared_by_cd_still_runs_hardware() {
    let mut mock = Mock::default();
    mock.basic_clock();
    mock.cd_clears_head = true;
    tick_52684(&mut mock, Mock::limits()).unwrap();
    assert_eq!(
        mock.calls,
        vec![
            (0x4FF08, Call::Cd4CB1C { context: C }),
            (0x4FF80, Call::Hardware4D8AC { context: C }),
        ]
    );
}

#[test]
fn callback_rereads_deadline_global_and_clock() {
    let mut mock = Mock::default();
    mock.basic_clock();
    mock.driver(D1, 0x54, 1);
    mock.callback_delay = 2;
    mock.callback_mutation = true;
    tick_52684(&mut mock, Mock::limits()).unwrap();
    assert_eq!(mock.context[&(C, 0xA8)], 10);
    assert_eq!(mock.drivers[&(D1, 0x54)], 9);
    assert!(hardware_called(&mock));
    for pc in [0x4FF4C, 0x4FF50, 0x4FF5C] {
        assert!(mock.reads.contains(&pc), "missing source reread {pc:#x}");
    }
    assert_eq!(
        mock.calls
            .iter()
            .filter(|(_, call)| matches!(call, Call::Callback { .. }))
            .count(),
        1
    );
}

#[test]
fn strict_unsigned_deadline_equality_is_not_due() {
    let mut mock = Mock::default();
    mock.basic_clock();
    tick_52684(&mut mock, Mock::limits()).unwrap();
    assert!(
        !mock
            .calls
            .iter()
            .any(|(_, call)| matches!(call, Call::Callback { .. }))
    );
    assert!(hardware_called(&mock));
}

#[test]
fn clock_wraps_and_signed_ramp_clamps_in_source_order() {
    let mut mock = Mock::default();
    mock.basic_clock();
    mock.context(C, 0xA8, u32::MAX);
    mock.context(C, 0xAC, 2);
    mock.context(C, 0, 0);
    mock.context(C, 0xBC, u32::MAX);
    mock.context(C, 0xC0, 0);
    mock.context(C, 0xB8, 0);
    tick_52684(&mut mock, Mock::limits()).unwrap();
    assert_eq!(mock.context[&(C, 0xA8)], 1);
    assert_eq!(mock.context[&(C, 0xC0)], 0);
    assert_eq!(mock.context[&(C, 0xBC)], 0);

    let mut high = Mock::default();
    high.basic_clock();
    high.context(C, 0, 0);
    high.context(C, 0xBC, 1);
    high.context(C, 0xC0, 0x1000);
    high.context(C, 0xB8, 0x1000);
    tick_52684(&mut high, Mock::limits()).unwrap();
    assert_eq!(high.context[&(C, 0xC0)], 0x1000);
    assert_eq!(high.context[&(C, 0xBC)], 0);
}

#[test]
fn callback_current_next_mutation_is_honored() {
    let mut mock = Mock::default();
    mock.basic_clock();
    mock.driver(D1, 0x54, 1);
    mock.callback_delay = 20;
    mock.mutate_next = true;
    mock.driver(D2, 0x54, 10);
    mock.driver(D2, 0, 0);
    tick_52684(&mut mock, Mock::limits()).unwrap();
    assert!(mock.reads.contains(&0x4FF70));
    assert!(hardware_called(&mock));
}

#[test]
fn cyclic_list_and_zero_callback_budget_are_terminal() {
    let mut cyclic = Mock::default();
    cyclic.basic_clock();
    cyclic.driver(D1, 0, D1);
    let error = tick_52684(
        &mut cyclic,
        Limits {
            nodes: 1,
            callbacks_per_node: 1,
            dispatch: 1,
        },
    )
    .unwrap_err();
    assert_eq!(
        error,
        Error::NodeLimit {
            driver: D1,
            budget: 1
        }
    );
    assert!(!hardware_called(&cyclic));

    let mut zero = Mock::default();
    zero.basic_clock();
    zero.driver(D1, 0x54, 0);
    let error = tick_52684(
        &mut zero,
        Limits {
            nodes: 1,
            callbacks_per_node: 0,
            dispatch: 1,
        },
    )
    .unwrap_err();
    assert_eq!(
        error,
        Error::CallbackLimit {
            driver: D1,
            budget: 0
        }
    );
    assert_eq!(zero.context[&(C, 0xA8)], 10);
}

#[test]
fn callback_failure_retains_completed_prefix() {
    let mut mock = Mock::default();
    mock.basic_clock();
    mock.driver(D1, 0x54, 0);
    mock.fail_call_pc = Some(0x4FF44);
    let error = tick_52684(&mut mock, Mock::limits()).unwrap_err();
    assert!(matches!(error, Error::Call { pc: 0x4FF44, .. }));
    assert_eq!(mock.context[&(C, 0xA8)], 10);
    assert_eq!(mock.drivers[&(D1, 0x54)], 0);
    assert!(!hardware_called(&mock));
}

fn dispatch_mock(mode0: bool, opcode: u16) -> Mock {
    let mut mock = Mock::default();
    mock.current.insert(D1, opcode);
    let table = if mode0 {
        MODE0_HANDLER_TABLE
    } else {
        MODE1_HANDLER_TABLE
    };
    mock.handlers.insert((table, opcode), HANDLER);
    mock
}

#[test]
fn zero_delay_and_empty_pop_repeat_and_store_every_delay_slot() {
    let mut mock = dispatch_mock(true, 0);
    mock.pops = VecDeque::from([Some(0), None, Some(60)]);
    assert_eq!(dispatch_4f22c(&mut mock, D1, 3).unwrap(), 60);
    assert_eq!(mock.delay_stores, vec![0, 0, 60]);
    assert_eq!(mock.calls.len(), 3);
    assert!(mock.calls.iter().all(|(pc, call)| {
        *pc == 0x4F278
            && *call
                == (Call::Handler {
                    address: HANDLER,
                    driver: D1,
                    command: D1 + 0x3C,
                })
    }));
}

#[test]
fn both_dispatch_modes_use_exact_tables_and_store_pcs() {
    let mut mode0 = dispatch_mock(true, 16);
    mode0.pops = VecDeque::from([Some(7)]);
    assert_eq!(dispatch_4f22c(&mut mode0, D1, 1).unwrap(), 7);
    assert!(mode0.reads.contains(&0x4F270));
    assert!(mode0.reads.contains(&0x4F290));

    let mut mode1 = dispatch_mock(false, 10);
    mode1.pops = VecDeque::from([Some(9)]);
    assert_eq!(dispatch_4fde8(&mut mode1, D1, 1).unwrap(), 9);
    assert!(mode1.reads.contains(&0x4FE2C));
    assert!(mode1.reads.contains(&0x4FE4C));
}

#[test]
fn out_of_range_opcode_skips_only_handler_and_still_pops() {
    let mut mode0 = dispatch_mock(true, 17);
    mode0.pops = VecDeque::from([Some(3)]);
    assert_eq!(dispatch_4f22c(&mut mode0, D1, 1).unwrap(), 3);
    assert!(mode0.calls.is_empty());
    assert_eq!(mode0.delay_stores, vec![3]);

    let mut mode1 = dispatch_mock(false, 11);
    mode1.pops = VecDeque::from([Some(4)]);
    assert_eq!(dispatch_4fde8(&mut mode1, D1, 1).unwrap(), 4);
    assert!(mode1.calls.is_empty());
}

#[test]
fn unknown_handler_error_is_not_noop_and_pop_is_not_attempted() {
    let mut mock = dispatch_mock(true, 1);
    mock.fail_call_pc = Some(0x4F278);
    let error = dispatch_4f22c(&mut mock, D1, 1).unwrap_err();
    assert!(matches!(error, Error::Call { pc: 0x4F278, .. }));
    assert!(mock.pops.is_empty());
    assert!(mock.delay_stores.is_empty());
}

#[test]
fn dispatch_budget_zero_has_no_effects_and_zero_loop_retains_prefix() {
    let mut zero = dispatch_mock(true, 0);
    assert_eq!(
        dispatch_4f22c(&mut zero, D1, 0).unwrap_err(),
        Error::DispatchLimit {
            driver: D1,
            budget: 0
        }
    );
    assert!(zero.calls.is_empty());
    assert!(zero.reads.is_empty());

    let mut bounded = dispatch_mock(true, 0);
    bounded.pops = VecDeque::from([Some(0), Some(0)]);
    assert_eq!(
        dispatch_4f22c(&mut bounded, D1, 2).unwrap_err(),
        Error::DispatchLimit {
            driver: D1,
            budget: 2
        }
    );
    assert_eq!(bounded.delay_stores, vec![0, 0]);
    assert_eq!(bounded.calls.len(), 2);
}

#[test]
fn raw_source_anchor_constants_are_not_swapped() {
    assert_eq!(MODE0_HANDLER_TABLE, 0x708C8);
    assert_eq!(MODE1_HANDLER_TABLE, 0x7090C);
}

#[test]
fn due_loop_returns_to_callback_load_without_repeating_entry_reads() {
    let mut mock = Mock::default();
    mock.basic_clock();
    mock.driver(D1, 0x54, 0);
    mock.callback_delay = 2;
    tick_52684(&mut mock, Mock::limits()).unwrap();
    for pc in [0x4FF20, 0x4FF24, 0x4FF28] {
        assert_eq!(mock.reads.iter().filter(|value| **value == pc).count(), 1);
    }
    for pc in [0x4FF3C, 0x4FF4C, 0x4FF50, 0x4FF5C] {
        assert_eq!(mock.reads.iter().filter(|value| **value == pc).count(), 5);
    }
}
