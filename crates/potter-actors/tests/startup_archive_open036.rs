pub use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_archive_open;

use startup_archive_open::{Call, LocalParameter, Owner, close, open};
use std::collections::{BTreeMap, VecDeque};

const COUNT: u32 = 0x7DD94;
const TABLE: u32 = 0x7DD80;
const SECTOR: u32 = 0x7DD68;
const SELECTOR: u32 = 0x7DD74;
const RESTART: u32 = 0x7DD8C;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Op {
    Read(u32, u32),
    Write(u32, u32, u8, u32),
    Call(u32, Call),
}

#[derive(Clone)]
struct Mock {
    words: BTreeMap<u32, u32>,
    calls: VecDeque<(u32, Call, u32)>,
    call_mutations: BTreeMap<usize, Vec<(u32, u32)>>,
    call_index: usize,
    attempts: Vec<Op>,
    ops: Vec<Op>,
    fail_at: Option<usize>,
}

impl Mock {
    fn new() -> Self {
        Self {
            words: [
                (0x7FBF4, 0x1234_5678),
                (COUNT, 1),
                (TABLE, 0x9000),
                (0x9010, (100 << 11) | 3),
                (SECTOR, 999),
                (SELECTOR, 1),
                (RESTART, 0),
            ]
            .into_iter()
            .collect(),
            calls: VecDeque::new(),
            call_mutations: BTreeMap::new(),
            call_index: 0,
            attempts: Vec::new(),
            ops: Vec::new(),
            fail_at: None,
        }
    }

    fn permit(&mut self, op: Op) -> Result<(), ActorError> {
        let index = self.attempts.len();
        self.attempts.push(op.clone());
        if self.fail_at == Some(index) {
            return Err(ActorError::Range(format!("injected failure {index}")));
        }
        self.ops.push(op);
        Ok(())
    }
}

impl Owner for Mock {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.permit(Op::Read(pc, address))?;
        self.words
            .get(&address)
            .copied()
            .ok_or_else(|| ActorError::Range(format!("missing word {address:#x}")))
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.permit(Op::Write(pc, address, width, value))?;
        let old = self.words.get(&address).copied().unwrap_or(0);
        let value = match width {
            1 => (old & !0xFF) | (value & 0xFF),
            2 => (old & !0xFFFF) | (value & 0xFFFF),
            4 => value,
            _ => return Err(ActorError::Range("bad mock width".into())),
        };
        self.words.insert(address, value);
        Ok(())
    }

    fn call(&mut self, pc: u32, call: Call) -> Result<u32, ActorError> {
        self.permit(Op::Call(pc, call))?;
        let (expected_pc, expected_call, result) = self
            .calls
            .pop_front()
            .ok_or_else(|| ActorError::Range(format!("unexpected call {call:?}")))?;
        assert_eq!((pc, call), (expected_pc, expected_call));
        if let Some(mutations) = self.call_mutations.get(&self.call_index) {
            for (address, value) in mutations {
                self.words.insert(*address, *value);
            }
        }
        self.call_index += 1;
        Ok(result)
    }
}

fn success_calls(
    finds: &[u32],
    commands: &[u32],
    selector: u32,
    final_v0: u32,
) -> Vec<(u32, Call, u32)> {
    let mut calls = vec![(
        0x10B54,
        Call::Call619Cc {
            filename: 0x5000,
            flags: 0x5C,
        },
        1,
    )];
    calls.extend(finds.iter().map(|result| {
        (
            0x10B8C,
            Call::Call6194C {
                name: 0x2,
                record: 0,
                size: 12,
            },
            *result,
        )
    }));
    calls.push((
        0x10BDC,
        Call::Call6252C {
            parameters: 0x7DD40,
        },
        0xAAAA_0001,
    ));
    calls.extend(commands.iter().map(|result| {
        (
            0x10C68,
            Call::Call6292C {
                command: 14,
                parameters: LocalParameter::Byte(0x80),
                response: 0x7DD58,
            },
            *result,
        )
    }));
    if selector != 0 {
        calls.push((0x10C88, Call::Call60Ebc { callback: 4 }, 0xBBBB_0002));
    }
    calls.push((0x10C98, Call::Call60Ddc { callback: 0x108C4 }, 0xCCCC_0003));
    calls.push((0x10CA4, Call::Call61A1C { callback: 0x10968 }, final_v0));
    calls
}

