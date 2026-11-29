//! Reusable source-ordered driver for the initial primary/secondary object sweep.
//!
//! The driver owns callback continuations, not another World, heap or VM. It covers the object
//! selection/callback portion of `0x0003AC34..0x0003AE40`, the complete tick loop, and a
//! state-two outer frame with an explicit caller-supplied renderer boundary.

use std::fmt;
mod frame;
pub(crate) use frame::frontend_texture;
pub use frame::{FrameEvent, FrameInput, FrameOutcome, FrameReport, LeftFrame};

use crate::actor_bootstrap::{FrameId, Resource};
use crate::actor_init::DpsxOffset;
use crate::bootstrap_execution::VmStop;
use crate::effect_nodes::Store;
use crate::initial_execution::{
    InitialExecution, InitialGlobals, InitialRun, InitialVm, StartupInputs,
};
use crate::initial_objects::{GuestObjectLayout, InitialState, PoolObject, ScheduledObject};
use crate::initial_scheduler::Decision;
use crate::level_state::LevelState;
use crate::startup_events::StartupEventKind;
use crate::startup_lifecycle::OwnerKey;
use crate::startup_removal;
use crate::world::World;
use crate::{ActorError, startup_sweep};

/// Phase in which a bound sweep stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum StartupDriverPhase {
    /// Outer frame entry10720.
    FrameBegin,
    /// State-two UI prefix before2930C.
    FrameUi,
    /// Complete28B80 update, whose failures retain their more specific inner phase.
    FrameUpdate,
    /// Camera24C64 after the tick loop.
    FrameCamera,
    /// Visibility within28D7C.
    FrameVisibility,
    /// Caller-supplied renderer boundary inside28D7C.
    FrameDraw,
    /// Single reached20270 tail after drawing.
    FrameTail,
    /// State-two post26568.
    FramePost,
    /// Unpaused23FDC texture-table phase.
    FrameTexture,
    /// Explicit host work duration, delivered by the retained native VBlank clock.
    FrameHostTime,
    /// Source5A66C sound, synchronization and presentation.
    FrameEnd,
    /// Nonzero post return requires the next outer scene lifecycle at10160.
    FrameTransition,
    /// Entry to `28B80` and its accumulator condition.
    TickEntry,
    /// Input edges at `13B20` before a tick's object pass.
    InputEdges,
    /// Scheduler tail at `3AE40`.
    TickTail,
    /// Physics after the object pass.
    Physics,
    /// Actor post phase after physics.
    Post,
    /// Graphics effects after post.
    Effects,
    /// Accumulator/tick-count stores at `28C14/28C20`.
    TickFinish,
    /// The caller's finite tick budget was exhausted before the natural loop exit.
    TickBudget,
    /// Per-object sound service at `28C2C -> 3B954` after the accumulator loop.
    ObjectSound,
    /// Outer sound table service at `28C34 -> 53088`.
    RecordSound,
    /// Object-phase prologue.
    Prologue,
    /// Start of a new list traversal.
    BeginSweep,
    /// Selection of the next live object.
    Select,
    /// Source entry gates.
    Gate,
    /// Successful skip successor handling.
    Skip,
    /// Source removal and its caller-provided release service.
    Remove,
    /// One-time op-CF/native attachment of an actor generation.
    Attach,
    /// Shared-VM callback.
    Callback,
    /// Restoration of the actual startup journal.
    RestoreJournal,
    /// Callback completion and successor handling.
    Complete,
}

impl fmt::Display for StartupDriverPhase {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::FrameBegin => "frame entry",
            Self::FrameUi => "frame UI",
            Self::FrameUpdate => "frame update",
            Self::FrameCamera => "frame camera",
            Self::FrameVisibility => "frame visibility",
            Self::FrameDraw => "frame renderer boundary",
            Self::FrameTail => "frame tail",
            Self::FramePost => "frame post",
            Self::FrameTexture => "frame texture table",
            Self::FrameEnd => "frame end",
            Self::FrameHostTime => "host VBlank work",
            Self::FrameTransition => "outer scene transition",
            Self::TickEntry => "tick entry",
            Self::InputEdges => "input edges",
            Self::TickTail => "tick tail",
            Self::Physics => "physics",
            Self::Post => "post",
            Self::Effects => "effects",
            Self::TickFinish => "tick finish",
            Self::TickBudget => "tick budget",
            Self::ObjectSound => "object sound service",
            Self::RecordSound => "record sound service",
            Self::Prologue => "prologue",
            Self::BeginSweep => "begin sweep",
            Self::Select => "selection",
            Self::Gate => "gate",
            Self::Skip => "skip",
            Self::Remove => "remove",
            Self::Attach => "attach",
            Self::Callback => "callback",
            Self::RestoreJournal => "restore journal",
            Self::Complete => "complete callback",
        };
        formatter.write_str(name)
    }
}

