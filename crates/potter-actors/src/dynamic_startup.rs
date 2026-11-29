//! Dynamic constructor adapter borrowing the existing InitialState and World owners.

use super::{
    FrameError, GuestObjectLayout, InitialState, ObjectId as InitialObjectId, PoolKind, PoolObject,
};
use crate::actor::Block;
use crate::dynamic_constructor::{self, Construction, ConstructorError, ConstructorOwner};
use crate::effect_nodes::Store;
use crate::object_factory::{
    ConstructionRequest, EngineAddress, FrameAddress, FrameId, ObjectAddress, ObjectId,
    ObjectValue, RecordId,
};
use crate::value::{EngineWord, Ptr, Value};
use crate::world::{Actor, ObjectEntry, World};
use crate::{ActorError, Site, vm};

impl From<ConstructorError> for ActorError {
    fn from(error: ConstructorError) -> Self {
        Self::Unsupported {
            what: error.to_string(),
            site: None,
        }
    }
}

fn primary(object: ObjectId) -> PoolObject {
    PoolObject {
        pool: PoolKind::Primary,
        object: InitialObjectId(object.index()),
    }
}

fn failure(what: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("dynamic startup: {what}"))
}

impl InitialState {
    /// Executes a primary dynamic constructor on the pending callback's actual owners.
    /// The caller may be a secondary object (`AmbientSounds` in `T1L3M001`): its identity and
    /// guest address come from its own pool, and variant 1 links the new primary object after it
    /// in the list where the caller stands (`0x00039BB0..0x00039BF4`).
    /// Conditional constructor globals are read from this World at their source PCs; the
    /// standalone request's scalar snapshot is not used. This does not authorize a new World, a
    /// second pool/frame owner, a callback retry or a snapshot-based constructor replay.
    pub fn construct_dynamic(
        &mut self,
        world: &mut World,
        request: &ConstructionRequest,
        layout: GuestObjectLayout,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<Construction, ActorError> {
        let caller = self.pool_object_of(request.caller.index())?;
        let frames = world
            .heap
            .frame_blocks()
            .ok_or_else(|| failure("missing frame owner"))?;
        if !frames.owner_key().matches(&self.frame_key)
            || !frames
                .initial_owner_key()
                .is_some_and(|key| key.matches(&self.owner.key()))
            || !self
                .bound_world
                .as_ref()
                .is_some_and(|key| key.matches(&world.lifecycle.key()))
            || self
                .scheduler
                .pending
                .as_ref()
                .is_none_or(|pending| pending.object != caller)
            || !self.execution_attachments.contains(&caller)
        {
            return Err(failure("lifecycle owner or pending caller mismatch"));
        }
        let actor = world
            .actor_of(request.caller.index())
            .ok_or_else(|| failure("caller is not attached"))?;
        let mut owner = DynamicOwner {
            initial: self,
            world,
            layout,
            request,
            actor,
            site,
            observer,
            allocated: None,
        };
        let result = dynamic_constructor::construct(&mut owner, request);
        if let Ok(Construction::Created(created)) = &result {
            let actor = owner.object_actor(created.object)?;
            if let Some(history) = owner.world.progress_history.as_mut() {
                history
                    .register_actual_binding(crate::progress_history::HistoryBinding {
                        epoch: history.binding().epoch,
                        actor: InitialObjectId(created.object.index()),
                        record_offset: request.record.offset(),
                        generation: u64::try_from(actor)
                            .map_err(failure)?
                            .checked_add(1)
                            .ok_or_else(|| failure("actor generation overflow"))?,
                    })
                    .map_err(failure)?;
            }
            owner.initial.dynamic.push(super::DynamicAttachment {
                object: primary(created.object),
                frame: created
                    .frame
                    .map(|frame| crate::actor_bootstrap::FrameId(frame.index())),
                script_anchor: crate::actor_init::DpsxOffset(request.record.offset()),
                actor,
            });
        }
        result
    }
}

struct DynamicOwner<'a> {
    initial: &'a mut InitialState,
    world: &'a mut World,
    layout: GuestObjectLayout,
    request: &'a ConstructionRequest,
    actor: usize,
    site: Site,
    observer: &'a mut dyn vm::Observer,
    allocated: Option<ObjectId>,
}