fn successful_mock() -> Mock {
    let mut mock = Mock::new();
    mock.calls = success_calls(&[0], &[0, 1], 1, 0xDEAD_BEEF).into();
    // Fill the variable record argument expected by the strict call script.
    if let Some((_, Call::Call6194C { record, .. }, _)) = mock.calls.get_mut(1) {
        *record = 0x9000;
    }
    mock
}

#[test]
fn same_sector_skips_restart_mode_command_and_selector_clear_and_returns_actual_v0() {
    let mut mock = Mock::new();
    mock.words.insert(SECTOR, 0xAAAA_0065);
    mock.words.insert(RESTART, 0x7777);
    mock.words.insert(SELECTOR, 9);
    mock.calls = success_calls(&[0], &[], 1, 0x8123_4567).into();
    if let Some((_, Call::Call6194C { record, .. }, _)) = mock.calls.get_mut(1) {
        *record = 0x9000;
    }
    // The same-sector branch must not make either of these scripted calls.
    mock.calls
        .retain(|(_, call, _)| !matches!(call, Call::Call6292C { .. } | Call::Call60Ebc { .. }));
    assert_eq!(open(&mut mock, 0x5000, 1, 0).unwrap(), 0x8123_4567);
    assert_eq!(mock.words.get(&RESTART), Some(&0x7777));
    assert_eq!(mock.words.get(&SELECTOR), Some(&9));
    assert_eq!(mock.words.get(&0x7DD64), Some(&0x7FD));
    assert!(
        !mock
            .ops
            .iter()
            .any(|op| matches!(op, Op::Write(0x10C3C | 0x10C90, ..)))
    );
    assert_eq!(
        mock.ops.last(),
        Some(&Op::Call(0x10CA4, Call::Call61A1C { callback: 0x10968 }))
    );
}

#[test]
fn new_sector_wraps_retries_command_and_clears_nonzero_selector() {
    let mut mock = successful_mock();
    mock.words.insert(COUNT, u32::MAX);
    mock.words.insert(0x9010, (2 << 11) | 1);
    mock.calls.get_mut(2).unwrap().2 = u32::MAX;
    assert_eq!(open(&mut mock, 0x5000, 1, 2).unwrap(), 0xDEAD_BEEF);
    assert_eq!(mock.words.get(&SECTOR), Some(&1));
    assert_eq!(mock.words.get(&RESTART), Some(&1));
    assert_eq!(mock.words.get(&SELECTOR), Some(&0));
    assert_eq!(mock.words.get(&0x7DD64), Some(&0x7FF));
    let commands: Vec<_> = mock
        .ops
        .iter()
        .filter(|op| matches!(op, Op::Call(_, Call::Call6292C { .. })))
        .collect();
    assert_eq!(commands.len(), 2);
    assert_eq!(
        mock.ops.last(),
        Some(&Op::Call(0x10CA4, Call::Call61A1C { callback: 0x10968 }))
    );
    assert!(mock.calls.is_empty());
}

#[test]
fn zero_selector_new_sector_skips_60ebc_and_its_store() {
    let mut mock = Mock::new();
    mock.words.insert(SELECTOR, 0);
    mock.calls = success_calls(&[0], &[1], 0, 7).into();
    if let Some((_, Call::Call6194C { record, .. }, _)) = mock.calls.get_mut(1) {
        *record = 0x9000;
    }
    assert_eq!(open(&mut mock, 0x5000, 1, 1).unwrap(), 7);
    assert!(!mock.ops.iter().any(|op| matches!(
        op,
        Op::Call(_, Call::Call60Ebc { .. }) | Op::Write(0x10C90, ..)
    )));
}

#[test]
fn nested_calls_reload_count_table_and_record_offset_at_source_sites() {
    let mut mock = Mock::new();
    mock.calls = success_calls(&[1, 0], &[1], 1, 11).into();
    let expected_records = [0x9000, 0xA014];
    for (index, record) in expected_records.into_iter().enumerate() {
        if let Some((_, Call::Call6194C { record: actual, .. }, _)) = mock.calls.get_mut(index + 1)
        {
            *actual = record;
        }
    }
    mock.call_mutations.insert(0, vec![(COUNT, 1)]);
    mock.call_mutations
        .insert(1, vec![(COUNT, 2), (TABLE, 0xA000)]);
    mock.call_mutations
        .insert(2, vec![(COUNT, 3), (TABLE, 0xB000)]);
    mock.words.insert(0xB024, (7 << 11) | 5);
    assert_eq!(open(&mut mock, 0x5000, 2, 1).unwrap(), 11);
    assert!(mock.ops.contains(&Op::Read(0x10B84, TABLE)));
    assert!(mock.ops.contains(&Op::Read(0x10BEC, TABLE)));
    assert!(mock.ops.contains(&Op::Read(0x10BFC, 0xB024)));
    assert_eq!(mock.words.get(&SECTOR), Some(&0xAAAA_0008));
    assert!(mock.ops.iter().any(|op| matches!(
        op,
        Op::Call(0x10B8C, Call::Call6194C { record: 0xA014, .. })
    )));
}

