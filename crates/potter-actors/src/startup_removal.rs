//! Source-ordered `fn_0003A0C0` removal over a borrowed startup owner.
//!
//! Object links are decoded and encoded by the owner ([`Owner::decode_link`], [`Owner::encode_link`]);
//! by default `Value::Ptr(Ptr::Object(index))` is scoped by the pool of the list being unlinked.
//! A live owner gives each link its target's own pool: the secondary list can contain primary
//! objects (variant 1 of `fn_00039618` from a secondary caller). The helper performs no host
//! World/list mutation and no whole-record clearing. External helpers are real fallible calls in
//! source order; the adapter retains responsibility for their concrete effects.

use crate::ActorError;
use crate::actor_bootstrap::ObjectId;
use crate::initial_objects::{PoolKind, PoolObject};
use crate::value::{Ptr, Value};

/// Borrowed live state and external effects required by `fn_0003A0C0`.
pub trait Owner {
    /// Reads an object field. Width is in bits and is 8, 16 or 32.
    fn read_object(
        &mut self,
        object: PoolObject,
        offset: u32,
        width: u32,
        pc: u32,
    ) -> Result<Value, ActorError>;

    /// Writes an object field without resetting any other field. Width is in bits.
    fn write_object(
        &mut self,
        object: PoolObject,
        offset: u32,
        value: Value,
        width: u32,
        pc: u32,
    ) -> Result<(), ActorError>;

    /// Sets the pair-request global at `0x0003A104`.
    fn set_pair_request(&mut self, pc: u32) -> Result<(), ActorError>;

    /// Executes the fallible `0x00039D44` reference walk at `0x0003A10C`.
    fn clear_references(&mut self, object: PoolObject, pc: u32) -> Result<(), ActorError>;

    /// Executes the fallible graphics-owner removal `0x00053A64` at `0x0003A114`.
    fn remove_graphics_owner(&mut self, object: PoolObject, pc: u32) -> Result<(), ActorError>;

    /// Executes `0x000482E0` on a non-null frame field through the shared frame owner.
    fn free_frame(
        &mut self,
        object: PoolObject,
        offset: u32,
        frame: Value,
        pc: u32,
    ) -> Result<(), ActorError>;

    /// Executes `0x00052CF0` with actual object `+0xAF` and `+0xBC` values.
    fn release(&mut self, slot: u8, handle: u32, pc: u32) -> Result<(), ActorError>;

    /// Reads the active-list head for the selected pool.
    fn read_active_head(
        &mut self,
        pool: PoolKind,
        pc: u32,
    ) -> Result<Option<PoolObject>, ActorError>;

    /// Writes the active-list head for the selected pool. The primary head store `0x0003A26C`
    /// is reached only by a list head of the primary branch; an owner must reject it for a primary
    /// object heading the secondary list and for a non-primary next head.
    fn write_active_head(
        &mut self,
        pool: PoolKind,
        head: Option<PoolObject>,
        pc: u32,
    ) -> Result<(), ActorError>;

    /// Reads the free-list head for the selected pool.
    fn read_free_head(&mut self, pool: PoolKind, pc: u32)
    -> Result<Option<PoolObject>, ActorError>;

    /// Writes the free-list head for the selected pool.
    fn write_free_head(
        &mut self,
        pool: PoolKind,
        head: Option<PoolObject>,
        pc: u32,
    ) -> Result<(), ActorError>;

    /// Reads the selected pool's active count.
    fn read_active_count(&mut self, pool: PoolKind, pc: u32) -> Result<u32, ActorError>;

    /// Writes the selected pool's active count.
    fn write_active_count(&mut self, pool: PoolKind, count: u32, pc: u32)
    -> Result<(), ActorError>;

    /// Decodes an object link read at `pc` by the `list` branch. The default scopes the index by
    /// `list`; a live owner returns the target's own pool, which may differ in a mixed list.
    fn decode_link(
        &mut self,
        value: Value,
        list: PoolKind,
        pc: u32,
    ) -> Result<Option<PoolObject>, ActorError> {
        link(value, list, pc)
    }

    /// Encodes an object link for a store. The default is the pool-scoped index of `object`.
    fn encode_link(&mut self, object: Option<PoolObject>) -> Result<Value, ActorError> {
        Ok(link_value(object))
    }
}

