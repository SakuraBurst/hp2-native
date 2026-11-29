//! Live World adapter for source-ordered initial object removal.

use super::{InitialState, PoolKind, PoolObject};
use crate::ActorError;
use crate::actor::{Block, OBJECT_SIZE};
use crate::actor_bootstrap::ObjectId;
use crate::effect_nodes::Store;
use crate::initial_scheduler::Decision;
use crate::startup_events::{StartupCallerWrite, StartupEventKind};
use crate::startup_removal::{self, Owner};
use crate::value::{Ptr, Value};
use crate::world::{ObjectEntry, World};

const PRIMARY_ACTIVE_HEAD: u32 = 0x0007_DCB8;
const SECONDARY_ACTIVE_HEAD: u32 = 0x0007_DCC0;
const PRIMARY_FREE_HEAD: u32 = 0x0007_DCBC;
const SECONDARY_FREE_HEAD: u32 = 0x0007_DCC4;
const PRIMARY_ACTIVE_COUNT: u32 = 0x0007_F430;
const SECONDARY_ACTIVE_COUNT: u32 = 0x0007_F3BC;

fn active_head_address(pool: PoolKind) -> u32 {
    match pool {
        PoolKind::Primary => PRIMARY_ACTIVE_HEAD,
        PoolKind::Secondary => SECONDARY_ACTIVE_HEAD,
    }
}

fn free_head_address(pool: PoolKind) -> u32 {
    match pool {
        PoolKind::Primary => PRIMARY_FREE_HEAD,
        PoolKind::Secondary => SECONDARY_FREE_HEAD,
    }
}

fn active_count_address(pool: PoolKind) -> u32 {
    match pool {
        PoolKind::Primary => PRIMARY_ACTIVE_COUNT,
        PoolKind::Secondary => SECONDARY_ACTIVE_COUNT,
    }
}

fn frame_error(pc: u32, error: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("startup removal frame free at {pc:#010x}: {error}"))
}

impl InitialState {
    /// Executes `fn_0003A0C0` for the pending removal selection on its actual World and pools.
    ///
    /// The release callback is invoked only for a nonzero object `+0xBC`. Every completed caller
    /// store is retained in the startup journal. Any helper failure is terminal for this pending
    /// selection, so a retry cannot repeat an already completed free or release prefix.
    pub fn remove_pending_live_object(
        &mut self,
        world: &mut World,
        release: &mut dyn FnMut(&mut World, u8, u32) -> Result<(), ActorError>,
    ) -> Result<startup_removal::Outcome, ActorError> {
        self.remove_pending(world, Release::External(release))
    }

    /// Executes removal with the retained VM's native sound table. Sound writes enter the
    /// same chronological journal at the actual call, before subsequent object/list stores.
    /// A foreign or terminal sound owner is rejected before removal frees or writes anything.
    pub fn remove_pending_live_object_native(
        &mut self,
        world: &mut World,
        vm: &mut crate::initial_execution::InitialVm,
    ) -> Result<startup_removal::Outcome, ActorError> {
        vm.check_sound_operation(world)?;
        self.remove_pending(world, Release::Native(vm))
    }

    fn remove_pending(
        &mut self,
        world: &mut World,
        release: Release<'_>,
    ) -> Result<startup_removal::Outcome, ActorError> {
        let object = self
            .scheduler
            .pending
            .as_ref()
            .ok_or_else(|| ActorError::Range("scheduler has no pending removal".into()))?
            .object;
        if !self.live_owner_matches(world) {
            return Err(ActorError::Range(
                "startup removal lifecycle owner mismatch".into(),
            ));
        }
        if let Some(error) = &self.scheduler.gate_failure {
            return Err(error.clone());
        }
        if !matches!(
            self.scheduler.decision,
            Some(crate::initial_scheduler::Selection {
                decision: Decision::Remove,
                ..
            })
        ) {
            return Err(ActorError::Range(
                "scheduler pending selection is not removal".into(),
            ));
        }

        let result = {
            let mut owner = LiveRemoval {
                initial: self,
                world,
                selected: object,
                release,
            };
            let outcome = startup_removal::remove(&mut owner, object);
            match outcome {
                Ok(outcome) => owner.finish(outcome).map(|()| outcome),
                Err(error) => Err(error),
            }
        };
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                self.scheduler.gate_failure = Some(error.clone());
                return Err(error);
            }
        };
        let next = self.scheduler.live_saved_next;
        if let Err(error) = self.advance_object(object, next) {
            let error = ActorError::Range(format!("startup removal scheduler advance: {error}"));
            self.scheduler.gate_failure = Some(error.clone());
            return Err(error);
        }
        Ok(outcome)
    }
}

