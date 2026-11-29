pub use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_archive_callbacks;

use startup_archive_callbacks::{
    COMPLETED, GenericOwner, ISSUED, READ_INDEX, RESTART, RING, WRITE_INDEX, dma_complete, sector,
};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Op {
    Read(u32, u32),
    Write(u32, u32, u32),
    Get(u32, u32, u32),
    Poll(u32),
}

#[derive(Clone, Default)]
struct Mock {
    words: BTreeMap<u32, u32>,
    results: VecDeque<u32>,
    attempts: Vec<Op>,
    ops: Vec<Op>,
    fail_at: Option<usize>,
    poll_write_index: Option<u32>,
}

impl Mock {
    fn permit(&mut self, op: Op) -> Result<(), ActorError> {
        let index = self.attempts.len();
        self.attempts.push(op.clone());
        if self.fail_at == Some(index) {
            return Err(ActorError::Range(format!("injected failure {index}")));
        }
        self.ops.push(op);
        Ok(())
    }

    fn with_words(words: &[(u32, u32)]) -> Self {
        Self {
            words: words.iter().copied().collect(),
            ..Self::default()
        }
    }
}

impl GenericOwner for Mock {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.permit(Op::Read(pc, address))?;
        self.words
            .get(&address)
            .copied()
            .ok_or_else(|| ActorError::Range(format!("missing word {address:#x}")))
    }

    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
        self.permit(Op::Write(pc, address, value))?;
        self.words.insert(address, value);
        Ok(())
    }

    fn get_sector61a4c(
        &mut self,
        pc: u32,
        destination: u32,
        words: u32,
    ) -> Result<u32, ActorError> {
        self.permit(Op::Get(pc, destination, words))?;
        Ok(self.results.pop_front().unwrap_or(1))
    }

    fn wait_poll(&mut self, pc: u32) -> Result<(), ActorError> {
        self.permit(Op::Poll(pc))?;
        if let Some(index) = self.poll_write_index {
            self.words.insert(WRITE_INDEX, index);
        }
        Ok(())
    }
}

fn base_words() -> Vec<(u32, u32)> {
    vec![
        (ISSUED, 7),
        (COMPLETED, 7),
        (RESTART, 0),
        (WRITE_INDEX, 0),
        (READ_INDEX, 3),
        (RING, 0x8001_0000),
        (RING + 4, 0x8001_0800),
    ]
}

#[test]
fn masked_error_status_sets_restart_four_without_counter_reads() {
    let mut mock = Mock::default();
    sector(&mut mock, 0x105, 1).unwrap();
    assert_eq!(mock.words.get(&RESTART), Some(&4));
    assert_eq!(mock.ops, vec![Op::Write(0x108E0, RESTART, 4)]);
}

#[test]
fn unequal_in_flight_counters_set_restart_two() {
    let mut mock = Mock::with_words(&[(ISSUED, 8), (COMPLETED, 7)]);
    sector(&mut mock, 0x100, 1).unwrap();
    assert_eq!(mock.words.get(&RESTART), Some(&2));
    assert_eq!(
        mock.ops,
        vec![
            Op::Read(0x108EC, ISSUED),
            Op::Read(0x108F0, COMPLETED),
            Op::Write(0x10900, RESTART, 2),
        ]
    );
}

#[test]
fn nonzero_restart_skips_sector_work() {
    let mut mock = Mock::with_words(&[(ISSUED, 7), (COMPLETED, 7), (RESTART, 3)]);
    sector(&mut mock, 0, 1).unwrap();
    assert_eq!(mock.ops.len(), 3);
    assert_eq!(mock.ops.last(), Some(&Op::Read(0x1090C, RESTART)));
}

#[test]
fn zero_then_nonzero_reloads_mutated_ring_index_and_issues_200_words() {
    let mut mock = Mock::with_words(&base_words());
    mock.results = [0, 1].into();
    mock.poll_write_index = Some(1);
    sector(&mut mock, 0, 2).unwrap();
    assert_eq!(
        mock.ops
            .iter()
            .filter(|op| matches!(op, Op::Get(..)))
            .cloned()
            .collect::<Vec<_>>(),
        vec![
            Op::Get(0x10938, 0x8001_0000, 0x200),
            Op::Get(0x10938, 0x8001_0800, 0x200),
        ]
    );
    assert!(mock.ops.contains(&Op::Read(0x10924, WRITE_INDEX)));
    assert!(mock.ops.contains(&Op::Poll(0x10940)));
    assert_eq!(mock.words.get(&ISSUED), Some(&8));
    assert_eq!(mock.words.get(&COMPLETED), Some(&7));
}

#[test]
fn issued_increment_wraps_only_after_actual_success() {
    let mut words = base_words();
    words.push((ISSUED, u32::MAX));
    words.push((COMPLETED, u32::MAX));
    let mut mock = Mock::with_words(&words);
    sector(&mut mock, 0, 1).unwrap();
    assert_eq!(mock.words.get(&ISSUED), Some(&0));
}

