use std::collections::BTreeMap;

use crate::effect_nodes::Store;

use super::{
    ActualEvent, HistoryBinding, HistoryError, INTERACTION_RESET_BEGIN, INTERACTION_RESET_END,
    LogicalAccess, MemoryEvent, MemoryEventKind, OneByteEvent, PhysicalByte, ProgressHistory,
    RESET_MEMSET_PC, RESET_RANGES, RESET_STORE_PC, ResetRangeEvent, record_memory,
    validate_current_range,
};

/// Actor-less startup history which observes completed physical stores before actors are created.
///
/// The caller owns and has already mutated current memory. This value never applies a reset or a
/// loader write itself. It is intentionally not cloneable: [`Self::into_history`] moves the one
/// event stream and physical-origin map into the actor-bound ledger.
#[derive(Debug)]
pub struct PendingHistory {
    pub(super) epoch: u64,
    pub(super) actual_events: Vec<ActualEvent>,
    discarded_actual_events: usize,
    pub(super) physical: BTreeMap<u32, PhysicalByte>,
    next_reset_range: usize,
    next_reset_address: u32,
    pub(super) actual_reset_complete: bool,
}

impl PendingHistory {
    pub(crate) fn check_current_owner_bytes(
        &self,
        level: &crate::level_state::LevelState,
    ) -> Result<(), crate::ActorError> {
        let memory = level.initial_memory().ok_or_else(|| {
            crate::ActorError::Range("pending history current owner missing".into())
        })?;
        for (&address, byte) in &self.physical {
            let actual = memory
                .read_current_u8(address)
                .map_err(|e| crate::ActorError::Range(e.to_string()))?;
            if actual != byte.value {
                return Err(crate::ActorError::Range(format!(
                    "pending history unobserved current mutation at{address:X}"
                )));
            }
        }
        Ok(())
    }
    /// Starts observation of one initialization epoch before any constructed actor exists.
    pub fn new(epoch: u64) -> Self {
        Self {
            epoch,
            actual_events: Vec::new(),
            discarded_actual_events: 0,
            physical: BTreeMap::new(),
            next_reset_range: 0,
            next_reset_address: RESET_RANGES.first().map_or(0, |range| range.begin),
            actual_reset_complete: false,
        }
    }

    pub(crate) const fn reset_complete(&self) -> bool {
        self.actual_reset_complete
    }

    /// Initialization epoch shared by the pending and installed ledgers.
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Actual observed hooks, including causal rows compacted before a scene handoff.
    pub fn actual_event_count(&self) -> usize {
        self.discarded_actual_events
            .saturating_add(self.actual_events.len())
    }
    /// Retained chronological observations, including actor-less loader writes.
    pub fn actual_events(&self) -> &[ActualEvent] {
        &self.actual_events
    }

    /// Observes one already-completed reset `SB`, enforcing the exact 1380-byte source order.
    pub fn observe_completed_reset(
        &mut self,
        call_pc: u32,
        address: u32,
        before: impl Into<Option<u8>>,
    ) -> Result<(), HistoryError> {
        if self.actual_reset_complete {
            return Err(HistoryError::ResetAlreadyApplied { epoch: self.epoch });
        }
        let range = RESET_RANGES
            .get(self.next_reset_range)
            .copied()
            .ok_or(HistoryError::ResetAlreadyApplied { epoch: self.epoch })?;
        if address != self.next_reset_address || call_pc != range.call_pc {
            return Err(HistoryError::ResetObservation {
                expected_address: self.next_reset_address,
                actual_address: address,
                expected_call_pc: range.call_pc,
                actual_call_pc: call_pc,
            });
        }
        let next_address = address
            .checked_add(1)
            .ok_or(HistoryError::ResetRange { address })?;
        let range_complete = next_address == range.end;
        let next_range = if range_complete {
            self.next_reset_range
                .checked_add(1)
                .ok_or(HistoryError::ResetRange { address })?
        } else {
            self.next_reset_range
        };
        let following_address = if range_complete {
            RESET_RANGES
                .get(next_range)
                .map_or(next_address, |next| next.begin)
        } else {
            next_address
        };
        let completes_reset = range_complete && next_range == RESET_RANGES.len();

        let logical = if (INTERACTION_RESET_BEGIN..INTERACTION_RESET_END).contains(&address) {
            Some(LogicalAccess::Byte(
                address.wrapping_sub(INTERACTION_RESET_BEGIN) as i32,
            ))
        } else {
            None
        };
        record_memory(
            &mut self.actual_events,
            &mut self.physical,
            MemoryEvent::one_byte(OneByteEvent {
                kind: MemoryEventKind::Reset,
                epoch: self.epoch,
                binding: None,
                site: None,
                reset_call_pc: Some(call_pc),
                address,
                logical,
                mask: 0xFF,
                before: before.into(),
                after: 0,
                origins: [None; 8],
            }),
        );
        if range_complete {
            self.actual_events
                .push(ActualEvent::ResetRange(ResetRangeEvent {
                    epoch: self.epoch,
                    range,
                    bytes: range.end.wrapping_sub(range.begin) as usize,
                    memset_pc: RESET_MEMSET_PC,
                    store_pc: RESET_STORE_PC,
                }));
        }
        self.next_reset_range = next_range;
        self.next_reset_address = following_address;
        self.actual_reset_complete = completes_reset;
        Ok(())
    }

