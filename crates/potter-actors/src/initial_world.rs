//! One-time transfer of completed constructor outputs into the live World.
//!
//! This is a storage handoff, not another constructor or CF invocation. Frame payload stays in
//! World.heap and is never rewritten from historical NativeFrame locals/event snapshots.

use super::{GuestObjectLayout, InitialObject, InitialState, PoolKind, PoolObject, SecondaryValue};
use crate::ActorError;
use crate::actor::{Block, OBJECT_SIZE};
use crate::actor_bootstrap::{Constructed, ObjectId};
use crate::value::{EngineWord, Ptr, Value};
use crate::world::{Actor, ObjectEntry, World};

/// Reaching CPU-temporary input not contained in an initial creation record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InitialWorldInputs {
    /// Fourth transform word copied from loader SP+0x1B4 to each primary +0x30/+0x50.
    /// `None` leaves these bytes unknown; it is not an implicit zero or a reference value.
    pub transform_word_0c: Option<u32>,
}

fn error(message: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("initial World handoff: {message}"))
}

fn link(object: Option<usize>) -> Value {
    object.map_or(Value::ZERO, |object| Value::Ptr(Ptr::Object(object)))
}

fn path(offset: Option<crate::actor_init::DpsxOffset>) -> Value {
    offset.map_or(Value::ZERO, |offset| Value::Ptr(Ptr::Dpsx(offset.0)))
}

fn reset_primary_record(
    residue: Option<&Block>,
    discard_transform: bool,
    reset_complete: bool,
) -> Result<Block, ActorError> {
    let mut block = Block::unknown(OBJECT_SIZE, "native reset primary record");
    if let Some(residue) = residue {
        for offset in 0..OBJECT_SIZE as u32 {
            // The constructor always overwrites these words. A missing incoming stack value
            // must invalidate the previous resource bytes, rather than expose stale residue.
            if discard_transform
                && ((0x30..0x34).contains(&offset) || (0x50..0x54).contains(&offset))
            {
                continue;
            }
            let known = residue.known_bytes().is_none_or(|masks| {
                masks
                    .get((offset / 4) as usize)
                    .is_some_and(|mask| mask & (1 << (offset & 3)) != 0)
            });
            if known {
                block.set_u8(offset, residue.u8(offset)?)?;
            }
        }
    }
    if reset_complete {
        return Ok(block);
    }
    // fn3BD4C and fn3BD8C. Only their actual stores establish bytes in an unused pool slot.
    for (offset, value) in [
        (0xB0, 0x1000),
        (0, 0),
        (4, 0),
        (0x9C, 0),
        (0xA0, 0),
        (0x0C, 0),
        (0x10, 0),
        (0x14, 0),
        (0x18, 0),
        (0x1C, 0),
        (0xB4, 0x8000),
        (0xB8, 0),
        (0xBC, 0),
        (0xD8, 0),
        (0xCC, 0),
        (0x138, 0),
        (0x13C, 0),
        (0x144, 0),
        (0xE4, 0),
        (0x118, 0),
        (0x15C, 0),
    ] {
        block.set_u32(offset, value)?;
    }
    for (offset, value) in [
        (0x140, 0x1000),
        (0xD4, 0x1000),
        (0xD2, 0x1000),
        (0xD0, 0x1000),
        (0x116, 0),
        (0x120, 0),
        (0x11E, 0),
        (0x11C, 0),
        (0x122, 0x400),
    ] {
        block.set_u16(offset, value)?;
    }
    for (offset, value) in [(0x157, 0xFF), (0x156, 0xFF), (0x15B, 0), (0x154, 0)] {
        block.set_u8(offset, value)?;
    }
    Ok(block)
}

