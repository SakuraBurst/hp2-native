//! Host capabilities for a ledger moved from actual reset/constructors to one World.

use super::ProgressHistory;
use crate::{
    ActorError,
    level_state::LevelState,
    startup_lifecycle::{OwnerIdentity, OwnerKey},
    world::World,
};

#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub(super) struct RuntimeBinding {
    identity: OwnerIdentity,
    authorized: OwnerKey,
    initial: OwnerKey,
    world: OwnerKey,
    level: OwnerKey,
}

impl ProgressHistory {
    /// Executes an actor-less native current store on the bound level. The event retains actual
    /// pre-store validity and source width, and establishes the same per-bit provenance as VM writes.
    pub(crate) fn write_native_current(
        &mut self,
        store: crate::effect_nodes::Store,
        level: &mut LevelState,
    ) -> Result<(), ActorError> {
        use super::{CurrentAccessWidth, CurrentMemory, MemoryEvent, MemoryEventKind};
        self.check_runtime_level(level)?;
        self.require_actual_reset(store.pc)
            .map_err(|e| ActorError::Range(e.to_string()))?;
        let width = match store.width {
            1 => CurrentAccessWidth::Byte,
            2 => CurrentAccessWidth::Halfword,
            4 => CurrentAccessWidth::Word,
            _ => return Err(ActorError::Range("native current store width".into())),
        };
        super::validate_current_range(store.address, usize::from(store.width))
            .map_err(|e| ActorError::Range(e.to_string()))?;
        if !store.address.is_multiple_of(u32::from(store.width)) {
            return Err(ActorError::Range("native current store alignment".into()));
        }
        let memory = level
            .initial_memory_mut()
            .ok_or_else(|| ActorError::Range("native current store has no memory owner".into()))?;
        let mut before = [None; 4];
        let mut after = [0; 4];
        let mut masks = [0; 4];
        for (lane, (((before, after), mask), byte)) in before
            .iter_mut()
            .zip(after.iter_mut())
            .zip(masks.iter_mut())
            .zip(store.value.to_le_bytes())
            .take(usize::from(store.width))
            .enumerate()
        {
            *before = memory
                .current_byte(store.address + lane as u32)
                .map_err(|e| ActorError::Range(e.to_string()))?;
            *after = byte;
            *mask = 0xFF;
        }
        memory
            .write_current(store.address, width, store.value)
            .map_err(|e| ActorError::Range(e.to_string()))?;
        self.record_memory(MemoryEvent {
            kind: MemoryEventKind::Write,
            epoch: self.binding.epoch,
            binding: None,
            script_pc: None,
            script_word: None,
            native_pc: store.pc,
            reset_call_pc: None,
            address: store.address,
            width: store.width,
            logical: None,
            masks,
            before,
            after,
            origins: Vec::new(),
        });
        Ok(())
    }

    pub(crate) fn check_runtime_level(&self, level: &LevelState) -> Result<(), ActorError> {
        if let Some(binding) = &self.runtime_binding
            && (!binding.level.matches(&level.owner_key())
                || !binding.identity.key().matches(&binding.authorized))
        {
            return Err(failure());
        }
        Ok(())
    }

    pub(crate) fn bind_runtime(
        &mut self,
        initial: OwnerKey,
        world: &World,
        level: &LevelState,
    ) -> Result<(), ActorError> {
        if self.runtime_binding.is_some() || !self.actual_reset_complete() {
            return Err(failure());
        }
        let identity = OwnerIdentity::default();
        let authorized = identity.key();
        self.runtime_binding = Some(RuntimeBinding {
            identity,
            authorized,
            initial,
            world: world.lifecycle.key(),
            level: level.owner_key(),
        });
        Ok(())
    }

    pub(crate) fn check_runtime_world(
        &self,
        world: &World,
        level: Option<&LevelState>,
    ) -> Result<(), ActorError> {
        let Some(binding) = &self.runtime_binding else {
            return Ok(());
        };
        if !binding.identity.key().matches(&binding.authorized)
            || !binding.world.matches(&world.lifecycle.key())
            || level.is_some_and(|level| !binding.level.matches(&level.owner_key()))
        {
            return Err(failure());
        }
        Ok(())
    }

    pub(crate) fn check_runtime_initial(
        &self,
        initial: &OwnerKey,
        world: &World,
    ) -> Result<(), ActorError> {
        let binding = self.runtime_binding.as_ref().ok_or_else(failure)?;
        if !binding.initial.matches(initial) {
            return Err(failure());
        }
        self.check_runtime_world(world, None)
    }
}

fn failure() -> ActorError {
    ActorError::Range("native progress history lifecycle owner mismatch".into())
}