/// A guard rejection or the preserved first source failure.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum StartupDriverError {
    /// InitialState, World, frame owner or an already bound driver belongs to another lifecycle.
    LifecycleOwnerMismatch,
    /// A retry was rejected without mutations after an earlier failure.
    Terminal(Box<StartupDriverError>),
    /// First failure in a bound sweep; its completed mutation prefix remains in the owners.
    Failed {
        /// Operation that failed.
        phase: StartupDriverPhase,
        /// Selected object, when selection had already completed.
        object: Option<PoolObject>,
        /// Original callback error or a source-phase wrapper retaining the underlying diagnostic.
        source: ActorError,
    },
}

impl fmt::Display for StartupDriverError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LifecycleOwnerMismatch => {
                formatter.write_str("startup driver lifecycle owner mismatch")
            }
            Self::Terminal(error) => write!(formatter, "startup driver is terminal: {error}"),
            Self::Failed {
                phase,
                object,
                source,
            } => write!(
                formatter,
                "startup driver {phase} failed for {object:?}: {source}"
            ),
        }
    }
}

impl std::error::Error for StartupDriverError {}

/// Diagnostics of one attempted callback, including a failing callback.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StartupCallbackReport {
    /// Selected pool identity.
    pub object: PoolObject,
    /// Actual World actor generation.
    pub actor: usize,
    /// One-based invocation number of the cached execution.
    pub call: usize,
    /// Ordinary VM fetches in this invocation.
    pub fetches: usize,
    /// Native bridge diagnostics in this invocation.
    pub natives: usize,
    /// Natural stop/yield/wait or the exact failure.
    pub outcome: Result<VmStop, ActorError>,
}

/// Actual per-sweep counters and diagnostics available after success or failure.
#[derive(Clone, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StartupSweepReport {
    /// Objects selected from either live list, including a selection whose later phase failed.
    pub selected: usize,
    /// Actual entry links and gate decisions in selection order, including later failures.
    pub selections: Vec<(PoolObject, crate::initial_scheduler::Selection)>,
    /// Skip branches whose successor advance completed.
    pub skipped: usize,
    /// Removal branches whose source removal call and successor advance completed.
    pub removed: usize,
    /// Callbacks accepted by `InitialState::complete_callback`.
    pub completed_callbacks: usize,
    /// Stores emitted by the actual prologue.
    pub prologue_stores: Vec<Store>,
    /// Removal outcomes in selection order.
    pub removals: Vec<(PoolObject, startup_removal::Outcome)>,
    /// Callback attempts in selection order.
    pub callbacks: Vec<StartupCallbackReport>,
}

/// Completed tick-loop prefix on the same owners, retained even when a later tick fails.
#[derive(Clone, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StartupTickLoopReport {
    /// Sweeps whose tail, physics, post, effects and accumulator stores all completed.
    pub ticks: Vec<StartupSweepReport>,
    /// Whether `28C24` reached the natural accumulator exit.
    pub completed: bool,
}

/// Borrowed owners, resources and explicit inputs needed by one sweep.
///
/// When installed, the retained VM sound owner executes removal releases on its actual table.
/// A component without that owner must supply the explicit logical release callback instead.
pub struct StartupDriverContext<'a, 'resource> {
    /// Constructor, pool, scheduler and startup-journal owner.
    pub initial: &'a mut InitialState,
    /// Unique mutable World and shared heap owner.
    pub world: &'a mut World,
    /// Shared current/saved level memory.
    pub level: &'a mut LevelState,
    /// Unique VM services shared by all callback lifetimes.
    pub shared_vm: &'a mut InitialVm,
    /// Original script resource used only when attaching a new actor generation.
    pub resource: Resource<'resource>,
    /// Retained native PORT bytes for out-of-grid zone aliases, absent in legacy fixtures.
    pub port: Option<crate::visibility::PortAlias<'resource>>,
    /// Read-only live 1EC18 allocation for off-grid mark reads.
    pub mark_tail: Option<&'resource crate::effect_draw::NativeMarkTail>,
    /// Explicit property-157 input for a new execution owner.
    pub globals: InitialGlobals,
    /// Explicit reaching constructor inputs for callbacks.
    pub startup_inputs: StartupInputs,
    /// Guest compatibility layout of the same pools.
    pub object_layout: GuestObjectLayout,
    /// Explicit release boundary used only by components without an installed native sound owner.
    pub release: &'a mut dyn FnMut(&mut World, u8, u32) -> Result<(), ActorError>,
}