/// Result of the source operations performed by this call, not a host lifetime claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Outcome {
    /// Actual object `+0xB8` was nonzero after the first-stage operations.
    Waiting,
    /// All selected unlink/free-list operations completed through the borrowed owner.
    Unlinked,
}

/// Executes one source-ordered removal call for an already selected primary or secondary object.
pub fn remove(owner: &mut impl Owner, object: PoolObject) -> Result<Outcome, ActorError> {
    let mut flags = word(
        owner.read_object(object, 0x9C, 32, 0x0003_A0D4)?,
        0x0003_A0D4,
    )?;
    if flags & 0x2000_0000 == 0 {
        if flags & 0x4000_0000 != 0 {
            owner.set_pair_request(0x0003_A104)?;
            flags &= 0xBFFF_FFFF;
            owner.write_object(object, 0x9C, Value::Int(flags as i32), 32, 0x0003_A108)?;
        }
        owner.clear_references(object, 0x0003_A10C)?;
        owner.remove_graphics_owner(object, 0x0003_A114)?;
        let current = word(
            owner.read_object(object, 0x9C, 32, 0x0003_A11C)?,
            0x0003_A11C,
        )?;
        owner.write_object(
            object,
            0x9C,
            Value::Int((current | 0x2000_0000) as i32),
            32,
            0x0003_A128,
        )?;
    }

    let waiting = word(
        owner.read_object(object, 0xB8, 32, 0x0003_A12C)?,
        0x0003_A12C,
    )?;
    if waiting != 0 {
        return Ok(Outcome::Waiting);
    }

    let frame = owner.read_object(object, 0x08, 32, 0x0003_A13C)?;
    if !frame.is_zero() {
        require_frame(frame, 0x0003_A13C)?;
        owner.free_frame(object, 0x08, frame, 0x0003_A14C)?;
    }
    let a0 = word(
        owner.read_object(object, 0xA0, 32, 0x0003_A154)?,
        0x0003_A154,
    )?;
    let secondary = a0 & 0x0002_0000 != 0;
    if !secondary {
        let frame = owner.read_object(object, 0x144, 32, 0x0003_A168)?;
        if !frame.is_zero() {
            require_frame(frame, 0x0003_A168)?;
            owner.free_frame(object, 0x144, frame, 0x0003_A178)?;
        }
    }

    let release_handle = word(
        owner.read_object(object, 0xBC, 32, 0x0003_A180)?,
        0x0003_A180,
    )?;
    if release_handle != 0 {
        let slot = word(
            owner.read_object(object, 0xAF, 8, 0x0003_A190)?,
            0x0003_A190,
        )?;
        let slot = u8::try_from(slot)
            .map_err(|_| ActorError::Range("startup removal release slot exceeds byte".into()))?;
        owner.release(slot, release_handle, 0x0003_A194)?;
    }
    let unlink_flags = word(
        owner.read_object(object, 0xA0, 32, 0x0003_A19C)?,
        0x0003_A19C,
    )?;
    owner.write_object(object, 0xBC, Value::ZERO, 32, 0x0003_A1A4)?;
    owner.write_object(object, 0xB8, Value::ZERO, 32, 0x0003_A1B0)?;
    if unlink_flags & 0x0002_0000 != 0 {
        unlink_secondary(owner, object)?;
    } else {
        unlink_primary(owner, object)?;
    }
    Ok(Outcome::Unlinked)
}

fn word(value: Value, pc: u32) -> Result<u32, ActorError> {
    value
        .int(&format!("startup removal scalar at {pc:#010x}"))
        .map(|value| value as u32)
}

fn require_frame(value: Value, pc: u32) -> Result<(), ActorError> {
    match value {
        Value::Ptr(Ptr::Heap(_)) => Ok(()),
        _ => Err(ActorError::Kind(format!(
            "startup removal frame at {pc:#010x}: expected heap pointer or null, got {value:?}"
        ))),
    }
}

pub(crate) fn link(
    value: Value,
    pool: PoolKind,
    pc: u32,
) -> Result<Option<PoolObject>, ActorError> {
    match value {
        Value::Int(0) => Ok(None),
        Value::Ptr(Ptr::Object(index)) => Ok(Some(PoolObject {
            pool,
            object: ObjectId(index),
        })),
        _ => Err(ActorError::Kind(format!(
            "startup removal object link at {pc:#010x}: expected null or Object, got {value:?}"
        ))),
    }
}