#[test]
fn zero_count_is_not_found_and_returned_fatal_continues() {
    let mut mock = Mock::new();
    mock.words.insert(COUNT, 0);
    mock.calls = [
        (
            0x10B54,
            Call::Call619Cc {
                filename: 0x5000,
                flags: 0x5C,
            },
            0,
        ),
        (
            0x10BC4,
            Call::Call60D9C {
                message: 0x7CB48,
                name: 0x5000,
            },
            9,
        ),
        (0x10BCC, Call::Call110A4, 0),
    ]
    .into();
    mock.fail_at = None;
    // Let the fatal service return: source continues rather than manufacturing an early return.
    mock.calls.push_back((
        0x10BDC,
        Call::Call6252C {
            parameters: 0x7DD40,
        },
        0,
    ));
    mock.calls.push_back((
        0x10C68,
        Call::Call6292C {
            command: 14,
            parameters: LocalParameter::Byte(0x80),
            response: 0x7DD58,
        },
        1,
    ));
    mock.calls
        .push_back((0x10C88, Call::Call60Ebc { callback: 4 }, 0));
    mock.calls
        .push_back((0x10C98, Call::Call60Ddc { callback: 0x108C4 }, 0));
    mock.calls
        .push_back((0x10CA4, Call::Call61A1C { callback: 0x10968 }, 55));
    assert_eq!(open(&mut mock, 0x5000, 0, 1).unwrap(), 55);
    assert!(mock.ops.contains(&Op::Call(
        0x10BDC,
        Call::Call6252C {
            parameters: 0x7DD40
        }
    )));
}

#[test]
fn ordinary_not_found_can_fail_at_fatal_with_completed_diagnostic_prefix() {
    let mut mock = Mock::new();
    mock.calls = [
        (
            0x10B54,
            Call::Call619Cc {
                filename: 0x5000,
                flags: 0x5C,
            },
            1,
        ),
        (
            0x10B8C,
            Call::Call6194C {
                name: 0x2,
                record: 0x9000,
                size: 12,
            },
            1,
        ),
        (
            0x10BC4,
            Call::Call60D9C {
                message: 0x7CB48,
                name: 0x2,
            },
            0,
        ),
        (0x10BCC, Call::Call110A4, 0),
    ]
    .into();
    let fatal_index = 12;
    mock.fail_at = Some(fatal_index);
    let error = open(&mut mock, 0x5000, 1, 1).unwrap_err();
    assert!(error.to_string().contains("injected failure"));
    assert_eq!(
        mock.ops.last(),
        Some(&Op::Call(
            0x10BC4,
            Call::Call60D9C {
                message: 0x7CB48,
                name: 0x2
            }
        ))
    );
    assert!(
        !mock
            .ops
            .iter()
            .any(|op| matches!(op, Op::Call(_, Call::Call6252C { .. })))
    );
}

#[test]
fn null_and_nonnull_open_results_choose_source_name_without_fake_filename_read() {
    for (opened, expected_name) in [(0, 0x5000), (0x3333, 0x3334)] {
        let mut mock = Mock::new();
        mock.calls = success_calls(&[0], &[1], 1, 1).into();
        mock.calls[0].2 = opened;
        if let Some((_, Call::Call6194C { name, record, .. }, _)) = mock.calls.get_mut(1) {
            *name = expected_name;
            *record = 0x9000;
        }
        open(&mut mock, 0x5000, 1, 1).unwrap();
        assert!(mock.ops.contains(&Op::Call(
            0x10B8C,
            Call::Call6194C {
                name: expected_name,
                record: 0x9000,
                size: 12
            }
        )));
    }
}