#[test]
fn zero_budget_and_exhaustion_are_explicit_host_policy_errors() {
    for budget in [0, 2] {
        let mut mock = Mock::with_words(&base_words());
        mock.results = [0, 0].into();
        let error = sector(&mut mock, 0, budget).unwrap_err();
        assert!(matches!(error, ActorError::Unsupported { .. }));
        assert!(error.to_string().contains("host retry budget"));
        assert_eq!(
            mock.attempts
                .iter()
                .filter(|op| matches!(op, Op::Get(..)))
                .count(),
            budget as usize
        );
        assert_eq!(mock.words.get(&ISSUED), Some(&7));
    }
}

#[test]
fn dma_restart_skips_all_completion_effects() {
    let mut mock = Mock::with_words(&[(RESTART, 1)]);
    dma_complete(&mut mock).unwrap();
    assert_eq!(mock.ops, vec![Op::Read(0x10968, RESTART)]);
}

#[test]
fn dma_full_ring_wraps_sets_restart_and_still_increments_completed() {
    let mut mock = Mock::with_words(&[
        (RESTART, 0),
        (WRITE_INDEX, 15),
        (READ_INDEX, 0),
        (COMPLETED, u32::MAX),
    ]);
    dma_complete(&mut mock).unwrap();
    assert_eq!(mock.words.get(&WRITE_INDEX), Some(&0));
    assert_eq!(mock.words.get(&RESTART), Some(&1));
    assert_eq!(mock.words.get(&COMPLETED), Some(&0));
    assert_eq!(
        mock.ops,
        vec![
            Op::Read(0x10968, RESTART),
            Op::Read(0x10978, WRITE_INDEX),
            Op::Write(0x10988, WRITE_INDEX, 0),
            Op::Read(0x1098C, WRITE_INDEX),
            Op::Read(0x10990, READ_INDEX),
            Op::Write(0x109A0, RESTART, 1),
            Op::Read(0x109A4, COMPLETED),
            Op::Write(0x109B0, COMPLETED, 0),
        ]
    );
}

#[test]
fn dma_nonfull_ring_does_not_set_restart() {
    let mut mock = Mock::with_words(&[
        (RESTART, 0),
        (WRITE_INDEX, 2),
        (READ_INDEX, 0),
        (COMPLETED, 9),
    ]);
    dma_complete(&mut mock).unwrap();
    assert_eq!(mock.words.get(&WRITE_INDEX), Some(&3));
    assert_eq!(mock.words.get(&RESTART), Some(&0));
    assert_eq!(mock.words.get(&COMPLETED), Some(&10));
}

#[test]
fn sector_success_does_not_manufacture_dma_completion() {
    let mut mock = Mock::with_words(&base_words());
    sector(&mut mock, 0, 1).unwrap();
    assert_eq!(mock.words.get(&ISSUED), Some(&8));
    assert_eq!(mock.words.get(&COMPLETED), Some(&7));
    assert_eq!(mock.words.get(&WRITE_INDEX), Some(&0));
    assert_eq!(mock.words.get(&READ_INDEX), Some(&3));
    assert!(
        !mock
            .ops
            .iter()
            .any(|op| matches!(op, Op::Write(pc, ..) if *pc == 0x109B0))
    );

    dma_complete(&mut mock).unwrap();
    assert_eq!(mock.words.get(&COMPLETED), Some(&8));
}

fn assert_all_failures_preserve_prefix(
    template: Mock,
    run: impl Fn(&mut Mock) -> Result<(), ActorError>,
) {
    let mut success = template.clone();
    run(&mut success).unwrap();
    let expected = success.ops.clone();
    for failure in 0..expected.len() {
        let mut mock = template.clone();
        mock.fail_at = Some(failure);
        let error = run(&mut mock).unwrap_err();
        assert_eq!(
            error,
            ActorError::Range(format!("injected failure {failure}"))
        );
        assert_eq!(mock.ops, expected[..failure]);
        assert_eq!(mock.attempts.last(), expected.get(failure));
    }
}

#[test]
fn every_sector_read_write_call_and_poll_failure_preserves_completed_prefix() {
    let mut mock = Mock::with_words(&base_words());
    mock.results = [0, 1].into();
    mock.poll_write_index = Some(1);
    assert_all_failures_preserve_prefix(mock, |mock| sector(mock, 0, 2));
}

#[test]
fn every_dma_read_and_write_failure_preserves_completed_prefix() {
    let mut mock = Mock::with_words(&base_words());
    mock.words.insert(WRITE_INDEX, 15);
    mock.words.insert(READ_INDEX, 0);
    assert_all_failures_preserve_prefix(mock, dma_complete);
}