fn link_value(object: Option<PoolObject>) -> Value {
    object.map_or(Value::ZERO, |object| {
        Value::Ptr(Ptr::Object(object.object.0))
    })
}

fn check_pool(object: Option<PoolObject>, pool: PoolKind, pc: u32) -> Result<(), ActorError> {
    if object.is_some_and(|object| object.pool != pool) {
        return Err(ActorError::Kind(format!(
            "startup removal pool head at {pc:#010x} belongs to another pool"
        )));
    }
    Ok(())
}

fn unlink_primary(owner: &mut impl Owner, object: PoolObject) -> Result<(), ActorError> {
    let next_value = owner.read_object(object, 0x0C, 32, 0x0003_A22C)?;
    let next = owner.decode_link(next_value, PoolKind::Primary, 0x0003_A22C)?;
    owner.write_object(object, 0xA0, Value::ZERO, 32, 0x0003_A230)?;
    // Branch delay at 3A234: this store executes on both next-link paths.
    owner.write_object(object, 0x9C, Value::ZERO, 32, 0x0003_A238)?;
    if next.is_some() {
        let previous_value = owner.read_object(object, 0x10, 32, 0x0003_A23C)?;
        let previous = owner.decode_link(previous_value, PoolKind::Primary, 0x0003_A23C)?;
        let next =
            next.ok_or_else(|| ActorError::Range("startup removal next disappeared".into()))?;
        let previous = owner.encode_link(previous)?;
        owner.write_object(next, 0x10, previous, 32, 0x0003_A244)?;
    }
    let previous_value = owner.read_object(object, 0x10, 32, 0x0003_A248)?;
    let previous = owner.decode_link(previous_value, PoolKind::Primary, 0x0003_A248)?;
    if previous.is_some() {
        let next_value = owner.read_object(object, 0x0C, 32, 0x0003_A258)?;
        let next = owner.decode_link(next_value, PoolKind::Primary, 0x0003_A258)?;
        let previous = previous
            .ok_or_else(|| ActorError::Range("startup removal previous disappeared".into()))?;
        let next = owner.encode_link(next)?;
        owner.write_object(previous, 0x0C, next, 32, 0x0003_A260)?;
    } else {
        let next_value = owner.read_object(object, 0x0C, 32, 0x0003_A264)?;
        let next = owner.decode_link(next_value, PoolKind::Primary, 0x0003_A264)?;
        // 3A26C always writes the primary head. The owner rejects a primary object that heads the
        // secondary list (the original would overwrite [7DCB8]) and a cross-pool primary head.
        owner.write_active_head(PoolKind::Primary, next, 0x0003_A26C)?;
    }
    recycle(
        owner,
        object,
        PoolKind::Primary,
        0x0003_A274,
        0x0003_A27C,
        0x0003_A280,
        0x0003_A288,
        0x0003_A290,
        0x0003_A298,
    )
}

fn unlink_secondary(owner: &mut impl Owner, object: PoolObject) -> Result<(), ActorError> {
    let next_value = owner.read_object(object, 0x0C, 32, 0x0003_A1B4)?;
    let next = owner.decode_link(next_value, PoolKind::Secondary, 0x0003_A1B4)?;
    owner.write_object(object, 0xA0, Value::ZERO, 32, 0x0003_A1B8)?;
    // Branch delay at 3A1BC, including a null next link.
    owner.write_object(object, 0x9C, Value::ZERO, 32, 0x0003_A1C0)?;
    if next.is_some() {
        let previous_value = owner.read_object(object, 0x10, 32, 0x0003_A1C4)?;
        let previous = owner.decode_link(previous_value, PoolKind::Secondary, 0x0003_A1C4)?;
        let next =
            next.ok_or_else(|| ActorError::Range("startup removal next disappeared".into()))?;
        let previous = owner.encode_link(previous)?;
        owner.write_object(next, 0x10, previous, 32, 0x0003_A1CC)?;
    }
    let previous_value = owner.read_object(object, 0x10, 32, 0x0003_A1D0)?;
    let previous = owner.decode_link(previous_value, PoolKind::Secondary, 0x0003_A1D0)?;
    if previous.is_some() {
        let next_value = owner.read_object(object, 0x0C, 32, 0x0003_A1E0)?;
        let next = owner.decode_link(next_value, PoolKind::Secondary, 0x0003_A1E0)?;
        let previous = previous
            .ok_or_else(|| ActorError::Range("startup removal previous disappeared".into()))?;
        let next = owner.encode_link(next)?;
        owner.write_object(previous, 0x0C, next, 32, 0x0003_A1E8)?;
    } else {
        let next_value = owner.read_object(object, 0x0C, 32, 0x0003_A1EC)?;
        let next = owner.decode_link(next_value, PoolKind::Secondary, 0x0003_A1EC)?;
        // The secondary list may continue with a primary object: it becomes the head (3A1F4).
        owner.write_active_head(PoolKind::Secondary, next, 0x0003_A1F4)?;
    }
    recycle(
        owner,
        object,
        PoolKind::Secondary,
        0x0003_A1FC,
        0x0003_A204,
        0x0003_A208,
        0x0003_A210,
        0x0003_A218,
        0x0003_A220,
    )
}