enum Release<'a> {
    External(&'a mut dyn FnMut(&mut World, u8, u32) -> Result<(), ActorError>),
    Native(&'a mut crate::initial_execution::InitialVm),
}

struct LiveRemoval<'a, 'release> {
    initial: &'a mut InitialState,
    world: &'a mut World,
    selected: PoolObject,
    release: Release<'release>,
}

impl LiveRemoval<'_, '_> {
    fn index_actor(&self, object: PoolObject) -> Result<(usize, usize), ActorError> {
        let index = self.initial.world_object_index(object)?;
        let actor = self
            .world
            .actor_of(index)
            .ok_or_else(|| ActorError::Range("startup removal object has no live actor".into()))?;
        if self.world.actor(actor)?.object != index {
            return Err(ActorError::Range(
                "startup removal actor identity mismatch".into(),
            ));
        }
        Ok((index, actor))
    }

    fn guest_address(&self, index: usize) -> Result<u32, ActorError> {
        self.world
            .guest
            .objects
            .get(index)
            .copied()
            .filter(|address| *address != 0)
            .ok_or_else(|| ActorError::Range("startup removal guest identity missing".into()))
    }

    fn record(&mut self, index: usize, store: Store) {
        self.initial
            .startup
            .record(StartupEventKind::CallerWrite(StartupCallerWrite {
                object: ObjectId(index),
                store,
            }));
    }

    fn record_stores(&mut self, stores: &[Store]) -> Result<(), ActorError> {
        let selected = self.initial.world_object_index(self.selected)?;
        for store in stores {
            self.record(selected, *store);
        }
        Ok(())
    }

    fn finish(&mut self, outcome: startup_removal::Outcome) -> Result<(), ActorError> {
        if outcome != startup_removal::Outcome::Unlinked {
            return Ok(());
        }
        let (index, actor) = self.index_actor(self.selected)?;
        if !matches!(
            self.world.objects.get(index),
            Some(ObjectEntry::Ported(current)) if *current == actor
        ) {
            return Err(ActorError::Range(
                "startup removal live object entry changed".into(),
            ));
        }
        let placeholder = Block::unknown(OBJECT_SIZE, "retired initial actor");
        let block = std::mem::replace(&mut self.world.actor_mut(actor)?.obj, placeholder);
        let slot = self
            .world
            .objects
            .get_mut(index)
            .ok_or_else(|| ActorError::Range("startup removal object slot missing".into()))?;
        *slot = ObjectEntry::Static(block);

        // The object leaves the list where it stands; a primary object can stand in the
        // secondary list. Its memory pool only selected the free list and count above.
        self.world.object_order.retain(|object| *object != index);
        self.initial.secondary.retire_linked(self.selected);
        if self.selected.pool == PoolKind::Primary {
            self.initial.primary.retire_linked(self.selected.object);
        }
        self.initial
            .execution_attachments
            .retain(|object| *object != self.selected);
        // A dynamic attachment names one actor generation. Retaining it would bind a later reuse
        // of this pool slot to the old actor; immutable InitialObject constructor history remains.
        self.initial
            .dynamic
            .retain(|attachment| attachment.object != self.selected);
        if let Some(history) = self.world.progress_history.as_mut() {
            let binding = history.actual_binding(ObjectId(index)).ok_or_else(|| {
                ActorError::Range("startup removal history generation missing".into())
            })?;
            if binding.generation != (actor as u64).wrapping_add(1) {
                return Err(ActorError::Range(
                    "startup removal stale history generation".into(),
                ));
            }
            history
                .retire_actual_binding(binding)
                .map_err(|error| ActorError::Range(error.to_string()))?;
        }
        Ok(())
    }
}

impl Owner for LiveRemoval<'_, '_> {
    fn read_object(
        &mut self,
        object: PoolObject,
        offset: u32,
        width: u32,
        _pc: u32,
    ) -> Result<Value, ActorError> {
        let (_, actor) = self.index_actor(object)?;
        let actor = self.world.actor(actor)?;
        // Object links stay World indices; `decode_link` gives them their own pools.
        match width {
            32 => actor.obj.value(offset),
            16 => Ok(Value::Int(i32::from(actor.obj.u16(offset)?))),
            8 => Ok(Value::Int(i32::from(actor.obj.u8(offset)?))),
            _ => Err(ActorError::Range(format!(
                "startup removal unsupported read width {width}"
            ))),
        }
    }

    fn write_object(
        &mut self,
        object: PoolObject,
        offset: u32,
        value: Value,
        width: u32,
        pc: u32,
    ) -> Result<(), ActorError> {
        let (index, actor) = self.index_actor(object)?;
        let address = self.guest_address(index)?.wrapping_add(offset);
        let guest_value = self.world.guest_word(value)?;
        let width_bytes = match width {
            32 => 4,
            16 => 2,
            8 => 1,
            _ => {
                return Err(ActorError::Range(format!(
                    "startup removal unsupported write width {width}"
                )));
            }
        };
        let object = self.world.actor_mut(actor)?;
        match width {
            32 => object.obj.set_value(offset, value)?,
            16 => {
                let scalar = value
                    .int("startup removal halfword store")?
                    .try_into()
                    .map_err(|_| ActorError::Range("startup removal halfword overflow".into()))?;
                object.obj.set_u16(offset, scalar)?;
            }
            8 => {
                let scalar = value
                    .int("startup removal byte store")?
                    .try_into()
                    .map_err(|_| ActorError::Range("startup removal byte overflow".into()))?;
                object.obj.set_u8(offset, scalar)?;
            }
            _ => {
                return Err(ActorError::Range(format!(
                    "startup removal unsupported write width {width}"
                )));
            }
        }
        self.record(
            index,
            Store {
                pc,
                address,
                width: width_bytes,
                value: guest_value,
            },
        );
        Ok(())
    }

    fn set_pair_request(&mut self, pc: u32) -> Result<(), ActorError> {
        self.world.engine.pair_request = 1;
        let index = self.initial.world_object_index(self.selected)?;
        self.record(
            index,
            Store {
                pc,
                address: 0x0007_E530,
                width: 4,
                value: 1,
            },
        );
        Ok(())
    }

    fn clear_references(&mut self, object: PoolObject, _pc: u32) -> Result<(), ActorError> {
        let (index, _) = self.index_actor(object)?;
        let mut stores = Vec::new();
        let result = crate::startup_references::clear(self.world, index, |store| {
            stores.push(store);
        });
        self.record_stores(&stores)?;
        result
    }

    fn remove_graphics_owner(&mut self, object: PoolObject, _pc: u32) -> Result<(), ActorError> {
        let (_, actor) = self.index_actor(object)?;
        let mut stores = Vec::new();
        let result = crate::effects::remove_owner_observed(self.world, actor, |store| {
            stores.push(store);
        });
        self.record_stores(&stores)?;
        result
    }

    fn free_frame(
        &mut self,
        object: PoolObject,
        _offset: u32,
        frame: Value,
        pc: u32,
    ) -> Result<(), ActorError> {
        self.index_actor(object)?;
        let Value::Ptr(Ptr::Heap(offset)) = frame else {
            return Err(frame_error(pc, "expected a heap pointer"));
        };
        let address = self
            .world
            .guest
            .heap_base
            .checked_add(offset)
            .ok_or_else(|| frame_error(pc, "guest address overflow"))?;
        let resolved = self
            .world
            .heap
            .frame_blocks()
            .ok_or_else(|| frame_error(pc, "missing shared frame owner"))?
            .resolve_guest_address(address, 4)
            .map_err(|error| frame_error(pc, error))?;
        if resolved.offset != 0 {
            return Err(frame_error(
                pc,
                "pointer is not an allocation payload start",
            ));
        }
        let mut stores = Vec::new();
        let result = self
            .world
            .heap
            .frame_blocks_mut()
            .ok_or_else(|| frame_error(pc, "missing shared frame owner"))?
            .free_observed(resolved.frame, |store| stores.push(store))
            .map_err(|error| frame_error(pc, error));
        self.record_stores(&stores)?;
        result
    }

    fn release(&mut self, slot: u8, handle: u32, pc: u32) -> Result<(), ActorError> {
        match &mut self.release {
            Release::External(release) => release(self.world, slot, handle),
            Release::Native(vm) => {
                vm.release_object_sound(self.world, slot, handle, &mut |event| {
                    self.initial
                        .startup
                        .record(StartupEventKind::CallerSound { call_pc: pc, event });
                })
            }
        }
    }

    fn read_active_head(
        &mut self,
        pool: PoolKind,
        _pc: u32,
    ) -> Result<Option<PoolObject>, ActorError> {
        Ok(match pool {
            PoolKind::Primary => self.world.object_order.first().map(|index| PoolObject {
                pool: PoolKind::Primary,
                object: ObjectId(*index),
            }),
            PoolKind::Secondary => self.initial.secondary.active().first().copied(),
        })
    }

    fn write_active_head(
        &mut self,
        pool: PoolKind,
        head: Option<PoolObject>,
        pc: u32,
    ) -> Result<(), ActorError> {
        if pool == PoolKind::Primary {
            let selected = self.initial.world_object_index(self.selected)?;
            if !self.world.object_order.contains(&selected) {
                // 3A264..3A26C: a primary object at the head of the [7DCC0] list writes its next
                // into the primary head [7DCB8]. That corrupts the primary list; not reproduced.
                return Err(ActorError::Range(format!(
                    "startup removal at {pc:#010x}: primary object {:?} heads the secondary list; \
                     the source store would overwrite the primary head [7DCB8]",
                    self.selected
                )));
            }
            if head.is_some_and(|head| head.pool != PoolKind::Primary) {
                return Err(ActorError::Kind(format!(
                    "startup removal pool head at {pc:#010x} belongs to another pool"
                )));
            }
        }
        let index = head
            .map(|head| self.initial.world_object_index(head))
            .transpose()?;
        let value = index
            .map(|index| self.guest_address(index))
            .transpose()?
            .unwrap_or(0);
        match pool {
            PoolKind::Primary => {
                if let Some(index) = index {
                    self.world.object_order.retain(|object| *object != index);
                    self.world.object_order.insert(0, index);
                } else {
                    self.world.object_order.clear();
                }
            }
            PoolKind::Secondary => self.initial.secondary.set_live_head(head),
        }
        let selected = self.initial.world_object_index(self.selected)?;
        self.record(
            selected,
            Store {
                pc,
                address: active_head_address(pool),
                width: 4,
                value,
            },
        );
        Ok(())
    }

    fn decode_link(
        &mut self,
        value: Value,
        list: PoolKind,
        pc: u32,
    ) -> Result<Option<PoolObject>, ActorError> {
        if matches!(value, Value::Ptr(Ptr::Object(_))) {
            return self.initial.decode_live_link(value);
        }
        startup_removal::link(value, list, pc)
    }

    fn encode_link(&mut self, object: Option<PoolObject>) -> Result<Value, ActorError> {
        object.map_or(Ok(Value::ZERO), |object| {
            Ok(Value::Ptr(Ptr::Object(
                self.initial.world_object_index(object)?,
            )))
        })
    }

    fn read_free_head(
        &mut self,
        pool: PoolKind,
        _pc: u32,
    ) -> Result<Option<PoolObject>, ActorError> {
        let head = match pool {
            PoolKind::Primary => self.initial.primary.free_head(),
            PoolKind::Secondary => self.initial.secondary.free_head(),
        };
        Ok(head.map(|object| PoolObject { pool, object }))
    }

    fn write_free_head(
        &mut self,
        pool: PoolKind,
        head: Option<PoolObject>,
        pc: u32,
    ) -> Result<(), ActorError> {
        let head = head.ok_or_else(|| {
            ActorError::Range("startup removal cannot recycle a null free head".into())
        })?;
        let index = self.initial.world_object_index(head)?;
        let value = self.guest_address(index)?;
        match pool {
            PoolKind::Primary => self.initial.primary.recycle_head(head.object),
            PoolKind::Secondary => self.initial.secondary.recycle_head(head.object),
        }
        let selected = self.initial.world_object_index(self.selected)?;
        self.record(
            selected,
            Store {
                pc,
                address: free_head_address(pool),
                width: 4,
                value,
            },
        );
        Ok(())
    }

    fn read_active_count(&mut self, pool: PoolKind, _pc: u32) -> Result<u32, ActorError> {
        Ok(match pool {
            PoolKind::Primary => self.initial.primary.active_count(),
            PoolKind::Secondary => self.initial.secondary.active_count(),
        })
    }

    fn write_active_count(
        &mut self,
        pool: PoolKind,
        count: u32,
        pc: u32,
    ) -> Result<(), ActorError> {
        match pool {
            PoolKind::Primary => self.initial.primary.set_live_count(count),
            PoolKind::Secondary => self.initial.secondary.set_live_count(count),
        }
        let selected = self.initial.world_object_index(self.selected)?;
        self.record(
            selected,
            Store {
                pc,
                address: active_count_address(pool),
                width: 4,
                value: count,
            },
        );
        Ok(())
    }
}
