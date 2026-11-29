//! Move-only handoff of the native scene's mutable owners.
//!
//! This container does not construct missing services or declare startup complete. Its input is
//! the actual constructor/reset owner and the retained VM services, including their failure state.
//! A rejected handoff returns all owners without running callbacks, claiming a driver or writing
//! guest state. The application must continue the same driver after consuming this container.

use crate::{
    ActorError, initial_execution::InitialVm, initial_objects::InitialState,
    level_state::LevelState, startup_driver::StartupDriver, world::World,
};

/// Mutable owners transferred together, without a second World or a cloned startup snapshot.
#[derive(hp2_checkpoint::Snapshot)]
pub struct Parts {
    /// Original constructor, pool, scheduler and journal owner.
    pub initial: InitialState,
    /// World containing the original frame payload owner.
    pub world: World,
    /// Current/saved memory that received the constructor setup's reset.
    pub level: LevelState,
    /// Retained resource, sound, text, language and graphics services.
    pub vm: InitialVm,
    /// Retained callback continuations and actual scheduler binding.
    pub driver: StartupDriver,
}

impl Parts {
    /// Non-mutating preflight of a newly reconstructed checkpoint graph. Equal guest addresses
    /// cannot substitute for the shared World/current/VM/driver/graphics identities.
    pub fn validate_checkpoint(&self) -> Result<(), ActorError> {
        self.initial.check_installed_world(&self.world)?;
        if !self.initial.has_bound_level(&self.level) {
            return Err(ActorError::Range(
                "checkpoint current owner mismatch".into(),
            ));
        }
        self.vm.check_runtime_owners(&self.world)?;
        self.vm.check_sound_operation(&self.world)?;
        self.driver
            .check_owners(&self.initial, &self.world, &self.vm)
            .map_err(|e| ActorError::Range(e.to_string()))
    }
}

/// Failed, non-mutating handoff with every incoming owner preserved.
pub struct Rejected {
    /// Identity, service readiness or terminal-state rejection.
    pub error: ActorError,
    /// Unchanged input owners, available for diagnostics or correcting an unclaimed handoff.
    pub parts: Parts,
}

/// One retained native scene. Moving it preserves authority; it deliberately has no `Clone`.
pub struct RunningStartup {
    parts: Parts,
}

impl RunningStartup {
    /// Checks actual owner identities before retaining a constructed scene's mutable state.
    /// This is a storage handoff, not a startup-completion criterion or an implicit initializer.
    pub fn try_new(parts: Parts) -> Result<Self, Box<Rejected>> {
        let checked = (|| {
            parts.initial.check_installed_world(&parts.world)?;
            if !parts.initial.has_bound_level(&parts.level) {
                return Err(ActorError::Range(
                    "native runtime level owner differs from the actual reset owner".into(),
                ));
            }
            parts
                .driver
                .check_owners(&parts.initial, &parts.world, &parts.vm)
                .map_err(|error| ActorError::Range(error.to_string()))?;
            parts.vm.check_runtime_owners(&parts.world)
        })();
        match checked {
            Ok(()) => Ok(Self { parts }),
            Err(error) => Err(Box::new(Rejected { error, parts })),
        }
    }

    /// Read-only World access; observation performs no simulation or rendering work.
    pub const fn world(&self) -> &World {
        &self.parts.world
    }

    /// Read-only current/saved and progress state from the actual reset owner.
    pub const fn level(&self) -> &LevelState {
        &self.parts.level
    }

    /// Consumes the handoff once, moving every owner into the application's native scene state.
    pub fn into_parts(self) -> Parts {
        self.parts
    }
}