impl DynamicOwner<'_> {
    fn object_address(&self, object: ObjectId) -> Result<u32, ActorError> {
        let identity = self.initial.pool_object_of(object.index())?;
        self.layout.address(identity).map_err(failure)
    }

    fn object_actor(&self, object: ObjectId) -> Result<usize, ActorError> {
        self.world
            .actor_of(object.index())
            .ok_or_else(|| failure(format!("object {} has no actor storage", object.index())))
    }

    fn frame_address(&self, address: FrameAddress) -> Result<u32, ActorError> {
        let frames = self
            .world
            .heap
            .frame_blocks()
            .ok_or_else(|| failure("frame owner missing"))?;
        let allocation = frames
            .allocation(crate::actor_bootstrap::FrameId(address.frame.index()))
            .ok_or_else(|| failure("frame identity missing"))?;
        let base = frames
            .guest_base_address()
            .ok_or_else(|| failure("frame guest base missing"))?;
        Ok(base.wrapping_add(
            allocation
                .payload_word
                .wrapping_add(address.word)
                .wrapping_mul(4),
        ))
    }

    fn native_value(&self, value: ObjectValue) -> Result<Value, ActorError> {
        Ok(match value {
            ObjectValue::Word(word) => Value::Int(word as i32),
            ObjectValue::Record(record) => Value::Ptr(Ptr::Dpsx(record.offset())),
            ObjectValue::Object(object) => Value::Ptr(Ptr::Object(object.index())),
            ObjectValue::Engine(address) if address.address() == 0x0007_DCC8 => {
                Value::Ptr(Ptr::Engine(EngineWord::ConstructorSentinel))
            }
            ObjectValue::Engine(address) => {
                return Err(failure(format!(
                    "unrepresented engine pointer {:#x}",
                    address.address()
                )));
            }
            ObjectValue::ObjectAddress(address) => Value::Ptr(Ptr::Field {
                actor: self.object_actor(address.object)?,
                offset: u16::try_from(address.offset).map_err(failure)?,
            }),
            ObjectValue::Frame(address) => Value::Ptr(Ptr::Heap(
                self.frame_address(address)?
                    .wrapping_sub(self.world.guest.heap_base),
            )),
        })
    }

    fn constructor_value(&self, value: Value) -> Result<ObjectValue, ActorError> {
        Ok(match value {
            Value::Int(word) => ObjectValue::Word(word as u32),
            Value::Ptr(Ptr::Dpsx(offset)) => ObjectValue::Record(RecordId::new(offset)),
            Value::Ptr(Ptr::Object(index)) => ObjectValue::Object(ObjectId::new(index)),
            Value::Ptr(Ptr::Field { actor, offset }) => ObjectValue::ObjectAddress(ObjectAddress {
                object: ObjectId::new(self.world.actor(actor)?.object),
                offset: u32::from(offset),
            }),
            Value::Ptr(Ptr::Engine(word)) => {
                ObjectValue::Engine(EngineAddress::new(word.address()))
            }
            Value::Ptr(Ptr::Heap(offset)) => {
                let frames = self
                    .world
                    .heap
                    .frame_blocks()
                    .ok_or_else(|| failure("frame owner missing"))?;
                let resolved = frames
                    .resolve_guest_address(self.world.guest.heap_base.wrapping_add(offset), 4)
                    .map_err(failure)?;
                ObjectValue::Frame(FrameAddress {
                    frame: FrameId::new(resolved.frame.0),
                    word: resolved.offset / 4,
                })
            }
            other => {
                return Err(failure(format!(
                    "unrepresented constructor operand {other:?}"
                )));
            }
        })
    }

    fn emit(&mut self, pc: u32, address: u32, width: u8, value: u32) {
        self.observer.store(
            self.actor,
            self.site,
            Store {
                pc,
                address,
                width,
                value,
            },
        );
    }

    fn refresh_list_after_link(
        &mut self,
        object: ObjectId,
        offset: u32,
        value: ObjectValue,
        pc: u32,
    ) -> Result<(), ActorError> {
        // Only the source operation that completes a link edits the list index. Earlier field
        // stores remain visible in their records, including on a later typed failure.
        if offset != 0x0C || !matches!(pc, 0x0003_9BF4 | 0x0003_9C30) {
            return Ok(());
        }
        let ObjectValue::Object(inserted) = value else {
            return Ok(());
        };
        // 39BF4 writes `[caller+0x0C]`: the new object joins the caller's own list, which for a
        // secondary caller is the [7DCC0] list. 39C30 writes the primary tail's `+0x0C`.
        if let Some(position) = self
            .world
            .object_order
            .iter()
            .position(|value| *value == object.index())
        {
            self.world
                .object_order
                .insert(position + 1, inserted.index());
            return Ok(());
        }
        let caller = self.initial.pool_object_of(object.index())?;
        let inserted = self.initial.pool_object_of(inserted.index())?;
        if pc == 0x0003_9BF4 && !self.initial.secondary.insert_after(caller, inserted) {
            return Err(failure(format!(
                "variant-1 caller {caller:?} is in neither active list"
            )));
        }
        if pc == 0x0003_9C30 {
            return Err(failure(format!(
                "variant-2 tail {caller:?} is not in the primary list"
            )));
        }
        Ok(())
    }
}