#[test]
fn search_budget_zero_and_exhaustion_never_fake_a_match() {
    let mut zero = Mock::new();
    zero.calls = [(
        0x10B54,
        Call::Call619Cc {
            filename: 0x5000,
            flags: 0x5C,
        },
        1,
    )]
    .into();
    let error = open(&mut zero, 0x5000, 0, 1).unwrap_err();
    assert!(error.to_string().contains("search"));
    assert!(
        !zero
            .ops
            .iter()
            .any(|op| matches!(op, Op::Call(_, Call::Call6194C { .. })))
    );

    let mut exhausted = Mock::new();
    exhausted.calls = [
        (
            0x10B54,
            Call::Call619Cc {
                filename: 0x5000,
                flags: 0x5C,
            },
            1,
        ),
        (
            0x10B8C,
            Call::Call6194C {
                name: 0x2,
                record: 0x9000,
                size: 12,
            },
            1,
        ),
    ]
    .into();
    exhausted.call_mutations.insert(1, vec![(COUNT, 2)]);
    let error = open(&mut exhausted, 0x5000, 1, 1).unwrap_err();
    assert!(error.to_string().contains("search"));
    assert_eq!(
        exhausted
            .ops
            .iter()
            .filter(|op| matches!(op, Op::Call(_, Call::Call6194C { .. })))
            .count(),
        1
    );
}

#[test]
fn command_budget_zero_and_exhaustion_retain_prefix_without_final_callbacks() {
    for budget in [0, 2] {
        let mut mock = Mock::new();
        mock.calls = success_calls(&[0], &[0, 0], 1, 1).into();
        if let Some((_, Call::Call6194C { record, .. }, _)) = mock.calls.get_mut(1) {
            *record = 0x9000;
        }
        let error = open(&mut mock, 0x5000, 1, budget).unwrap_err();
        assert!(error.to_string().contains("command"));
        assert_eq!(
            mock.ops
                .iter()
                .filter(|op| matches!(op, Op::Call(_, Call::Call6292C { .. })))
                .count(),
            budget as usize
        );
        assert_eq!(mock.words.get(&RESTART), Some(&1));
        assert!(!mock.ops.iter().any(|op| matches!(
            op,
            Op::Call(_, Call::Call60Ddc { .. } | Call::Call61A1C { .. })
        )));
    }
}

#[test]
fn close_reads_unused_word_then_registers_zero_callbacks_in_order() {
    let mut mock = Mock::new();
    mock.calls = [
        (0x10CD4, Call::Call60Ddc { callback: 0 }, 0x1111),
        (0x10CDC, Call::Call61A1C { callback: 0 }, 0x2222),
    ]
    .into();
    assert_eq!(close(&mut mock).unwrap(), 0x2222);
    assert_eq!(
        mock.ops,
        vec![
            Op::Read(0x10CCC, 0x7FBF4),
            Op::Call(0x10CD4, Call::Call60Ddc { callback: 0 }),
            Op::Call(0x10CDC, Call::Call61A1C { callback: 0 }),
        ]
    );
}

fn assert_every_failure_preserves_prefix(
    template: Mock,
    run: impl Fn(&mut Mock) -> Result<u32, ActorError>,
) {
    let mut success = template.clone();
    run(&mut success).unwrap();
    let expected = success.ops.clone();
    assert!(!expected.is_empty());
    for failure in 0..expected.len() {
        let mut mock = template.clone();
        mock.fail_at = Some(failure);
        assert_eq!(
            run(&mut mock).unwrap_err(),
            ActorError::Range(format!("injected failure {failure}"))
        );
        assert_eq!(mock.ops, expected[..failure]);
        assert_eq!(mock.attempts.last(), expected.get(failure));
    }
}

#[test]
fn every_new_sector_read_write_and_nested_failure_preserves_completed_prefix() {
    assert_every_failure_preserves_prefix(successful_mock(), |mock| open(mock, 0x5000, 1, 2));
}

#[test]
fn every_same_sector_and_close_failure_preserves_completed_prefix() {
    let mut same = Mock::new();
    same.words.insert(SECTOR, 0xAAAA_0065);
    same.calls = success_calls(&[0], &[], 0, 1).into();
    if let Some((_, Call::Call6194C { record, .. }, _)) = same.calls.get_mut(1) {
        *record = 0x9000;
    }
    assert_every_failure_preserves_prefix(same, |mock| open(mock, 0x5000, 1, 0));

    let mut closing = Mock::new();
    closing.calls = [
        (0x10CD4, Call::Call60Ddc { callback: 0 }, 0),
        (0x10CDC, Call::Call61A1C { callback: 0 }, 0),
    ]
    .into();
    assert_every_failure_preserves_prefix(closing, close);
}