#[derive(Debug, hp2_checkpoint::Snapshot)]
struct CachedExecution {
    object: PoolObject,
    execution: InitialExecution,
    frame: FrameId,
    script_anchor: DpsxOffset,
}

/// Callback continuation cache and terminal state for one bound InitialState/World lifecycle.
///
/// InitialState retains this driver's capability after success or failure. Replacing the driver
/// cannot replay a partial input/tail operation or lose cached callback continuations.
#[derive(Debug, Default, hp2_checkpoint::Snapshot)]
pub struct StartupDriver {
    identity: crate::startup_lifecycle::OwnerIdentity,
    initial_owner: Option<OwnerKey>,
    world_owner: Option<OwnerKey>,
    vm_owner: Option<OwnerKey>,
    executions: Vec<CachedExecution>,
    terminal: Option<StartupDriverError>,
    left_scene: bool,
    report: StartupSweepReport,
    tick_loop_report: StartupTickLoopReport,
}

impl StartupDriver {
    /// Creates an empty, unbound driver. No constructors or VM callbacks run here.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a source failure made this driver terminal.
    pub fn is_terminal(&self) -> bool {
        self.terminal.is_some()
    }

    /// Diagnostics of the latest accepted invocation, preserved after its first failure.
    pub const fn report(&self) -> &StartupSweepReport {
        &self.report
    }

    /// Latest tick-loop diagnostics; a successful object sweep alone does not add a complete tick.
    pub const fn tick_loop_report(&self) -> &StartupTickLoopReport {
        &self.tick_loop_report
    }