impl ConstructorOwner for DynamicOwner<'_> {
    type Error = ActorError;

    fn read_global(&mut self, address: u32, width: u32, pc: u32) -> Result<u32, Self::Error> {
        let width = u8::try_from(width).map_err(|_| failure("global read width"))?;
        self.world.engine.words.read(pc, address, width)
    }

    fn read_object(
        &mut self,
        object: ObjectId,
        offset: u32,
        width: u32,
        _pc: u32,
    ) -> Result<ObjectValue, Self::Error> {
        let actor = self.object_actor(object)?;
        let record = self.world.actor(actor)?;
        if offset == 4 && width == 4 && object == self.request.caller {
            let frames = self
                .world
                .heap
                .frame_blocks()
                .ok_or_else(|| failure("frame owner missing"))?;
            let resolved = frames
                .resolve_guest_address(self.world.guest.heap_base.wrapping_add(record.frame), 4)
                .map_err(failure)?;
            return Ok(ObjectValue::Frame(FrameAddress {
                frame: FrameId::new(resolved.frame.0),
                word: record.sp,
            }));
        }
        match width {
            1 => Ok(ObjectValue::Word(u32::from(record.obj.u8(offset)?))),
            2 => Ok(ObjectValue::Word(u32::from(record.obj.u16(offset)?))),
            4 => self.constructor_value(record.obj.value(offset)?),
            _ => Err(failure("invalid object read width")),
        }
    }

    fn write_object(
        &mut self,
        object: ObjectId,
        offset: u32,
        width: u32,
        value: ObjectValue,
        pc: u32,
    ) -> Result<(), Self::Error> {
        let actor = self.object_actor(object)?;
        let native = self.native_value(value)?;
        let address = self.object_address(object)?.wrapping_add(offset);
        let bits = self.world.guest_word(native)?;
        let record = self.world.actor_mut(actor)?;
        match width {
            1 => record
                .obj
                .set_u8(offset, native.int("constructor byte")? as u8)?,
            2 => record
                .obj
                .set_u16(offset, native.int("constructor halfword")? as u16)?,
            4 => record.obj.set_value(offset, native)?,
            _ => return Err(failure("invalid object write width")),
        }
        if offset == 8
            && let Value::Ptr(Ptr::Heap(base)) = native
        {
            record.frame = base;
        }
        if offset == 4
            && let Value::Ptr(Ptr::Heap(pointer)) = native
        {
            record.sp = pointer.wrapping_sub(record.frame) / 4;
        }
        self.emit(pc, address, width as u8, bits);
        self.refresh_list_after_link(object, offset, value, pc)
    }

    fn allocate_primary(&mut self) -> Result<Option<ObjectId>, Self::Error> {
        let layout = self.layout;
        let actor = self.actor;
        let site = self.site;
        let observer = &mut self.observer;
        let selected = self.initial.primary.allocate_dynamic(|pc, next, count| {
            let (address, value) = if pc == 0x0003_9758 {
                (0x0007_F430, count)
            } else {
                (
                    0x0007_DCBC,
                    next.map_or(0, |object| {
                        layout.primary_base.wrapping_add(
                            (object.0 as u32).wrapping_mul(super::PRIMARY_OBJECT_STRIDE),
                        )
                    }),
                )
            };
            observer.store(
                actor,
                site,
                Store {
                    pc,
                    address,
                    width: 4,
                    value,
                },
            );
        });
        let Some(selected) = selected else {
            return Ok(None);
        };
        let object = ObjectId::new(selected.0);
        let address = self.object_address(object)?;
        let slot = self
            .world
            .objects
            .get_mut(selected.0)
            .ok_or_else(|| failure("allocated object outside World table"))?;
        let storage = if self.initial.world_installed {
            if !matches!(slot, ObjectEntry::Static(_)) {
                return Err(failure(
                    "allocated object has no reset/recycled physical record",
                ));
            }
            let ObjectEntry::Static(block) = std::mem::replace(slot, ObjectEntry::Removed) else {
                return Err(failure("allocated free record changed"));
            };
            block
        } else {
            if !matches!(slot, ObjectEntry::Removed) {
                return Err(failure("allocated object is still live in World"));
            }
            Block::unknown(crate::actor::OBJECT_SIZE, "dynamic constructor object")
        };
        let actor = self.world.actors.len();
        *slot = ObjectEntry::Ported(actor);
        self.world.actors.push(Actor {
            object: selected.0,
            obj: storage,
            frame: 0,
            sp: 0,
        });
        let guest = self
            .world
            .guest
            .objects
            .get_mut(selected.0)
            .ok_or_else(|| failure("allocated guest object outside map"))?;
        *guest = address;
        self.allocated = Some(object);
        Ok(Some(object))
    }

    fn allocate_frame(&mut self, words: u32) -> Result<Option<FrameId>, Self::Error> {
        let object = self
            .allocated
            .ok_or_else(|| failure("frame request before object allocation"))?;
        let mut pools = self.initial.pools_snapshot();
        pools.primary.free_head = Some(self.initial.primary.free_head());
        pools.primary.active_head = self.world.first_object().map(|index| PoolObject {
            pool: PoolKind::Primary,
            object: InitialObjectId(index),
        });
        let frames = self
            .world
            .heap
            .frame_blocks_mut()
            .ok_or_else(|| failure("frame owner missing"))?;
        let result = frames.allocate_dynamic(
            words as usize,
            self.request.record.offset(),
            primary(object),
            pools,
        );
        for mut stage in frames.take_initial_stages() {
            stage.sequence = self.initial.stages.len();
            self.initial.stages.push(stage.clone());
            self.observer.startup_stage(stage);
        }
        match result {
            Ok(allocation) => Ok(Some(FrameId::new(allocation.id.0))),
            Err(FrameError::Exhausted { .. }) => Ok(None),
            Err(error) => Err(failure(error)),
        }
    }

    fn read_frame(&mut self, address: FrameAddress, _pc: u32) -> Result<ObjectValue, Self::Error> {
        let absolute = self.frame_address(address)?;
        let value = self
            .world
            .heap
            .value(absolute.wrapping_sub(self.world.guest.heap_base))?;
        self.constructor_value(value)
    }

    fn write_frame(
        &mut self,
        address: FrameAddress,
        value: ObjectValue,
        pc: u32,
    ) -> Result<(), Self::Error> {
        let absolute = self.frame_address(address)?;
        let native = self.native_value(value)?;
        let bits = self.world.guest_word(native)?;
        self.world
            .heap
            .set_value(absolute.wrapping_sub(self.world.guest.heap_base), native)?;
        self.emit(pc, absolute, 4, bits);
        Ok(())
    }

    fn rebuild_matrix(&mut self, object: ObjectId) -> Result<(), Self::Error> {
        let actor = self.object_actor(object)?;
        let record = self.world.actor(actor)?;
        let angles = [
            record.obj.i32(0x24)?,
            record.obj.i32(0x28)?,
            record.obj.i32(0x2C)?,
        ];
        let matrix = hp2_potter_static_world::draw::rotation_matrix(&self.world.exe, angles)?;
        // fn13ED4 writes these nine halfwords in this order, not ascending offset order.
        for (pc, index) in [
            (0x13F0C, 5usize),
            (0x13F68, 3),
            (0x13F74, 4),
            (0x13FD0, 2),
            (0x13FDC, 8),
            (0x140BC, 0),
            (0x140C0, 7),
            (0x141A8, 1),
            (0x141AC, 6),
        ] {
            let value = matrix
                .get(index)
                .copied()
                .ok_or_else(|| failure("rotation index"))?;
            self.write_object(
                object,
                0x64 + index as u32 * 2,
                2,
                ObjectValue::Word(u32::from(value as u16)),
                pc,
            )?;
        }
        let record = self.world.actor(actor)?;
        let scale = record.obj.u16(0xD0)? | record.obj.u16(0xD2)? | record.obj.u16(0xD4)?;
        if scale != 0x1000 {
            return Err(failure(
                "non-unit dynamic matrix scaling after rotation stores",
            ));
        }
        // 395A8..395B0 load all three words before the first draw-position store.
        let position = [
            record.obj.value(0x34)?,
            record.obj.value(0x38)?,
            record.obj.value(0x3C)?,
        ];
        for ((pc, offset), value) in [(0x395B4, 0x78), (0x395B8, 0x7C), (0x395BC, 0x80)]
            .into_iter()
            .zip(position)
        {
            let value = self.constructor_value(value)?;
            self.write_object(object, offset, 4, value, pc)?;
        }
        Ok(())
    }

    fn primary_head(&mut self) -> Result<Option<ObjectId>, Self::Error> {
        Ok(self.world.first_object().map(ObjectId::new))
    }

    fn set_primary_head(&mut self, object: ObjectId, pc: u32) -> Result<(), Self::Error> {
        self.world.object_order.insert(0, object.index());
        self.emit(pc, 0x0007_DCB8, 4, self.object_address(object)?);
        Ok(())
    }

    fn saved_next(&mut self) -> Result<Option<ObjectId>, Self::Error> {
        match self.initial.scheduler.live_saved_next {
            Some(object) if object.pool == PoolKind::Primary => {
                Ok(Some(ObjectId::new(object.object.0)))
            }
            None => Ok(None),
            _ => Err(failure("secondary saved-next in primary constructor")),
        }
    }

    fn set_saved_next(&mut self, object: ObjectId, pc: u32) -> Result<(), Self::Error> {
        self.initial.scheduler.live_saved_next = Some(primary(object));
        self.emit(pc, 0x0007_E46C, 4, self.object_address(object)?);
        Ok(())
    }
}