#[allow(clippy::too_many_arguments)]
fn recycle(
    owner: &mut impl Owner,
    object: PoolObject,
    pool: PoolKind,
    read_free_pc: u32,
    read_count_pc: u32,
    clear_previous_pc: u32,
    write_free_pc: u32,
    write_next_pc: u32,
    write_count_pc: u32,
) -> Result<(), ActorError> {
    let old_free = owner.read_free_head(pool, read_free_pc)?;
    check_pool(old_free, pool, read_free_pc)?;
    let count = owner.read_active_count(pool, read_count_pc)?;
    owner.write_object(object, 0x10, Value::ZERO, 32, clear_previous_pc)?;
    owner.write_free_head(pool, Some(object), write_free_pc)?;
    let count = count.wrapping_sub(1);
    let old_free = owner.encode_link(old_free)?;
    owner.write_object(object, 0x0C, old_free, 32, write_next_pc)?;
    owner.write_active_count(pool, count, write_count_pc)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Op {
        Read(PoolObject, u32, u32, u32),
        Write(PoolObject, u32, Value, u32, u32),
        Pair(u32),
        ClearReferences(PoolObject, u32),
        Graphics(PoolObject, u32),
        Free(PoolObject, u32, Value, u32),
        Release(u8, u32, u32),
        ReadActive(PoolKind, u32),
        WriteActive(PoolKind, Option<PoolObject>, u32),
        ReadFree(PoolKind, u32),
        WriteFree(PoolKind, Option<PoolObject>, u32),
        ReadCount(PoolKind, u32),
        WriteCount(PoolKind, u32, u32),
    }

    struct Mock {
        fields: Vec<(PoolObject, u32, Value)>,
        active: Vec<(PoolKind, Option<PoolObject>)>,
        free: Vec<(PoolKind, Option<PoolObject>)>,
        counts: Vec<(PoolKind, u32)>,
        ops: Vec<Op>,
        fail_at: Option<usize>,
        release_changes_flags: Option<(PoolObject, u32)>,
    }

    impl Mock {
        fn new(pool: PoolKind) -> Self {
            let object = pool_object(pool, 10);
            let next = pool_object(pool, 11);
            let previous = pool_object(pool, 12);
            let old_free = pool_object(pool, 13);
            let mut mock = Self {
                fields: Vec::new(),
                active: vec![(pool, Some(object))],
                free: vec![(pool, Some(old_free))],
                counts: vec![(pool, 1)],
                ops: Vec::new(),
                fail_at: None,
                release_changes_flags: None,
            };
            mock.set(object, 0x9C, 0x4000_0000);
            mock.set(object, 0xB8, 0);
            mock.set(
                object,
                0xA0,
                if pool == PoolKind::Secondary {
                    0x20000
                } else {
                    0
                },
            );
            mock.set_value(object, 0x08, Value::Ptr(Ptr::Heap(0x100)));
            mock.set_value(object, 0x144, Value::Ptr(Ptr::Heap(0x200)));
            mock.set(object, 0xBC, 7);
            mock.set(object, 0xAF, 9);
            mock.set_value(object, 0x0C, Value::Ptr(Ptr::Object(next.object.0)));
            mock.set_value(object, 0x10, Value::Ptr(Ptr::Object(previous.object.0)));
            mock.set(object, 0x150, 0x55);
            mock
        }

        fn set(&mut self, object: PoolObject, offset: u32, value: u32) {
            self.set_value(object, offset, Value::Int(value as i32));
        }

        fn set_value(&mut self, object: PoolObject, offset: u32, value: Value) {
            if let Some((_, _, current)) = self
                .fields
                .iter_mut()
                .find(|(candidate, at, _)| *candidate == object && *at == offset)
            {
                *current = value;
            } else {
                self.fields.push((object, offset, value));
            }
        }

        fn get(&self, object: PoolObject, offset: u32) -> Value {
            self.fields
                .iter()
                .find(|(candidate, at, _)| *candidate == object && *at == offset)
                .map(|(_, _, value)| *value)
                .unwrap()
        }

        fn attempt(&mut self, op: Op) -> Result<(), ActorError> {
            self.ops.push(op);
            if self.fail_at == Some(self.ops.len() - 1) {
                Err(ActorError::Range(format!(
                    "injected removal failure {}",
                    self.ops.len() - 1
                )))
            } else {
                Ok(())
            }
        }

        fn active_head(&self, pool: PoolKind) -> Option<PoolObject> {
            self.active
                .iter()
                .find(|(candidate, _)| *candidate == pool)
                .and_then(|(_, head)| *head)
        }

        fn free_head(&self, pool: PoolKind) -> Option<PoolObject> {
            self.free
                .iter()
                .find(|(candidate, _)| *candidate == pool)
                .and_then(|(_, head)| *head)
        }

        fn count(&self, pool: PoolKind) -> u32 {
            self.counts
                .iter()
                .find(|(candidate, _)| *candidate == pool)
                .map(|(_, count)| *count)
                .unwrap()
        }
    }

    impl Owner for Mock {
        fn read_object(
            &mut self,
            object: PoolObject,
            offset: u32,
            width: u32,
            pc: u32,
        ) -> Result<Value, ActorError> {
            self.attempt(Op::Read(object, offset, width, pc))?;
            Ok(self.get(object, offset))
        }

        fn write_object(
            &mut self,
            object: PoolObject,
            offset: u32,
            value: Value,
            width: u32,
            pc: u32,
        ) -> Result<(), ActorError> {
            self.attempt(Op::Write(object, offset, value, width, pc))?;
            self.set_value(object, offset, value);
            Ok(())
        }

        fn set_pair_request(&mut self, pc: u32) -> Result<(), ActorError> {
            self.attempt(Op::Pair(pc))
        }

        fn clear_references(&mut self, object: PoolObject, pc: u32) -> Result<(), ActorError> {
            self.attempt(Op::ClearReferences(object, pc))
        }

        fn remove_graphics_owner(&mut self, object: PoolObject, pc: u32) -> Result<(), ActorError> {
            self.attempt(Op::Graphics(object, pc))
        }

        fn free_frame(
            &mut self,
            object: PoolObject,
            offset: u32,
            frame: Value,
            pc: u32,
        ) -> Result<(), ActorError> {
            self.attempt(Op::Free(object, offset, frame, pc))
        }

        fn release(&mut self, slot: u8, handle: u32, pc: u32) -> Result<(), ActorError> {
            self.attempt(Op::Release(slot, handle, pc))?;
            if let Some((object, flags)) = self.release_changes_flags {
                self.set(object, 0xA0, flags);
            }
            Ok(())
        }

        fn read_active_head(
            &mut self,
            pool: PoolKind,
            pc: u32,
        ) -> Result<Option<PoolObject>, ActorError> {
            self.attempt(Op::ReadActive(pool, pc))?;
            Ok(self.active_head(pool))
        }

        fn write_active_head(
            &mut self,
            pool: PoolKind,
            head: Option<PoolObject>,
            pc: u32,
        ) -> Result<(), ActorError> {
            self.attempt(Op::WriteActive(pool, head, pc))?;
            self.active.iter_mut().for_each(|(candidate, current)| {
                if *candidate == pool {
                    *current = head;
                }
            });
            Ok(())
        }

        fn read_free_head(
            &mut self,
            pool: PoolKind,
            pc: u32,
        ) -> Result<Option<PoolObject>, ActorError> {
            self.attempt(Op::ReadFree(pool, pc))?;
            Ok(self.free_head(pool))
        }

        fn write_free_head(
            &mut self,
            pool: PoolKind,
            head: Option<PoolObject>,
            pc: u32,
        ) -> Result<(), ActorError> {
            self.attempt(Op::WriteFree(pool, head, pc))?;
            self.free.iter_mut().for_each(|(candidate, current)| {
                if *candidate == pool {
                    *current = head;
                }
            });
            Ok(())
        }

        fn read_active_count(&mut self, pool: PoolKind, pc: u32) -> Result<u32, ActorError> {
            self.attempt(Op::ReadCount(pool, pc))?;
            Ok(self.count(pool))
        }

        fn write_active_count(
            &mut self,
            pool: PoolKind,
            count: u32,
            pc: u32,
        ) -> Result<(), ActorError> {
            self.attempt(Op::WriteCount(pool, count, pc))?;
            self.counts.iter_mut().for_each(|(candidate, current)| {
                if *candidate == pool {
                    *current = count;
                }
            });
            Ok(())
        }
    }

    fn pool_object(pool: PoolKind, index: usize) -> PoolObject {
        PoolObject {
            pool,
            object: ObjectId(index),
        }
    }

    fn read(object: PoolObject, offset: u32, width: u32, pc: u32) -> Op {
        Op::Read(object, offset, width, pc)
    }

    fn write(object: PoolObject, offset: u32, value: u32, pc: u32) -> Op {
        Op::Write(object, offset, Value::Int(value as i32), 32, pc)
    }

    fn write_link(object: PoolObject, offset: u32, value: Option<PoolObject>, pc: u32) -> Op {
        Op::Write(object, offset, link_value(value), 32, pc)
    }

    fn free(object: PoolObject, offset: u32, frame: u32, pc: u32) -> Op {
        Op::Free(object, offset, Value::Ptr(Ptr::Heap(frame)), pc)
    }

    fn primary_success_ops() -> Vec<Op> {
        let object = pool_object(PoolKind::Primary, 10);
        let next = pool_object(PoolKind::Primary, 11);
        let previous = pool_object(PoolKind::Primary, 12);
        let old_free = pool_object(PoolKind::Primary, 13);
        vec![
            read(object, 0x9C, 32, 0x3A0D4),
            Op::Pair(0x3A104),
            write(object, 0x9C, 0, 0x3A108),
            Op::ClearReferences(object, 0x3A10C),
            Op::Graphics(object, 0x3A114),
            read(object, 0x9C, 32, 0x3A11C),
            write(object, 0x9C, 0x2000_0000, 0x3A128),
            read(object, 0xB8, 32, 0x3A12C),
            read(object, 0x08, 32, 0x3A13C),
            free(object, 0x08, 0x100, 0x3A14C),
            read(object, 0xA0, 32, 0x3A154),
            read(object, 0x144, 32, 0x3A168),
            free(object, 0x144, 0x200, 0x3A178),
            read(object, 0xBC, 32, 0x3A180),
            read(object, 0xAF, 8, 0x3A190),
            Op::Release(9, 7, 0x3A194),
            read(object, 0xA0, 32, 0x3A19C),
            write(object, 0xBC, 0, 0x3A1A4),
            write(object, 0xB8, 0, 0x3A1B0),
            read(object, 0x0C, 32, 0x3A22C),
            write(object, 0xA0, 0, 0x3A230),
            write(object, 0x9C, 0, 0x3A238),
            read(object, 0x10, 32, 0x3A23C),
            write_link(next, 0x10, Some(previous), 0x3A244),
            read(object, 0x10, 32, 0x3A248),
            read(object, 0x0C, 32, 0x3A258),
            write_link(previous, 0x0C, Some(next), 0x3A260),
            Op::ReadFree(PoolKind::Primary, 0x3A274),
            Op::ReadCount(PoolKind::Primary, 0x3A27C),
            write(object, 0x10, 0, 0x3A280),
            Op::WriteFree(PoolKind::Primary, Some(object), 0x3A288),
            write_link(object, 0x0C, Some(old_free), 0x3A290),
            Op::WriteCount(PoolKind::Primary, 0, 0x3A298),
        ]
    }

    fn secondary_success_ops() -> Vec<Op> {
        let object = pool_object(PoolKind::Secondary, 10);
        let next = pool_object(PoolKind::Secondary, 11);
        let previous = pool_object(PoolKind::Secondary, 12);
        let old_free = pool_object(PoolKind::Secondary, 13);
        vec![
            read(object, 0x9C, 32, 0x3A0D4),
            Op::Pair(0x3A104),
            write(object, 0x9C, 0, 0x3A108),
            Op::ClearReferences(object, 0x3A10C),
            Op::Graphics(object, 0x3A114),
            read(object, 0x9C, 32, 0x3A11C),
            write(object, 0x9C, 0x2000_0000, 0x3A128),
            read(object, 0xB8, 32, 0x3A12C),
            read(object, 0x08, 32, 0x3A13C),
            free(object, 0x08, 0x100, 0x3A14C),
            read(object, 0xA0, 32, 0x3A154),
            read(object, 0xBC, 32, 0x3A180),
            read(object, 0xAF, 8, 0x3A190),
            Op::Release(9, 7, 0x3A194),
            read(object, 0xA0, 32, 0x3A19C),
            write(object, 0xBC, 0, 0x3A1A4),
            write(object, 0xB8, 0, 0x3A1B0),
            read(object, 0x0C, 32, 0x3A1B4),
            write(object, 0xA0, 0, 0x3A1B8),
            write(object, 0x9C, 0, 0x3A1C0),
            read(object, 0x10, 32, 0x3A1C4),
            write_link(next, 0x10, Some(previous), 0x3A1CC),
            read(object, 0x10, 32, 0x3A1D0),
            read(object, 0x0C, 32, 0x3A1E0),
            write_link(previous, 0x0C, Some(next), 0x3A1E8),
            Op::ReadFree(PoolKind::Secondary, 0x3A1FC),
            Op::ReadCount(PoolKind::Secondary, 0x3A204),
            write(object, 0x10, 0, 0x3A208),
            Op::WriteFree(PoolKind::Secondary, Some(object), 0x3A210),
            write_link(object, 0x0C, Some(old_free), 0x3A218),
            Op::WriteCount(PoolKind::Secondary, 0, 0x3A220),
        ]
    }

    #[test]
    fn primary_and_secondary_full_paths_have_exact_source_order() {
        for (pool, expected) in [
            (PoolKind::Primary, primary_success_ops()),
            (PoolKind::Secondary, secondary_success_ops()),
        ] {
            let object = pool_object(pool, 10);
            let mut mock = Mock::new(pool);
            assert_eq!(remove(&mut mock, object), Ok(Outcome::Unlinked));
            assert_eq!(mock.ops, expected);
            assert_eq!(mock.get(object, 0x150), Value::Int(0x55));
            assert_eq!(mock.free_head(pool), Some(object));
            assert_eq!(mock.count(pool), 0);
        }
    }

    #[test]
    fn every_primary_helper_read_and_store_preserves_the_completed_prefix() {
        let expected = primary_success_ops();
        for failure in 0..expected.len() {
            let mut mock = Mock::new(PoolKind::Primary);
            mock.fail_at = Some(failure);
            assert!(
                remove(&mut mock, pool_object(PoolKind::Primary, 10)).is_err(),
                "failure {failure}"
            );
            assert_eq!(mock.ops, expected[..=failure], "failure {failure}");
        }
    }

    #[test]
    fn every_secondary_helper_read_and_store_preserves_the_completed_prefix() {
        let expected = secondary_success_ops();
        for failure in 0..expected.len() {
            let mut mock = Mock::new(PoolKind::Secondary);
            mock.fail_at = Some(failure);
            assert!(
                remove(&mut mock, pool_object(PoolKind::Secondary, 10)).is_err(),
                "failure {failure}"
            );
            assert_eq!(mock.ops, expected[..=failure], "failure {failure}");
        }
    }

    #[test]
    fn waiting_uses_actual_b8_and_started_object_skips_first_stage_helpers() {
        let object = pool_object(PoolKind::Primary, 10);
        let mut mock = Mock::new(PoolKind::Primary);
        mock.set(object, 0xB8, 1);
        assert_eq!(remove(&mut mock, object), Ok(Outcome::Waiting));
        assert_eq!(mock.ops.len(), 8);
        assert_eq!(
            mock.free_head(PoolKind::Primary),
            Some(pool_object(PoolKind::Primary, 13))
        );

        let mut started = Mock::new(PoolKind::Primary);
        started.set(object, 0x9C, 0x2000_0000);
        started.set(object, 0xB8, 1);
        assert_eq!(remove(&mut started, object), Ok(Outcome::Waiting));
        assert_eq!(
            started.ops,
            [
                read(object, 0x9C, 32, 0x3A0D4),
                read(object, 0xB8, 32, 0x3A12C)
            ]
        );
    }

    #[test]
    fn zero_frames_and_release_skip_their_helpers_without_zeroing_residual_fields() {
        let object = pool_object(PoolKind::Primary, 10);
        let mut mock = Mock::new(PoolKind::Primary);
        mock.set_value(object, 0x08, Value::ZERO);
        mock.set_value(object, 0x144, Value::ZERO);
        mock.set(object, 0xBC, 0);
        assert_eq!(remove(&mut mock, object), Ok(Outcome::Unlinked));
        assert!(
            !mock
                .ops
                .iter()
                .any(|op| matches!(op, Op::Free(..) | Op::Release(..)))
        );
        assert_eq!(mock.get(object, 0x150), Value::Int(0x55));
        assert_eq!(mock.get(object, 0xBC), Value::ZERO);
    }

    #[test]
    fn null_previous_uses_live_next_as_active_head_for_both_pools() {
        for pool in [PoolKind::Primary, PoolKind::Secondary] {
            let object = pool_object(pool, 10);
            let next = pool_object(pool, 11);
            let mut mock = Mock::new(pool);
            mock.set_value(object, 0x10, Value::ZERO);
            assert_eq!(remove(&mut mock, object), Ok(Outcome::Unlinked));
            assert_eq!(mock.active_head(pool), Some(next));
            assert!(
                mock.ops
                    .iter()
                    .any(|op| matches!(op, Op::WriteActive(_, _, _)))
            );
            assert_eq!(mock.free_head(pool), Some(object));
        }
    }

    #[test]
    fn null_next_still_executes_delay_slot_flag_clear_and_recycles_old_free_head() {
        for pool in [PoolKind::Primary, PoolKind::Secondary] {
            let object = pool_object(pool, 10);
            let old_free = pool_object(pool, 13);
            let mut mock = Mock::new(pool);
            mock.set_value(object, 0x0C, Value::ZERO);
            mock.counts[0].1 = 0;
            assert_eq!(remove(&mut mock, object), Ok(Outcome::Unlinked));
            assert_eq!(mock.get(object, 0x9C), Value::ZERO);
            assert_eq!(
                mock.get(object, 0x0C),
                Value::Ptr(Ptr::Object(old_free.object.0))
            );
            assert_eq!(mock.count(pool), u32::MAX);
        }
    }

    #[test]
    fn unlink_branch_uses_flags_reloaded_after_release() {
        let object = pool_object(PoolKind::Primary, 10);
        let mut mock = Mock::new(PoolKind::Primary);
        // The earlier branch skips +144. The helper changes A0 before the second source load.
        mock.set(object, 0xA0, 0x20000);
        mock.release_changes_flags = Some((object, 0));
        assert_eq!(remove(&mut mock, object), Ok(Outcome::Unlinked));
        assert!(
            !mock
                .ops
                .iter()
                .any(|op| matches!(op, Op::Free(_, 0x144, _, _)))
        );
        assert!(
            mock.ops
                .iter()
                .any(|op| matches!(op, Op::Write(_, 0xA0, _, _, 0x3A230)))
        );
        assert!(
            !mock
                .ops
                .iter()
                .any(|op| matches!(op, Op::Write(_, 0xA0, _, _, 0x3A1B8)))
        );
    }

    #[test]
    fn invalid_links_and_frames_fail_at_their_actual_source_pc() {
        let object = pool_object(PoolKind::Primary, 10);
        let mut frame = Mock::new(PoolKind::Primary);
        frame.set_value(object, 0x08, Value::Ptr(Ptr::Object(4)));
        let error = remove(&mut frame, object).unwrap_err();
        assert!(error.to_string().contains("0x0003a13c"), "{error}");

        let mut link = Mock::new(PoolKind::Primary);
        link.set_value(object, 0x0C, Value::Int(1));
        let error = remove(&mut link, object).unwrap_err();
        assert!(error.to_string().contains("0x0003a22c"), "{error}");
    }
}
