//! Move the actual preconstructor ledger with its constructor and current-memory authority.

use crate::{
    ActorError,
    actor_bootstrap::ObjectId,
    effect_nodes::Store,
    initial_objects::InitialState,
    level_state::LevelState,
    progress_history::{CURRENT_BEGIN, CURRENT_END, HistoryBinding, PendingHistory},
    startup_lifecycle::OwnerKey,
    world::World,
};

/// One-shot live history transfer, issued by the resource/reset/constructor composition.
/// Its private capabilities identify the actual InitialState and LevelState, not guest coordinates.
#[derive(Debug)]
pub struct HistoryTransfer {
    pending: Option<PendingHistory>,
    initial: OwnerKey,
    level: OwnerKey,
}

impl HistoryTransfer {
    pub(crate) fn from_actual_preconstructor(
        initial: &InitialState,
        level: &LevelState,
        pending: PendingHistory,
    ) -> Self {
        Self {
            pending: Some(pending),
            initial: initial.lifecycle_key(),
            level: level.owner_key(),
        }
    }
    pub(super) fn new(initial: &InitialState, level: &LevelState, epoch: u64) -> Self {
        Self {
            pending: Some(PendingHistory::new(epoch)),
            initial: initial.lifecycle_key(),
            level: level.owner_key(),
        }
    }

    /// Read-only completed events before the ledger moves into the installed World.
    pub const fn pending(&self) -> Option<&PendingHistory> {
        self.pending.as_ref()
    }

    pub(super) fn pending_mut(&mut self) -> Result<&mut PendingHistory, ActorError> {
        self.pending
            .as_mut()
            .ok_or_else(|| failure("ledger already transferred"))
    }

    pub(crate) fn observe(&mut self, store: Store) -> Result<(), ActorError> {
        if (CURRENT_BEGIN..CURRENT_END).contains(&store.address) {
            // The source observer proves the completed write. It does not observe the old bytes;
            // leave those unknown instead of deriving an alleged readback from a snapshot.
            self.pending_mut()?
                .observe_completed_current(store, [None; 4])
                .map_err(failure)?;
        }
        Ok(())
    }

    /// Moves the same reset/loader ledger into its installed World and binds actual constructors.
    /// Rejected owner checks leave this transfer and all scene owners unchanged.
    pub fn install(
        &mut self,
        initial: &mut InitialState,
        world: &mut World,
        level: &LevelState,
    ) -> Result<(), ActorError> {
        self.check_pre_world(initial, level)?;
        if !self.initial.matches(&initial.lifecycle_key())
            || !self.level.matches(&level.owner_key())
            || !initial.has_bound_level(level)
            || world.progress_history.is_some()
        {
            return Err(failure("foreign or already installed owner"));
        }
        initial.check_installed_world(world)?;
        if initial.execution_attachment_count() != 0 {
            return Err(failure("history installation after VM attachment"));
        }
        let epoch = self
            .pending
            .as_ref()
            .ok_or_else(|| failure("ledger already transferred"))?
            .epoch();
        let mut bindings = Vec::new();
        for created in initial.objects() {
            let index = initial.world_object_index(created.identity())?;
            let actor = world
                .actor_of(index)
                .ok_or_else(|| failure("constructor actor absent"))?;
            bindings.push(HistoryBinding {
                epoch,
                actor: ObjectId(index),
                record_offset: created.record().offset,
                generation: u64::try_from(actor)
                    .map_err(failure)?
                    .checked_add(1)
                    .ok_or_else(|| failure("actor generation overflow"))?,
            });
        }
        // Validate all actual identities before consuming the live prefix.
        crate::progress_history::ProgressHistory::for_actors(epoch, &bindings).map_err(failure)?;
        let pending = self
            .pending
            .take()
            .ok_or_else(|| failure("ledger already transferred"))?;
        let mut history = pending.into_history(&bindings).map_err(failure)?;
        history.bind_runtime(initial.lifecycle_key(), world, level)?;
        world.progress_history = Some(history);
        initial.bind_installed_history(world)?;
        Ok(())
    }
    pub(crate) fn check_pre_world(
        &self,
        initial: &InitialState,
        level: &LevelState,
    ) -> Result<(), ActorError> {
        if !self.initial.matches(&initial.lifecycle_key())
            || !self.level.matches(&level.owner_key())
            || !initial.has_bound_level(level)
        {
            return Err(failure("foreign pre-World owners"));
        }
        self.pending
            .as_ref()
            .ok_or_else(|| failure("ledger already transferred"))?
            .check_current_owner_bytes(level)
    }
}

fn failure(error: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native startup history: {error}"))
}
