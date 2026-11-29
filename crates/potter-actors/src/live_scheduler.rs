//! Entry gates and repeatable selections over the installed World, without object snapshots.

use super::{InitialState, ObjectId, PoolKind, PoolObject, SchedulerError};
use crate::ActorError;
use crate::effect_nodes::Store;
use crate::initial_scheduler::{self, AdvanceSource, Decision, GateOwner, Selection};
use crate::startup_events::{StartupCallerWrite, StartupEventKind};
use crate::value::{Ptr, Value};
use crate::world::World;

impl InitialState {
    pub(crate) fn lifecycle_key(&self) -> crate::startup_lifecycle::OwnerKey {
        self.owner.key()
    }

    pub(crate) fn level_owner_matches(&self, level: &crate::level_state::LevelState) -> bool {
        self.level_owner
            .as_ref()
            .is_none_or(|key| key.matches(&level.owner_key()))
    }

    pub(crate) fn has_bound_level(&self, level: &crate::level_state::LevelState) -> bool {
        self.level_owner
            .as_ref()
            .is_some_and(|key| key.matches(&level.owner_key()))
    }

    pub(crate) fn startup_driver_matches(&self, key: &crate::startup_lifecycle::OwnerKey) -> bool {
        self.startup_driver
            .as_ref()
            .is_none_or(|bound| bound.matches(key))
    }

    pub(crate) fn shared_vm_matches(&self, key: &crate::startup_lifecycle::OwnerKey) -> bool {
        self.shared_vm
            .as_ref()
            .is_none_or(|bound| bound.matches(key))
    }

    pub(crate) fn bind_shared_vm(
        &mut self,
        key: &crate::startup_lifecycle::OwnerKey,
        binding: &crate::initial_execution::ExecutionBinding,
        world: &World,
    ) -> bool {
        if !self.matches_execution_binding(binding, world)
            || self
                .shared_vm
                .as_ref()
                .is_some_and(|actual| !actual.matches(key))
        {
            return false;
        }
        self.shared_vm = Some(key.clone());
        true
    }

    pub(crate) fn callback_selection_token(&self) -> Option<std::rc::Rc<()>> {
        self.scheduler.invocation.clone()
    }

    pub(super) fn live_object_link(
        &self,
        world: &World,
        object: PoolObject,
        offset: u32,
    ) -> Result<Option<PoolObject>, SchedulerError> {
        let index = self
            .world_object_index(object)
            .map_err(SchedulerError::LiveAccess)?;
        let actor = world
            .actor_of(index)
            .ok_or(SchedulerError::NotLinked(object))?;
        let value = world
            .actor(actor)
            .and_then(|actor| actor.obj.value(offset))
            .map_err(SchedulerError::LiveAccess)?;
        self.decode_live_link(value)
            .map_err(SchedulerError::LiveAccess)
    }

    /// Decodes a live `+0x0C/+0x10/+0xD8` link into the target's own memory pool. A list may mix
    /// pools (variant 1 of `fn_00039618` from a secondary caller), so the pool comes from the index
    /// range, not from the list being walked. An index outside both pools is a typed error.
    pub(super) fn decode_live_link(&self, value: Value) -> Result<Option<PoolObject>, ActorError> {
        match value {
            Value::Int(0) => Ok(None),
            Value::Ptr(Ptr::Object(index)) => self.pool_object_of(index).map(Some).map_err(|_| {
                ActorError::Kind(format!(
                    "scheduler pointer {index} is outside both object pools"
                ))
            }),
            value => Err(ActorError::Kind(format!(
                "scheduler live object pointer {value:?}"
            ))),
        }
    }

    /// Executes the source entry gates for the pending selection on the shared World.
    /// The global input is read only if the original primary gate reaches `0x0003AD4C`.
    /// Errors retain all earlier stores and are terminal for this selection.
    pub fn gate_pending_live_object(
        &mut self,
        world: &mut World,
        word_803e4: Option<u32>,
    ) -> Result<Selection, ActorError> {
        let object = self
            .scheduler
            .pending
            .as_ref()
            .ok_or_else(|| ActorError::Range("scheduler has no pending selection".into()))?
            .object;
        if !self.live_owner_matches(world) {
            return Err(ActorError::Range(
                "scheduler lifecycle owner mismatch".into(),
            ));
        }
        if let Some(error) = &self.scheduler.gate_failure {
            return Err(error.clone());
        }
        if self.scheduler.decision.is_some() {
            return Err(ActorError::Range(
                "scheduler entry gates already executed".into(),
            ));
        }
        let pass = self.pending_pass();
        let result = initial_scheduler::select(
            &mut LiveGates {
                initial: self,
                world,
                word_803e4,
            },
            object,
            pass,
        );
        match &result {
            Ok(selection) => self.scheduler.decision = Some(*selection),
            Err(error) => self.scheduler.gate_failure = Some(error.clone()),
        }
        result
    }

    /// Runs the pending entry gate with the current engine mask written by the sweep prologue.
    /// The mask is required only when the original branch actually reads it.
    pub fn gate_pending_world_object(
        &mut self,
        world: &mut World,
    ) -> Result<Selection, ActorError> {
        let mask = world.engine.words.get(&0x0008_03E4);
        self.gate_pending_live_object(world, mask)
    }