    pub(crate) fn observe_saved_restore(
        &mut self,
        store: Store,
        known: u8,
        before: [Option<u8>; 4],
    ) -> Result<(), HistoryError> {
        validate_current_range(store.address, 4)?;
        // A copied unknown byte invalidates the old current value and its reaching writer.
        for lane in 0..4 {
            if known & (1 << lane) == 0 {
                self.physical.remove(&store.address.wrapping_add(lane));
            }
        }
        record_memory(
            &mut self.actual_events,
            &mut self.physical,
            MemoryEvent {
                kind: MemoryEventKind::Write,
                epoch: self.epoch,
                binding: None,
                script_pc: None,
                script_word: None,
                native_pc: store.pc,
                reset_call_pc: None,
                address: store.address,
                width: 4,
                logical: None,
                masks: std::array::from_fn(|i| if known & (1 << i) != 0 { 0xFF } else { 0 }),
                before,
                after: store.value.to_le_bytes(),
                origins: Vec::new(),
            },
        );
        Ok(())
    }

    /// Observes a validated, already-completed loader/current store without an actor binding.
    pub fn observe_completed_current(
        &mut self,
        store: Store,
        before: [Option<u8>; 4],
    ) -> Result<(), HistoryError> {
        let width = usize::from(store.width);
        if !matches!(store.width, 1 | 2 | 4) {
            return Err(HistoryError::CurrentAddress {
                address: store.address,
                width: store.width,
            });
        }
        validate_current_range(store.address, width)?;
        let alignment = match store.width {
            1 => 1,
            2 => 2,
            4 => 4,
            _ => 1,
        };
        if !store.address.is_multiple_of(alignment) {
            return Err(HistoryError::CurrentAddress {
                address: store.address,
                width: store.width,
            });
        }
        let bytes = store.value.to_le_bytes();
        record_memory(
            &mut self.actual_events,
            &mut self.physical,
            MemoryEvent {
                kind: MemoryEventKind::Write,
                epoch: self.epoch,
                binding: None,
                script_pc: None,
                script_word: None,
                native_pc: store.pc,
                reset_call_pc: None,
                address: store.address,
                width: store.width,
                logical: None,
                masks: std::array::from_fn(|index| if index < width { 0xFF } else { 0 }),
                before: std::array::from_fn(|index| {
                    if index < width {
                        before.get(index).copied().flatten()
                    } else {
                        None
                    }
                }),
                after: std::array::from_fn(|index| {
                    if index < width {
                        bytes.get(index).copied().map_or(0, |value| value)
                    } else {
                        0
                    }
                }),
                origins: Vec::new(),
            },
        );
        Ok(())
    }

    /// Moves the observed startup stream into an actor-bound ledger after actual construction.
    pub fn into_history(
        self,
        bindings: &[HistoryBinding],
    ) -> Result<ProgressHistory, HistoryError> {
        if !self.actual_reset_complete {
            return Err(HistoryError::IncompleteReset {
                epoch: self.epoch,
                observed_ranges: self.next_reset_range,
                expected_ranges: RESET_RANGES.len(),
            });
        }
        let mut history =
            ProgressHistory::from_pending(self.epoch, bindings, self.actual_events, self.physical)?;
        history.discarded_actual_events = self.discarded_actual_events;
        Ok(history)
    }
}

impl ProgressHistory {
    pub(crate) fn check_current_bytes(
        &self,
        level: &crate::level_state::LevelState,
    ) -> Result<(), crate::ActorError> {
        self.check_runtime_level(level)?;
        let memory = level
            .initial_memory()
            .ok_or_else(|| crate::ActorError::Range("current memory missing".into()))?;
        for (&address, byte) in &self.physical {
            if memory
                .read_current_u8(address)
                .map_err(|e| crate::ActorError::Range(e.to_string()))?
                != byte.value
            {
                return Err(crate::ActorError::Range(format!(
                    "unobserved current mutation at{address:X}"
                )));
            }
        }
        Ok(())
    }
    pub(crate) fn into_pending_for_scene(self) -> Result<PendingHistory, crate::ActorError> {
        if !self.actual_reset_complete || self.runtime_binding.is_none() {
            return Err(crate::ActorError::Range(
                "scene transfer lacks native reset authority".into(),
            ));
        }
        Ok(PendingHistory {
            epoch: self.binding.epoch,
            actual_events: self.actual_events,
            discarded_actual_events: self.discarded_actual_events,
            physical: self.physical,
            next_reset_range: RESET_RANGES.len(),
            next_reset_address: RESET_RANGES.last().map_or(0, |r| r.end),
            actual_reset_complete: true,
        })
    }
}

#[cfg(test)]
mod saved_restore050 {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    #[test]
    fn sparse_saved_copy_removes_old_current_writers_for_unknown_lanes() {
        let mut h = PendingHistory::new(1);
        let mut store = Store {
            pc: 0x100,
            address: super::super::CURRENT_BEGIN,
            width: 4,
            value: 0xAABBCCDD,
        };
        h.observe_completed_current(store, [None; 4]).unwrap();
        store.pc = 0x282E4;
        store.value = 0x12345678;
        h.observe_saved_restore(
            store,
            0b0101,
            [Some(0xDD), Some(0xCC), Some(0xBB), Some(0xAA)],
        )
        .unwrap();
        assert!(h.physical.contains_key(&store.address));
        assert!(h.physical.contains_key(&(store.address + 2)));
        assert!(!h.physical.contains_key(&(store.address + 1)));
        assert!(!h.physical.contains_key(&(store.address + 3)));
        let ActualEvent::Memory(e) = h.actual_events.last().unwrap() else {
            panic!("memory event");
        };
        assert_eq!(e.masks, [0xFF, 0, 0xFF, 0]);
        assert_eq!(e.native_pc, 0x282E4);
    }
}