    /// Runs the unpaused `28B80..28C24` accumulator loop on the bound World and shared services.
    ///
    /// Each tick executes input, primary/secondary callbacks, scheduler tail, physics, post and
    /// effects in source order. The finite budget is an error guard, never a successful cutoff.
    /// Frame-end drawing, VBlank and the later `53088` service are separate caller operations.
    /// The journal remains a declared subset: existing physics/post/effect internals do not yet
    /// emit every original memory store through this interface.
    pub fn run_tick_loop_observed(
        &mut self,
        context: &mut StartupDriverContext<'_, '_>,
        tick_limit: usize,
        mut observe: impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<StartupTickLoopReport, StartupDriverError> {
        self.prepare(context)?;
        self.tick_loop_report = StartupTickLoopReport::default();
        let mut ready =
            self.tick_helper(context, StartupDriverPhase::TickEntry, |world, observer| {
                crate::startup_tick_loop::begin(&mut world.engine, observer)
            })?;
        while ready {
            if self.tick_loop_report.ticks.len() >= tick_limit {
                return self.fail(
                    StartupDriverPhase::TickBudget,
                    None,
                    ActorError::Range(
                        "startup tick budget exhausted before accumulator exit".into(),
                    ),
                );
            }
            self.tick_helper(
                context,
                StartupDriverPhase::InputEdges,
                |world, observer| {
                    crate::startup_tick_loop::input_edges(&mut world.engine, observer)
                },
            )?;
            let sweep = self.run_sweep_observed(context, &mut observe)?;
            self.tick_helper(context, StartupDriverPhase::TickTail, |world, observer| {
                crate::startup_tick_tail::execute(world, observer)
            })?;
            for (phase, operation) in [
                (
                    StartupDriverPhase::Physics,
                    crate::physics::physics_phase as fn(&mut World) -> Result<(), ActorError>,
                ),
                (StartupDriverPhase::Post, crate::post::post_phase),
                (StartupDriverPhase::Effects, crate::effects::tick),
            ] {
                let result = if phase == StartupDriverPhase::Post {
                    crate::post::post_phase_with_tail(context.world, context.mark_tail)
                } else {
                    operation(context.world)
                };
                if let Err(error) = result {
                    return self.fail(phase, None, error);
                }
            }
            ready = self.tick_helper(
                context,
                StartupDriverPhase::TickFinish,
                |world, observer| crate::startup_tick_loop::finish(&mut world.engine, observer),
            )?;
            self.tick_loop_report.ticks.push(sweep);
        }
        self.tick_loop_report.completed = true;
        Ok(self.tick_loop_report.clone())
    }

    /// Executes the unpaused `28B80` update through both post-loop sound services.
    ///
    /// The same journal observes completed object/request writes and native sound mutations,
    /// including a failed call's prefix. Camera, draw and the later `5A66C` frame end remain
    /// separate source phases. A zero-tick unpaused loop still executes both sound services.
    pub fn run_update_observed(
        &mut self,
        context: &mut StartupDriverContext<'_, '_>,
        tick_limit: usize,
        observe: impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<StartupTickLoopReport, StartupDriverError> {
        let report = self.run_tick_loop_observed(context, tick_limit, observe)?;
        let mut journal = context.initial.take_startup_journal();
        let objects =
            context
                .shared_vm
                .service_object_sounds(context.world, context.initial, &mut |event| {
                    journal.record(match event {
                        crate::startup_object_sound::Event::Store(store) => {
                            StartupEventKind::SweepWrite(store)
                        }
                        crate::startup_object_sound::Event::Sound(event) => {
                            StartupEventKind::CallerSound {
                                call_pc: 0x28C2C,
                                event,
                            }
                        }
                    });
                });
        let result = match objects {
            Ok(()) => context
                .shared_vm
                .service_frame_sound(context.world, |event| {
                    journal.record(StartupEventKind::CallerSound {
                        call_pc: 0x28C34,
                        event,
                    });
                })
                .map(|_| ())
                .map_err(|error| (StartupDriverPhase::RecordSound, error)),
            Err(error) => Err((StartupDriverPhase::ObjectSound, error)),
        };
        if let Err(error) = context.initial.resume_startup_journal(journal) {
            return self.fail(
                StartupDriverPhase::RestoreJournal,
                None,
                ActorError::Range(error.to_string()),
            );
        }
        if let Err((phase, error)) = result {
            return self.fail(phase, None, error);
        }
        Ok(report)
    }

    fn tick_helper<T>(
        &mut self,
        context: &mut StartupDriverContext<'_, '_>,
        phase: StartupDriverPhase,
        operation: impl FnOnce(&mut World, &mut dyn FnMut(Store)) -> Result<T, ActorError>,
    ) -> Result<T, StartupDriverError> {
        let mut journal = context.initial.take_startup_journal();
        let result = operation(context.world, &mut |store| {
            journal.record(StartupEventKind::SweepWrite(store))
        });
        if let Err(error) = context.initial.resume_startup_journal(journal) {
            return self.fail(
                StartupDriverPhase::RestoreJournal,
                None,
                ActorError::Range(error.to_string()),
            );
        }
        match result {
            Ok(value) => Ok(value),
            Err(error) => self.fail(phase, None, error),
        }
    }

    pub(crate) fn check_owners(
        &self,
        initial: &InitialState,
        world: &World,
        shared_vm: &InitialVm,
    ) -> Result<(), StartupDriverError> {
        self.guard(initial, world)?;
        initial
            .check_bound_native_history(world)
            .map_err(|_| StartupDriverError::LifecycleOwnerMismatch)?;
        let vm_key = shared_vm.owner_key();
        if !initial.shared_vm_matches(&vm_key)
            || !initial.startup_driver_matches(&self.identity.key())
            || self
                .vm_owner
                .as_ref()
                .is_some_and(|bound| !bound.matches(&vm_key))
        {
            return Err(StartupDriverError::LifecycleOwnerMismatch);
        }
        Ok(())
    }

    fn prepare(
        &mut self,
        context: &mut StartupDriverContext<'_, '_>,
    ) -> Result<(), StartupDriverError> {
        if self.left_scene {
            return Err(StartupDriverError::LifecycleOwnerMismatch);
        }
        self.check_owners(context.initial, context.world, context.shared_vm)?;
        if !context.initial.level_owner_matches(context.level) {
            return Err(StartupDriverError::LifecycleOwnerMismatch);
        }
        let vm_key = context.shared_vm.owner_key();
        if !context.initial.claim_startup_driver(&self.identity.key()) {
            return Err(StartupDriverError::LifecycleOwnerMismatch);
        }
        self.bind(context.world)?;
        self.vm_owner = Some(vm_key);
        Ok(())
    }

    /// Borrows a cached execution for diagnostics without cloning its attachment.
    pub fn execution(&self, object: PoolObject) -> Option<&InitialExecution> {
        self.executions
            .iter()
            .find(|cached| cached.object == object)
            .map(|cached| &cached.execution)
    }

    fn cached_position(&self, object: PoolObject) -> Option<usize> {
        self.executions
            .iter()
            .position(|cached| cached.object == object)
    }

    /// Runs one complete live selection sweep, stopping terminally at the first source failure.
    ///
    /// A new actual actor generation receives one attachment/op-CF execution. Later selections of
    /// that same generation reuse its cached continuation and shared VM. This method does not run
    /// `0x0003AE40..0x0003AF08` or any later physics/post/tail/frame phase.
    pub fn run_sweep(
        &mut self,
        context: &mut StartupDriverContext<'_, '_>,
    ) -> Result<StartupSweepReport, StartupDriverError> {
        self.run_sweep_observed(context, |_, _, _| {})
    }

    /// Runs the same sweep and borrows each completed or failing invocation for diagnostics.
    /// The observer cannot mutate owners or replace the actual callback result.
    pub fn run_sweep_observed(
        &mut self,
        context: &mut StartupDriverContext<'_, '_>,
        mut observe: impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<StartupSweepReport, StartupDriverError> {
        self.prepare(context)?;
        self.report = StartupSweepReport::default();

        let mut journal = context.initial.take_startup_journal();
        let mut prologue_stores = Vec::new();
        let prologue = startup_sweep::begin(context.world, |store| {
            prologue_stores.push(store);
            journal.record(StartupEventKind::SweepWrite(store));
        });
        self.report.prologue_stores = prologue_stores;
        if let Err(error) = context.initial.resume_startup_journal(journal) {
            return self.fail(
                StartupDriverPhase::RestoreJournal,
                None,
                ActorError::Range(error.to_string()),
            );
        }
        if let Err(error) = prologue {
            return self.fail(StartupDriverPhase::Prologue, None, error);
        }
        if let Err(error) = context.initial.begin_live_sweep(context.world) {
            return self.fail(
                StartupDriverPhase::BeginSweep,
                None,
                ActorError::Range(error.to_string()),
            );
        }

        loop {
            let selected = match context.initial.begin_next_live_object(context.world) {
                Ok(Some(selected)) => selected,
                Ok(None) => return Ok(self.report.clone()),
                Err(error) => {
                    return self.fail(
                        StartupDriverPhase::Select,
                        None,
                        ActorError::Range(error.to_string()),
                    );
                }
            };
            let object = selected.object;
            self.report.selected = self.report.selected.saturating_add(1);
            let gate = match context.initial.gate_pending_world_object(context.world) {
                Ok(gate) => gate,
                Err(error) => return self.fail(StartupDriverPhase::Gate, Some(object), error),
            };
            self.report.selections.push((object, gate));
            match gate.decision {
                Decision::Skip { .. } => {
                    if let Err(error) = context.initial.complete_live_skip(context.world) {
                        return self.fail(
                            StartupDriverPhase::Skip,
                            Some(object),
                            ActorError::Range(error.to_string()),
                        );
                    }
                    self.report.skipped = self.report.skipped.saturating_add(1);
                }
                Decision::Remove => {
                    let removal = if context.shared_vm.sound_owner().is_some() {
                        context
                            .initial
                            .remove_pending_live_object_native(context.world, context.shared_vm)
                    } else {
                        context
                            .initial
                            .remove_pending_live_object(context.world, context.release)
                    };
                    let outcome = match removal {
                        Ok(outcome) => outcome,
                        Err(error) => {
                            return self.fail(StartupDriverPhase::Remove, Some(object), error);
                        }
                    };
                    if let Some(position) = self.cached_position(object) {
                        self.executions.remove(position);
                    }
                    self.report.removed = self.report.removed.saturating_add(1);
                    self.report.removals.push((object, outcome));
                }
                Decision::Callbacks { .. } => {
                    self.run_callback(context, &selected, &mut observe)?;
                }
            }
        }
    }

    fn guard(&self, initial: &InitialState, world: &World) -> Result<(), StartupDriverError> {
        let matches = initial.live_owner_matches(world)
            && world.heap.frame_blocks().is_some_and(|frames| {
                frames.initial_owner_key().is_some_and(|initial_key| {
                    self.initial_owner
                        .as_ref()
                        .is_none_or(|bound| bound.matches(&initial_key))
                }) && self
                    .world_owner
                    .as_ref()
                    .is_none_or(|bound| bound.matches(&world.lifecycle.key()))
            });
        if !matches {
            return Err(StartupDriverError::LifecycleOwnerMismatch);
        }
        if let Some(error) = &self.terminal {
            return Err(StartupDriverError::Terminal(Box::new(error.clone())));
        }
        Ok(())
    }

    fn bind(&mut self, world: &World) -> Result<(), StartupDriverError> {
        if self.initial_owner.is_some() {
            return Ok(());
        }
        let initial_owner = world
            .heap
            .frame_blocks()
            .and_then(|frames| frames.initial_owner_key())
            .ok_or(StartupDriverError::LifecycleOwnerMismatch)?;
        self.initial_owner = Some(initial_owner);
        self.world_owner = Some(world.lifecycle.key());
        Ok(())
    }

    fn fail<T>(
        &mut self,
        phase: StartupDriverPhase,
        object: Option<PoolObject>,
        source: ActorError,
    ) -> Result<T, StartupDriverError> {
        let error = StartupDriverError::Failed {
            phase,
            object,
            source,
        };
        self.terminal = Some(error.clone());
        Err(error)
    }

    fn run_callback(
        &mut self,
        context: &mut StartupDriverContext<'_, '_>,
        selected: &ScheduledObject,
        observe: &mut impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<(), StartupDriverError> {
        let object = selected.object;
        let index = match context.initial.world_object_index(object) {
            Ok(index) => index,
            Err(error) => {
                return self.fail(
                    StartupDriverPhase::Attach,
                    Some(object),
                    ActorError::Range(error.to_string()),
                );
            }
        };
        let actor = context.world.actor_of(index);
        let cached = self
            .cached_position(object)
            .and_then(|position| self.executions.get(position))
            .is_some_and(|cached| {
                Some(cached.execution.actor()) == actor
                    && cached.execution.record() == selected.record
                    && cached.frame == selected.frame
                    && cached.script_anchor == selected.script_anchor
            });
        if !cached {
            if let Some(position) = self.cached_position(object) {
                self.executions.remove(position);
            }
            let execution = match context.initial.attach_selected_execution(
                context.resource,
                selected,
                context.world,
                context.globals.clone(),
                context.object_layout,
            ) {
                Ok(execution) => execution,
                Err(error) => {
                    return self.fail(
                        StartupDriverPhase::Attach,
                        Some(object),
                        ActorError::Range(error.to_string()),
                    );
                }
            };
            self.executions.push(CachedExecution {
                object,
                execution,
                frame: selected.frame,
                script_anchor: selected.script_anchor,
            });
        }

        let journal = context.initial.take_startup_journal();
        let cached = self
            .cached_position(object)
            .and_then(|position| self.executions.get_mut(position));
        let mut run = match cached {
            Some(cached) => cached.execution.run_with_shared_vm(
                context.world,
                context.level,
                context.initial,
                context.startup_inputs,
                context.shared_vm,
                journal,
            ),
            None => {
                return self.fail(
                    StartupDriverPhase::Callback,
                    Some(object),
                    ActorError::Range("startup driver cache insertion missing".into()),
                );
            }
        };
        if let Some(cached) = self
            .cached_position(object)
            .and_then(|position| self.executions.get(position))
        {
            observe(context.world, &cached.execution, &run);
        }
        let journal = run.take_startup_journal();
        if let Err(error) = context.initial.resume_startup_journal(journal) {
            return self.fail(
                StartupDriverPhase::RestoreJournal,
                Some(object),
                ActorError::Range(error.to_string()),
            );
        }
        let cached = self
            .cached_position(object)
            .and_then(|position| self.executions.get(position));
        let execution = match cached {
            Some(cached) => &cached.execution,
            None => {
                return self.fail(
                    StartupDriverPhase::Callback,
                    Some(object),
                    ActorError::Range("startup driver cached execution missing".into()),
                );
            }
        };
        self.report.callbacks.push(StartupCallbackReport {
            object,
            actor: execution.actor(),
            call: run.call,
            fetches: run.fetches.len(),
            natives: run.natives.len(),
            outcome: run.outcome.clone(),
        });
        if let Err(error) = run.outcome.clone() {
            return self.fail(StartupDriverPhase::Callback, Some(object), error);
        }
        if let Err(error) = context
            .initial
            .complete_callback(execution, &run, context.world)
        {
            return self.fail(
                StartupDriverPhase::Complete,
                Some(object),
                ActorError::Range(error.to_string()),
            );
        }
        self.report.completed_callbacks = self.report.completed_callbacks.saturating_add(1);
        Ok(())
    }
}