    /// Advances a pending skip using the successor source chosen by the actual gate.
    pub fn complete_live_skip(
        &mut self,
        world: &World,
    ) -> Result<Option<PoolObject>, SchedulerError> {
        let object = self
            .scheduler
            .pending
            .as_ref()
            .ok_or(SchedulerError::Finished)?
            .object;
        if !self.live_owner_matches(world) {
            return Err(SchedulerError::LifecycleOwnerMismatch(object));
        }
        let Some(Selection {
            entry_next,
            decision: Decision::Skip { advance, .. },
        }) = self.scheduler.decision
        else {
            return Err(SchedulerError::CallbackIncomplete(object));
        };
        let next = match advance {
            AdvanceSource::LiveSavedNext => self.scheduler.live_saved_next,
            AdvanceSource::EntryNext => entry_next,
        };
        self.advance_object(object, next)
    }

    /// Starts the next scheduler sweep after both list phases completed.
    /// It does not execute the scene prologue, physics, sound services or frame tail.
    pub fn begin_live_sweep(&mut self, world: &World) -> Result<(), SchedulerError> {
        let object = self.scheduler.next.unwrap_or(PoolObject {
            pool: PoolKind::Primary,
            object: ObjectId(0),
        });
        if !self.live_owner_matches(world) {
            return Err(SchedulerError::LifecycleOwnerMismatch(object));
        }
        if let Some(pending) = &self.scheduler.pending {
            return Err(SchedulerError::Pending(pending.object));
        }
        if self.scheduler.started && !self.scheduler.finished {
            return Err(SchedulerError::CallbackIncomplete(object));
        }
        self.scheduler.started = true;
        self.scheduler.finished = false;
        self.scheduler.secondary_phase = false;
        self.scheduler.next = world.first_object().map(|index| PoolObject {
            pool: PoolKind::Primary,
            object: ObjectId(index),
        });
        self.scheduler.invocation = None;
        self.scheduler.decision = None;
        self.scheduler.gate_failure = None;
        Ok(())
    }

    pub(crate) fn live_owner_matches(&self, world: &World) -> bool {
        self.bound_world
            .as_ref()
            .is_some_and(|key| key.matches(&world.lifecycle.key()))
            && world.heap.frame_blocks().is_some_and(|frames| {
                self.frame_key.matches(&frames.owner_key())
                    && frames
                        .initial_owner_key()
                        .is_some_and(|key| key.matches(&self.owner.key()))
            })
    }
}

struct LiveGates<'a> {
    initial: &'a mut InitialState,
    world: &'a mut World,
    word_803e4: Option<u32>,
}

impl LiveGates<'_> {
    fn index_actor(&self, object: PoolObject) -> Result<(usize, usize), ActorError> {
        let index = self.initial.world_object_index(object)?;
        let actor = self
            .world
            .actor_of(index)
            .ok_or_else(|| ActorError::Range("scheduler object has no live actor".into()))?;
        Ok((index, actor))
    }

    fn record(&mut self, index: usize, store: Store) {
        self.initial
            .startup
            .record(StartupEventKind::CallerWrite(StartupCallerWrite {
                object: ObjectId(index),
                store,
            }));
    }
}

impl GateOwner for LiveGates<'_> {
    fn read_word(
        &mut self,
        object: PoolObject,
        offset: u32,
        _pc: u32,
    ) -> Result<Value, ActorError> {
        let (_, actor) = self.index_actor(object)?;
        // Object links stay World indices here; `decode_link` assigns their own pools.
        self.world.actor(actor)?.obj.value(offset)
    }

    fn decode_link(
        &mut self,
        value: Value,
        _list: PoolKind,
        pc: u32,
    ) -> Result<Option<PoolObject>, ActorError> {
        if matches!(value, Value::Ptr(Ptr::Object(_)) | Value::Int(0)) {
            return self.initial.decode_live_link(value);
        }
        initial_scheduler::object_pointer(value, PoolKind::Primary, pc)
    }

    fn write_word(
        &mut self,
        object: PoolObject,
        offset: u32,
        value: u32,
        pc: u32,
    ) -> Result<(), ActorError> {
        let (index, actor) = self.index_actor(object)?;
        let address = self
            .world
            .guest
            .objects
            .get(index)
            .copied()
            .filter(|address| *address != 0)
            .ok_or_else(|| ActorError::Range("scheduler object guest identity missing".into()))?;
        self.world.actor_mut(actor)?.obj.set_u32(offset, value)?;
        self.record(
            index,
            Store {
                pc,
                address: address.wrapping_add(offset),
                width: 4,
                value,
            },
        );
        Ok(())
    }

    fn read_word_803e4(&mut self, _pc: u32) -> Result<u32, ActorError> {
        self.word_803e4
            .ok_or_else(|| ActorError::Range("scheduler missing reaching word803E4".into()))
    }

    fn write_saved_next(&mut self, next: Option<PoolObject>, pc: u32) -> Result<(), ActorError> {
        let object = self
            .initial
            .scheduler
            .pending
            .as_ref()
            .ok_or_else(|| ActorError::Range("scheduler pending object disappeared".into()))?
            .object;
        let index = self.initial.world_object_index(object)?;
        let value = match next {
            None => 0,
            Some(next) => {
                let next_index = self.initial.world_object_index(next)?;
                self.world
                    .guest
                    .objects
                    .get(next_index)
                    .copied()
                    .filter(|address| *address != 0)
                    .ok_or_else(|| {
                        ActorError::Range("scheduler successor guest identity missing".into())
                    })?
            }
        };
        self.initial.scheduler.live_saved_next = next;
        self.record(
            index,
            Store {
                pc,
                address: 0x0007_E46C,
                width: 4,
                value,
            },
        );
        Ok(())
    }
}