fn primary_record(
    created: &Constructed,
    actor: usize,
    inputs: InitialWorldInputs,
    residue: Option<&Block>,
    reset_complete: bool,
) -> Result<Block, ActorError> {
    let mut block =
        reset_primary_record(residue, inputs.transform_word_0c.is_none(), reset_complete)?;
    let native = &created.native;
    let state = &native.state;
    let frame = created.frame.base_word.wrapping_mul(4);
    for (offset, value) in [
        (0, Value::Ptr(Ptr::Dpsx(created.record.script_anchor.0))),
        (
            4,
            Value::Ptr(Ptr::Heap(created.frame.stack_word.wrapping_mul(4))),
        ),
        (8, Value::Ptr(Ptr::Heap(frame))),
        (0x14, path(state.first_path)),
        (0x18, path(native.second_path)),
        (0x1C, path(state.current_path)),
        (
            0x20,
            Value::Ptr(Ptr::Engine(EngineWord::ConstructorSentinel)),
        ),
        (
            0xA8,
            Value::Ptr(Ptr::Heap(created.frame.event_word.wrapping_mul(4))),
        ),
        (
            0xE4,
            Value::Ptr(Ptr::Field {
                actor,
                offset: 0xE8,
            }),
        ),
        (0x148, path(state.current_path)),
    ] {
        block.set_value(offset, value)?;
    }
    for offset in [
        0x9C, 0xA4, 0xB8, 0xBC, 0xCC, 0xD8, 0xDC, 0xE0, 0x138, 0x13C, 0x144, 0x15C, 0x160, 0x164,
        0x168,
    ] {
        block.set_u32(offset, 0)?;
    }
    for (offset, value) in [
        (0xA0, state.flags_a0),
        (0xB0, 0x1000),
        (0xB4, 0x8000),
        (0xF8, 0x1000),
        (0x110, 0x400),
        (0x134, 0x1000),
        (0x14C, 0x1000),
    ] {
        block.set_u32(offset, value)?;
    }
    for offset in [
        0xAC, 0xC2, 0xEE, 0x10E, 0x116, 0x11C, 0x11E, 0x120, 0x130, 0x152,
    ] {
        block.set_u16(offset, 0)?;
    }
    for (offset, value) in [
        (0xD0, 0x1000),
        (0xD2, 0x1000),
        (0xD4, 0x1000),
        (0xF4, 0xFFFE),
        (0x122, 0x400),
        (0x140, 0x1000),
    ] {
        block.set_u16(offset, value)?;
    }
    for (offset, value) in [
        (0xAE, created.record.event_count),
        (0xC0, native.byte_c0),
        (0xC1, native.byte_c1),
        (0x106, 0),
        (0x154, 0),
        (0x156, 0xFF),
        (0x157, 0xFF),
        (0x15B, u8::from(native.byte_15b)),
    ] {
        block.set_u8(offset, value)?;
    }
    if let Some(bytes) = native.bytes_158_15a {
        for (offset, value) in [0x158, 0x159, 0x15A].into_iter().zip(bytes) {
            block.set_u8(offset, value)?;
        }
    }
    for (base, values) in [
        (0x24, state.angles),
        (0x34, state.position),
        (0x44, state.angles),
        (0x54, state.position),
        (0x78, native.draw_position),
        (0x84, state.home_angles),
        (0x90, state.home),
    ] {
        for (offset, value) in [base, base + 4, base + 8].into_iter().zip(values) {
            block.set_u32(offset, value as u32)?;
        }
    }
    for offset in [0x40, 0x60] {
        block.set_u32(offset, state.word_40 as u32)?;
    }
    if let Some(value) = inputs.transform_word_0c {
        for offset in [0x30, 0x50] {
            block.set_u32(offset, value)?;
        }
    }
    for (offset, value) in (0x64..=0x74).step_by(2).zip(native.matrix) {
        block.set_u16(offset, value as u16)?;
    }
    let extra = if created.record.extra_frame_words == 0 {
        Value::ZERO
    } else {
        Value::Ptr(Ptr::Heap(
            created
                .frame
                .event_word
                .wrapping_add(u32::from(created.record.event_count).wrapping_mul(4))
                .wrapping_mul(4),
        ))
    };
    block.set_value(0x118, extra)?;
    Ok(block)
}

impl InitialState {
    pub(crate) fn check_bound_native_history(&self, world: &World) -> Result<(), ActorError> {
        if !self.native_history_bound {
            return Ok(());
        }
        world
            .progress_history
            .as_ref()
            .ok_or_else(|| error("native history owner missing"))?
            .check_runtime_initial(&self.owner.key(), world)
    }

    pub(crate) fn check_installed_world(&self, world: &World) -> Result<(), ActorError> {
        if !self.world_installed
            || !self
                .bound_world
                .as_ref()
                .is_some_and(|key| key.matches(&world.lifecycle.key()))
            || !world.heap.frame_blocks().is_some_and(|frames| {
                self.frame_key.matches(&frames.owner_key())
                    && frames
                        .initial_owner_key()
                        .is_some_and(|key| key.matches(&self.owner.key()))
            })
        {
            return Err(error(
                "foreign or uninstalled initial World/pool/frame owner",
            ));
        }
        self.check_bound_native_history(world)
    }

    pub(crate) fn bind_installed_history(&mut self, world: &World) -> Result<(), ActorError> {
        self.check_installed_world(world)?;
        world
            .progress_history
            .as_ref()
            .ok_or_else(|| error("native history owner missing"))?
            .check_runtime_initial(&self.owner.key(), world)?;
        self.native_history_bound = true;
        Ok(())
    }

    pub(crate) fn secondary_world_head(&self, world: &World) -> Result<Option<usize>, ActorError> {
        self.check_installed_world(world)?;
        self.secondary_list_head_index()
    }

