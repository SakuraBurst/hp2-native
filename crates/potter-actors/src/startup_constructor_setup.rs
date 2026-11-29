//! Resource/reset/constructor composition at the explicitly declared pre-Burrow boundary.
//!
//! This executes the accepted loader scalar and LPSX components on their actual owners. It does
//! not recover earlier allocator/current inputs, physical loading chronology, or install scene
//! sound/text/graphics. Callers retain every mutable owner after an error; this one-shot coordinator
//! retains its resource payload and forbids retry of a completed or failing prefix.

use crate::{
    ActorError, initial_loader_globals as globals,
    initial_objects::{InitialConstructionInputs, InitialResource, InitialState},
    initial_resource_owner::InitialResourceOwner,
    level_state::LevelState,
    sound_init::SoundInitAllocator,
    startup_events::StartupEventKind,
    startup_resources::Resources,
    startup_world,
};

mod history;
pub use history::HistoryTransfer;

/// Explicit entry arguments and coordinates whose earlier history is outside this composition.
#[derive(Clone, Copy, Debug)]
pub struct Inputs {
    /// Original four `17644` loader arguments.
    pub loader_arguments: [u32; 4],
    /// Selected language, shared by LPSX and the later `59028` VM-global writes.
    pub language: u32,
    /// Diagnostic identity of the actual current-memory reset epoch.
    pub reset_epoch: u64,
    /// Loaded TPSX base used by the resource-derived animation-table pointer writer.
    pub tpsx_base: u32,
    /// Established constructor residual inputs; values are not supplied by this coordinator.
    pub constructors: InitialConstructionInputs,
}

/// Borrowed live owners. All writes and allocations stay visible if a later operation fails.
pub struct Context<'a> {
    /// Checked immutable WAD and executable resources.
    pub resources: &'a Resources,
    /// Freshly reset pools and frame allocator, before any constructors.
    pub initial: &'a mut InitialState,
    /// Actual current/saved memory and progress owner.
    pub level: &'a mut LevelState,
    /// The inputs subsequently moved into `startup_world::materialize`.
    pub world: &'a mut startup_world::Inputs,
    /// Accepted LPSX allocator entry, advanced by its original allocations.
    pub allocator: &'a mut SoundInitAllocator,
}

/// One source-ordered setup attempt; no reference data or implicit initial values are stored here.
#[derive(Debug, Default)]
pub struct Setup {
    resource: Option<InitialResourceOwner>,
    history: Option<HistoryTransfer>,
    complete: bool,
    terminal: bool,
}

impl Setup {
    /// Creates an unused coordinator without touching any caller owner.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether all constructor and post-constructor scalar operations completed.
    pub const fn is_complete(&self) -> bool {
        self.complete
    }

    /// Whether a source failure forbids another attempt.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }

    /// Resource loader prefix, including partial state after a failure.
    pub const fn resource_owner(&self) -> Option<&InitialResourceOwner> {
        self.resource.as_ref()
    }

    /// Observes the actual preconstructor ledger, including a failed setup's completed prefix.
    pub fn progress_history(&self) -> Option<&crate::progress_history::PendingHistory> {
        self.history.as_ref().and_then(HistoryTransfer::pending)
    }

    /// Moves the original live ledger and its owner capabilities after completed construction.
    pub fn take_progress_history(&mut self) -> Result<HistoryTransfer, ActorError> {
        if !self.complete || self.terminal {
            return Err(error("progress handoff before completed constructor setup"));
        }
        self.history
            .take()
            .ok_or_else(|| error("progress owner already moved"))
    }

    /// Moves the completed resource owner into the shared VM exactly once.
    pub fn take_resource_owner(&mut self) -> Result<InitialResourceOwner, ActorError> {
        if !self.complete || self.terminal {
            return Err(error("resource handoff before completed constructor setup"));
        }
        self.resource
            .take()
            .ok_or_else(|| error("resource owner already moved"))
    }

    /// Applies native writers and constructors once on the supplied owners, preserving failures.
    pub fn run(&mut self, context: Context<'_>, input: Inputs) -> Result<(), ActorError> {
        if self.complete || self.terminal || self.resource.is_some() {
            return Err(error("constructor setup retry"));
        }
        // Reject a caller that already crossed the constructor boundary before any effects.
        context.initial.preconstructor_journal().map_err(error)?;
        self.history = Some(HistoryTransfer::new(
            context.initial,
            context.level,
            input.reset_epoch,
        ));
        self.resource = Some(InitialResourceOwner::new());
        let result = self.run_inner(context, input);
        self.terminal = result.is_err();
        self.complete = result.is_ok();
        result
    }

