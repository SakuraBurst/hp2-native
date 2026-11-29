//! Camera-zone sound updates on this VM's bound World and retained native sound owner.
use super::*;

/// Explicit caller-local diagnostics and finite native service bound for one `52658` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundZoneInputs {
    /// Original caller-local word passed to the CD SetMode operation, not a RAM snapshot.
    pub parameter_address: u32,
    /// Maximum work for a native SDK wait; exhaustion is an error, not ordinary completion.
    pub budget: usize,
}

impl InitialVm {
    /// Executes `52658/528B4`, deriving the requested mask from this World's live `0x7F280` word.
    /// Foreign-owner rejection precedes all effects; a source or service failure is terminal.
    pub fn update_sound_zone(
        &mut self,
        world: &World,
        inputs: &SoundZoneInputs,
        observe: impl FnMut(crate::sound_native_table::ZoneEvent),
    ) -> Result<(), ActorError> {
        self.check_sound_operation(world)?;
        self.effected = true;
        let result = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?
            .update_zone(world, inputs.parameter_address, inputs.budget, observe);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }
}