    /// World index of the `[0x0007DCC0]` list head, whose pool may be primary.
    pub(crate) fn secondary_list_head_index(&self) -> Result<Option<usize>, ActorError> {
        self.secondary
            .active()
            .first()
            .copied()
            .map(|object| self.world_object_index(object))
            .transpose()
    }

    pub(crate) const fn has_installed_world(&self) -> bool {
        self.world_installed
    }

    /// Stable host object-table index of either original pool's slot.
    /// Secondary slots follow the resource-sized primary range; their guest addresses stay separate.
    pub fn world_object_index(&self, object: PoolObject) -> Result<usize, ActorError> {
        match object.pool {
            PoolKind::Primary => Ok(object.object.0),
            PoolKind::Secondary => usize::try_from(self.primary.object_limit())
                .map_err(error)?
                .checked_add(object.object.0)
                .ok_or_else(|| error("secondary index overflow")),
        }
    }

    /// Memory pool of a World object index, the inverse of [`Self::world_object_index`].
    /// Primary slots come first, then the secondary range of `word(header+0x34)` slots; any other
    /// index belongs to neither pool and is a typed error.
    pub fn pool_object_of(&self, index: usize) -> Result<PoolObject, ActorError> {
        let primary = usize::try_from(self.primary.object_limit()).map_err(error)?;
        if index < primary {
            return Ok(PoolObject {
                pool: PoolKind::Primary,
                object: ObjectId(index),
            });
        }
        let secondary = usize::try_from(self.secondary.object_limit()).map_err(error)?;
        match index.checked_sub(primary) {
            Some(slot) if slot < secondary => Ok(PoolObject {
                pool: PoolKind::Secondary,
                object: ObjectId(slot),
            }),
            _ => Err(error(format!(
                "object index {index} is outside both pools ({primary} primary, {secondary} secondary)"
            ))),
        }
    }

