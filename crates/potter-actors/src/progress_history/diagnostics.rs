//! Bounded causal provenance, independent of optional complete diagnostic history.
use std::collections::{BTreeMap, BTreeSet};

use super::{ActualEvent, ProgressHistory};
use crate::ActorError;

fn invalid() -> ActorError {
    ActorError::Range("diagnostic provenance references an absent actual event".into())
}

impl ProgressHistory {
    /// Actual event hooks since reset, including diagnostic rows no longer retained.
    pub fn actual_event_count(&self) -> usize {
        self.discarded_actual_events
            .saturating_add(self.actual_events.len())
    }

    /// Last actual writer of this physical bit, including its source and creation identity.
    /// No guest value or host authorization is inferred from this diagnostic access.
    pub fn last_actual_writer(&self, address: u32, bit: u8) -> Option<&ActualEvent> {
        let origin = self
            .physical
            .get(&address)?
            .origins
            .get(usize::from(bit))?
            .as_ref()?;
        self.actual_events.get(*origin)
    }

    /// Keeps the writers needed by every current bit and their causal dependencies.
    /// Boundary inputs and the first actor-history witness also survive, preserving entry guards.
    /// Values, bindings, generation high-water marks, allocators and owner tokens are untouched.
    /// Retained causal indices are remapped together; this is never a complete trace export.
    pub fn compact_diagnostics(&mut self) -> Result<(), ActorError> {
        let mut pending: Vec<_> = self
            .physical
            .values()
            .flat_map(|byte| byte.origins.iter().flatten().copied())
            .collect();
        let mut actor_witness = false;
        for (index, event) in self.actual_events.iter().enumerate() {
            if matches!(event, ActualEvent::BoundaryInput(_)) {
                pending.push(index);
            }
            let actor = matches!(event, ActualEvent::Allocation(_))
                || matches!(event, ActualEvent::Memory(memory) if memory.binding.is_some());
            if actor && !actor_witness {
                pending.push(index);
                actor_witness = true;
            }
        }
        let mut required = BTreeSet::new();
        while let Some(index) = pending.pop() {
            if !required.insert(index) {
                continue;
            }
            match self.actual_events.get(index).ok_or_else(invalid)? {
                ActualEvent::Memory(memory) => {
                    pending.extend(memory.origins.iter().map(|(_, index)| *index))
                }
                ActualEvent::BoundaryInput(input) => {
                    pending.extend(input.previous_origins.iter().flatten().copied())
                }
                _ => {}
            }
        }
        let mapping: BTreeMap<_, _> = required
            .into_iter()
            .enumerate()
            .map(|(new, old)| (old, new))
            .collect();
        let remap = |index: usize| mapping.get(&index).copied().ok_or_else(invalid);
        let mut retained = Vec::with_capacity(mapping.len());
        for &index in mapping.keys() {
            let mut event = self.actual_events.get(index).cloned().ok_or_else(invalid)?;
            match &mut event {
                ActualEvent::Memory(memory) => {
                    for (_, origin) in &mut memory.origins {
                        *origin = remap(*origin)?;
                    }
                }
                ActualEvent::BoundaryInput(input) => {
                    for origin in input.previous_origins.iter_mut().flatten() {
                        *origin = remap(*origin)?;
                    }
                }
                _ => {}
            }
            retained.push(event);
        }
        // All references were validated before changing any retained provenance.
        for byte in self.physical.values_mut() {
            for origin in byte.origins.iter_mut().flatten() {
                *origin = remap(*origin)?;
            }
        }
        self.discarded_actual_events = self
            .discarded_actual_events
            .saturating_add(self.actual_events.len().saturating_sub(retained.len()));
        self.actual_events = retained;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use crate::actor_bootstrap::ObjectId;
    use crate::progress_history::{HistoryBinding, MemoryEvent, MemoryEventKind};

    fn history() -> ProgressHistory {
        ProgressHistory::for_actors(
            7,
            &[HistoryBinding {
                epoch: 7,
                actor: ObjectId(145),
                record_offset: 0xB96A0,
                generation: 1,
            }],
        )
        .unwrap()
    }

    fn event(kind: MemoryEventKind, mask: u8, after: u8, pc: u32) -> MemoryEvent {
        MemoryEvent {
            kind,
            epoch: 7,
            binding: None,
            script_pc: Some(pc),
            script_word: Some(0x175),
            native_pc: 0x16C90,
            reset_call_pc: None,
            address: 0x84542,
            width: 1,
            logical: None,
            masks: [mask, 0, 0, 0],
            before: [None; 4],
            after: [after, 0, 0, 0],
            origins: Vec::new(),
        }
    }

    #[test]
    fn compaction_keeps_each_masked_writer_and_absolute_counts_across_many_reads() {
        let mut h = history();
        h.record_memory(event(MemoryEventKind::Reset, 255, 0, 0x1000));
        h.record_memory(event(MemoryEventKind::Write, 1, 1, 0x1004));
        h.record_memory(event(MemoryEventKind::Write, 128, 128, 0x1008));
        let writers = h.physical[&0x84542].origins;
        for _ in 0..10000 {
            let mut read = event(MemoryEventKind::Read, 255, 129, 0x1010);
            read.origins = writers
                .into_iter()
                .enumerate()
                .map(|(bit, index)| (bit as u8, index.unwrap()))
                .collect();
            h.record_memory(read);
        }
        let count = h.actual_event_count();
        h.compact_diagnostics().unwrap();
        assert_eq!(h.actual_events().len(), 3);
        assert_eq!(h.actual_event_count(), count);
        assert_eq!(h.physical[&0x84542].value, 129);
        for bit in 0..8 {
            let Some(ActualEvent::Memory(writer)) = h.last_actual_writer(0x84542, bit) else {
                panic!("missing writer");
            };
            assert_eq!(
                writer.script_pc,
                Some(if bit == 0 {
                    0x1004
                } else if bit == 7 {
                    0x1008
                } else {
                    0x1000
                })
            );
        }
        h.record_memory(event(MemoryEventKind::Read, 255, 129, 0x1014));
        h.compact_diagnostics().unwrap();
        assert_eq!(h.actual_event_count(), count + 1);
        assert_eq!(h.actual_events().len(), 3);
    }

    #[test]
    fn boundary_dependencies_survive_and_dangling_origins_fail_without_changes() {
        let mut h = history();
        h.record_memory(event(MemoryEventKind::Reset, 255, 0, 0x1000));
        h.actual_events
            .push(ActualEvent::BoundaryInput(super::super::BoundaryInput {
                epoch: 7,
                address: 0x844DD,
                value: 1,
                previous_origins: [Some(0); 8],
            }));
        h.record_memory(event(MemoryEventKind::Write, 255, 1, 0x1004));
        h.compact_diagnostics().unwrap();
        assert_eq!(
            h.actual_events().len(),
            3,
            "boundary still needs old reset writer"
        );
        h.physical.get_mut(&0x84542).unwrap().origins[0] = Some(99999);
        let before = format!("{h:?}");
        assert!(h.compact_diagnostics().is_err());
        assert_eq!(format!("{h:?}"), before);
    }
}
