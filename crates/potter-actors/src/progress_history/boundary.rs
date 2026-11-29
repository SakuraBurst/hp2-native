//! Explicit prewindow input provenance, separate from completed native writes.

use super::{ActualEvent, INTERACTION_RESET_BEGIN, PhysicalByte, ProgressHistory};
use crate::{ActorError, level_state::LevelState};

/// One explicitly declared pre-Burrow current byte, distinct from an executed native writer.
/// Its producer belongs to the preceding script, outside this native execution window.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct BoundaryInput {
    /// Actual reset epoch to which this input belongs.
    pub epoch: u64,
    /// Selected-scene/previous-loader tuple, prior visit, byte0, progress bytes or prior-scene counters.
    pub address: u32,
    /// Actual incoming value read from the shared current-memory owner.
    pub value: u8,
    /// Earlier causal origins superseded by this explicitly external input.
    pub previous_origins: [Option<usize>; 8],
}

impl ProgressHistory {
    /// Records the already supplied, documented pre-Burrow byte-zero input without writing memory.
    /// This cannot admit bytes 100/101 or disguise the external input as a native writer.
    pub fn record_preburrow_byte_zero_input(
        &mut self,
        level: &LevelState,
    ) -> Result<(), ActorError> {
        self.check_runtime_level(level)?;
        if !self.actual_reset_complete()
            || self.actual_events.iter().any(|event| match event {
                ActualEvent::Memory(event) => event.binding.is_some(),
                ActualEvent::ResetRange(_) => false,
                ActualEvent::Allocation(_) | ActualEvent::BoundaryInput(_) => true,
            })
        {
            return Err(failure("input must precede actor history exactly once"));
        }
        let value = level.read_interaction_fixed(0).map_err(failure)?;
        if value != 0x1000 {
            return Err(failure(
                "historical startup byte-zero input differs from declared value one",
            ));
        }
        let index = self.actual_events.len();
        let previous_origins = self
            .physical
            .get(&INTERACTION_RESET_BEGIN)
            .map_or([None; 8], |byte| byte.origins);
        self.actual_events
            .push(ActualEvent::BoundaryInput(BoundaryInput {
                epoch: self.binding().epoch,
                address: INTERACTION_RESET_BEGIN,
                value: 1,
                previous_origins,
            }));
        self.physical.insert(
            INTERACTION_RESET_BEGIN,
            PhysicalByte {
                value: 1,
                origins: [Some(index); 8],
            },
        );
        Ok(())
    }
}

fn failure(error: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("explicit startup current input: {error}"))
}

impl super::PendingHistory {
    /// Record the twenty-two bytes of the declared incoming scalars from the preceding scene. This is
    /// crate-private: only the preconstructor boundary may admit them, after its real reset and
    /// before loader writes. No interaction100/101 input is admitted.
    pub(crate) fn record_preburrow_inputs(&mut self, level: &LevelState) -> Result<(), ActorError> {
        if !self.actual_reset_complete
            || self
                .actual_events
                .iter()
                .any(|e| matches!(e, ActualEvent::BoundaryInput(_)))
        {
            return Err(failure(
                "historical startup inputs require completed reset exactly once",
            ));
        }
        let memory = level
            .initial_memory()
            .ok_or_else(|| failure("missing current owner"))?;
        let inputs = [
            (0x844C0, 0),
            (0x844C1, 1),
            (0x844C2, 2),
            (0x844C3, 0),
            (0x844C4, 1),
            (0x844C5, 0),
            (0x844CE, 255),
            (0x844CF, 255),
            (0x844D6, 127),
            (0x844D8, 1),
            (0x84AA9, 1),
            (0x844DD, 1),
            (0x84718, 8),
            (0x84741, 16),
            (0x8485C, 0),
            (0x8485D, 16),
            (0x8485E, 0),
            (0x8485F, 0),
            (0x84A88, 0xD9),
            (0x84A89, 0x0E),
            (0x84A8A, 0),
            (0x84A8B, 0),
        ];
        for (address, expected) in inputs {
            if memory.read_current_u8(address).map_err(failure)? != expected {
                return Err(failure(
                    "historical startup current input differs from declared scenario",
                ));
            }
        }
        for (address, value) in inputs {
            let index = self.actual_events.len();
            let previous_origins = self.physical.get(&address).map_or([None; 8], |b| b.origins);
            self.actual_events
                .push(ActualEvent::BoundaryInput(BoundaryInput {
                    epoch: self.epoch,
                    address,
                    value,
                    previous_origins,
                }));
            self.physical.insert(
                address,
                PhysicalByte {
                    value,
                    origins: [Some(index); 8],
                },
            );
        }
        Ok(())
    }
}