    /// Moves completed primary and secondary constructor fields into the bound World once.
    /// No VM instruction executes here, no frame payload is copied, and residual bytes stay unknown.
    /// This must precede every execution attachment, so later callbacks cannot be overwritten.
    pub fn install_initial_world(
        &mut self,
        world: &mut World,
        layout: GuestObjectLayout,
        inputs: InitialWorldInputs,
    ) -> Result<(), ActorError> {
        if !self.pools_reset
            || self.initial_pairs.is_none()
            || !self.traversal_finished
            || self.world_installed
            || !self.execution_attachments.is_empty()
        {
            return Err(error("construction incomplete or handoff already consumed"));
        }
        if self
            .primary_residue
            .as_ref()
            .is_some_and(|residue| residue.layout != layout)
        {
            return Err(error(
                "TPSX residue layout differs from its established allocator span",
            ));
        }
        let frames = world
            .heap
            .frame_blocks()
            .ok_or_else(|| error("missing frame owner"))?;
        if frames.guest_base_address() != Some(world.guest.heap_base)
            || !frames.owner_key().matches(&self.frame_key)
            || !frames
                .initial_owner_key()
                .is_some_and(|key| key.matches(&self.owner.key()))
            || self
                .bound_world
                .as_ref()
                .is_some_and(|key| !key.matches(&world.lifecycle.key()))
        {
            return Err(error("lifecycle owner mismatch"));
        }
        // Prepare each block without observing or overwriting unrelated World shell fields.
        let mut objects = Vec::new();
        let mut actor_bindings = Vec::new();
        let mut next_actor = world.actors.len();
        for created in &self.objects {
            let identity = created.identity();
            let index = self.world_object_index(identity)?;
            let actor = if let Some(actor) = world.actor_of(index) {
                if world.actor(actor)?.object != index {
                    return Err(error("foreign actor mapping"));
                }
                actor
            } else {
                let actor = next_actor;
                next_actor = next_actor
                    .checked_add(1)
                    .ok_or_else(|| error("actor index overflow"))?;
                actor
            };
            let address = layout.address(identity).map_err(error)?;
            actor_bindings.push((identity, actor));
            if world
                .guest
                .objects
                .get(index)
                .is_some_and(|old| *old != 0 && *old != address)
            {
                return Err(error("foreign guest mapping"));
            }
            let block = match created {
                InitialObject::Ordinary(created) => primary_record(
                    created,
                    actor,
                    inputs,
                    self.primary_residue
                        .as_ref()
                        .and_then(|residue| residue.records.get(identity.object.0)),
                    self.primary_residue
                        .as_ref()
                        .is_some_and(|r| r.reset_complete),
                )?,
                InitialObject::Secondary(created) => {
                    let native = self
                        .secondary
                        .object(created.object)
                        .ok_or_else(|| error("secondary current owner"))?;
                    let mut block = Block::unknown(
                        super::SECONDARY_OBJECT_STRIDE as usize,
                        "native initial secondary object",
                    );
                    for offset in native.defined_offsets() {
                        if let Some(value) = native.word(offset) {
                            let value = match value {
                                SecondaryValue::Word(value) => Value::Int(value as i32),
                                SecondaryValue::Dpsx(value) => Value::Ptr(Ptr::Dpsx(value.0)),
                                SecondaryValue::Path(value) => path(value),
                                SecondaryValue::SecondaryListSentinel => {
                                    Value::Ptr(Ptr::Engine(EngineWord::ConstructorSentinel))
                                }
                                SecondaryValue::Object(value) => link(
                                    value
                                        .map(|object| {
                                            self.world_object_index(PoolObject {
                                                pool: PoolKind::Secondary,
                                                object,
                                            })
                                        })
                                        .transpose()?,
                                ),
                                SecondaryValue::Frame(value) => {
                                    let address = frames.guest_address(value).map_err(error)?;
                                    Value::Ptr(Ptr::Heap(
                                        address.wrapping_sub(world.guest.heap_base),
                                    ))
                                }
                            };
                            block.set_value(offset, value)?;
                        } else if let Some(value) = native.halfword(offset) {
                            block.set_u16(offset, value)?;
                        } else if let Some(value) = native.byte(offset) {
                            block.set_u8(offset, value)?;
                        }
                    }
                    block
                }
            };
            objects.push((
                index,
                address,
                actor,
                Actor {
                    object: index,
                    obj: block,
                    frame: created.frame().base_word.wrapping_mul(4),
                    sp: created.record().frame_base_words,
                },
            ));
        }
        for (position, object) in self.primary.active().iter().enumerate() {
            let next = self.primary.active().get(position + 1).map(|id| id.0);
            let previous = position
                .checked_sub(1)
                .and_then(|i| self.primary.active().get(i))
                .map(|id| id.0);
            let (_, _, _, actor) = objects
                .iter_mut()
                .find(|(index, _, _, _)| *index == object.0)
                .ok_or_else(|| error("primary constructor absent"))?;
            actor.obj.set_value(0x0C, link(next))?;
            actor.obj.set_value(0x10, link(previous))?;
        }
        let free_ids = self.primary.free_slots().collect::<Vec<_>>();
        let mut free_records = Vec::with_capacity(free_ids.len());
        for (position, id) in free_ids.iter().enumerate() {
            let mut block = reset_primary_record(
                self.primary_residue
                    .as_ref()
                    .and_then(|residue| residue.records.get(id.0)),
                false,
                self.primary_residue
                    .as_ref()
                    .is_some_and(|r| r.reset_complete),
            )?;
            let next = free_ids.get(position + 1).map(|id| id.0);
            block.set_value(0x0C, link(next))?;
            let address = layout
                .address(PoolObject {
                    pool: PoolKind::Primary,
                    object: *id,
                })
                .map_err(error)?;
            free_records.push((id.0, address, block));
        }
        let size = objects
            .iter()
            .map(|(index, _, _, _)| index + 1)
            .max()
            .unwrap_or(0)
            .max(world.objects.len())
            .max(self.primary.object_limit() as usize);
        world.objects.resize(size, ObjectEntry::Removed);
        world.guest.objects.resize(size, 0);
        for (index, address, block) in free_records {
            *world
                .objects
                .get_mut(index)
                .ok_or_else(|| error("prepared free object index"))? = ObjectEntry::Static(block);
            *world
                .guest
                .objects
                .get_mut(index)
                .ok_or_else(|| error("prepared free guest index"))? = address;
        }
        for (index, address, actor_index, actor) in objects {
            if actor_index == world.actors.len() {
                world.actors.push(actor);
            } else {
                *world.actor_mut(actor_index)? = actor;
            }
            *world
                .objects
                .get_mut(index)
                .ok_or_else(|| error("prepared object index"))? = ObjectEntry::Ported(actor_index);
            *world
                .guest
                .objects
                .get_mut(index)
                .ok_or_else(|| error("prepared guest index"))? = address;
        }
        world.object_order = self
            .primary
            .active()
            .iter()
            .map(|ObjectId(index)| *index)
            .collect();
        let (capacity, list) = self
            .initial_pairs
            .take()
            .ok_or_else(|| error("initial pair storage already transferred"))?;
        world.pairs.capacity = capacity;
        world.pairs.list = Some(list);
        world.pairs.count = Some(0);
        world.pairs.rebuilds = 0;
        // The source reset does not write 7DB28. Its actual script writer sets the live mask.
        self.world_installed = true;
        self.primary_residue = None;
        self.installed_actors = actor_bindings;
        self.bound_world = Some(world.lifecycle.key());
        Ok(())
    }
}