    fn run_inner(&mut self, context: Context<'_>, input: Inputs) -> Result<(), ActorError> {
        let Context {
            resources,
            initial,
            level,
            world,
            allocator,
        } = context;
        let history = self
            .history
            .as_mut()
            .ok_or_else(|| error("progress owner missing"))?;
        {
            let journal = initial.preconstructor_journal().map_err(error)?;
            globals::clear_preloader_scene_counters(&mut world.engine, |s| {
                journal.record(StartupEventKind::LoaderGlobal(s))
            });
            globals::clear_preloader_frame_state(&mut world.engine, |s| {
                journal.record(StartupEventKind::LoaderGlobal(s))
            });
            let mut history_result = Ok(());
            globals::write_level_reset_fixed_fields(level, &mut world.engine, |s| {
                journal.record(StartupEventKind::LoaderGlobal(s));
                history_result = history_result.clone().and_then(|()| history.observe(s));
            })?;
            history_result?;
        }
        initial
            .reset_current_before_constructors_observed(
                level,
                input.reset_epoch,
                history.pending_mut()?,
            )
            .map_err(error)?;
        {
            let journal = initial.preconstructor_journal().map_err(error)?;
            let mut history_result = Ok(());
            globals::write_loader_prelude(&mut world.engine, level, input.loader_arguments, |s| {
                journal.record(StartupEventKind::LoaderGlobal(s));
                history_result = history_result.clone().and_then(|()| history.observe(s));
            })?;
            history_result?;
            let resource = self
                .resource
                .as_mut()
                .ok_or_else(|| error("resource owner missing"))?;
            resource
                .reset_observed(|event| journal.record(StartupEventKind::Resource(event)))
                .map_err(error)?;
            crate::startup_tpsx_frame_table::publish_flags(
                &mut world.engine.words,
                &resources.tpsx,
                |s| journal.record(StartupEventKind::LoaderGlobal(s)),
            )?;
            globals::write_tpsx_callback_word(&mut world.engine, &resources.tpsx, |s| {
                journal.record(StartupEventKind::LoaderGlobal(s))
            })?;
            crate::startup_tpsx_frame_table::publish(
                &mut world.engine.words,
                &resources.tpsx,
                &resources.scene.textures,
                input.tpsx_base,
                |s| journal.record(StartupEventKind::LoaderGlobal(s)),
            )?;
            globals::write_font_coordinates(&mut world.engine, |s| {
                journal.record(StartupEventKind::LoaderGlobal(s))
            })?;
            resource
                .load_lpsx_observed(&resources.lpsx, input.language, allocator, |event| {
                    journal.record(StartupEventKind::Resource(event))
                })
                .map_err(error)?;
            globals::write_dpsx_callback_word(
                &mut world.engine,
                &resources.scene.dpsx_bytes,
                |s| journal.record(StartupEventKind::LoaderGlobal(s)),
            )?;
            globals::write_dpsx_light_grid(
                &mut world.engine,
                &resources.scene.world,
                world.dpsx_base,
                |s| journal.record(StartupEventKind::LoaderGlobal(s)),
            )?;
            globals::clear_initial_scene_masks(&mut world.engine, |s| {
                journal.record(StartupEventKind::LoaderGlobal(s))
            });
            globals::reset_vm_globals_43c24(&mut world.vm_globals, |s| {
                journal.record(StartupEventKind::LoaderGlobal(s))
            })?;
        }
        initial
            .construct_all(
                InitialResource::new(&resources.scene.dpsx_bytes, &resources.scene.world),
                &resources.executable,
                input.constructors,
            )
            .map_err(error)?;
        let mut journal = initial.take_startup_journal();
        let result = (|| {
            globals::write_vm_language_after_constructors(
                &mut world.vm_globals,
                input.language,
                |s| journal.record(StartupEventKind::LoaderGlobal(s)),
            )?;
            let mut contexts = crate::ui_contexts::UiContexts::unknown();
            contexts.reset_observed(|s| journal.record(StartupEventKind::LoaderGlobal(s)))?;
            world.engine.ui_contexts = Some(contexts);
            Ok(())
        })();
        initial.resume_startup_journal(journal).map_err(error)?;
        result
    }
}

fn error(value: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("startup constructor setup: {value}"))
}
