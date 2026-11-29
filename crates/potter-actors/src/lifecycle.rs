//! Object removal of `fn_0003A0C0` for a ported actor.
//!
//! The first call clears pair membership, object references and graphics-record ownership, then sets
//! [`REMOVE_STARTED`]. Final unlinking is controlled by the caller-supplied voice mask, not by a tick
//! number. The guest allocator and object free lists are not host lifetime mechanisms and are not
//! modelled here: the result identifies their calls in original order while [`ObjectEntry::Removed`]
//! removes the actor from the host's active list.

use crate::natives::SoundRequest;
use crate::value::{Ptr, Value};
use crate::world::{ObjectEntry, World};
use crate::{ActorError, unsupported};

/// `[obj+0x9C]`: the first removal stage has run (`0x0003A124..0x0003A128`).
pub const REMOVE_STARTED: u32 = 0x2000_0000;
/// `[obj+0xA0]`: select the second object/free-list pair (`0x0003A15C`, `0x0003A1A8`).
pub const SECOND_LIST: u32 = 0x0002_0000;

/// The result of one removal call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalStatus {
    /// A non-zero voice mask keeps the actor linked after the first stage.
    WaitingForVoice,
    /// The actor was unlinked from the host's active object list.
    Unlinked,
}

/// A block passed to `fn_000482E0` by the original final removal path.
///
/// This is an explicit boundary, not a claim that the guest heap metadata was changed. The script
/// frame precedes the secondary animation block. The object record itself is recycled through an
/// object free list, not passed to this allocator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocatorCall {
    /// `[obj+0x08]`, represented by [`crate::world::Actor::frame`] in the host.
    ScriptFrame {
        /// Byte offset in the script heap.
        heap_offset: u32,
    },
    /// `[obj+0x144]` on the primary-list path.
    SecondaryAnimation {
        /// Byte offset in the script heap.
        heap_offset: u32,
    },
}

/// The object free list selected by the original final removal path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeList {
    /// Head `[0x0007DCBC]`, active count `[0x0007F430]` (`0x0003A264..0x0003A298`).
    Primary,
}

/// What one call changed, and which guest lifetime operations remain outside the host component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    /// Whether this call waited or unlinked the actor.
    pub status: RemovalStatus,
    /// Whether this call executed the one-time first stage.
    pub first_stage: bool,
    /// Number of `[+0xDC]`, `[+0xD8]`, `[+0xE0]` words cleared in all listed objects.
    pub references_cleared: usize,
    /// The byte `[obj+0xAF]` passed to `fn_00052CF0` when `[obj+0xBC]` was non-zero.
    pub release_slot: Option<u8>,
    /// Guest allocator calls of the final path, in original order; none is executed by this component.
    pub allocator_calls: Vec<AllocatorCall>,
    /// Previous object (`[obj+0x10]`) before active-list unlinking.
    pub previous: Option<usize>,
    /// Next object (`[obj+0x0C]`) before active-list unlinking.
    pub next: Option<usize>,
    /// The guest free list to which the original adds the object record. The host keeps the record as
    /// [`ObjectEntry::Removed`] and does not emulate that list or its active-count word.
    pub recycle: Option<FreeList>,
}

impl Removal {
    fn waiting(first_stage: bool, references_cleared: usize) -> Self {
        Removal {
            status: RemovalStatus::WaitingForVoice,
            first_stage,
            references_cleared,
            release_slot: None,
            allocator_calls: Vec::new(),
            previous: None,
            next: None,
            recycle: None,
        }
    }
}

fn object_value(world: &World, object: usize, offset: u32) -> Result<Value, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(a)) => world.actor(*a)?.obj.value(offset),
        Some(ObjectEntry::Static(b)) => b.value(offset),
        Some(ObjectEntry::Removed) => Err(ActorError::Range(format!(
            "removal: object {object} is already unlinked"
        ))),
        None => Err(ActorError::Range(format!("removal: object {object}"))),
    }
}

fn set_object_value(
    world: &mut World,
    object: usize,
    offset: u32,
    value: Value,
) -> Result<(), ActorError> {
    match world.objects.get_mut(object) {
        Some(ObjectEntry::Ported(a)) => {
            let a = *a;
            world.actor_mut(a)?.obj.set_value(offset, value)
        }
        Some(ObjectEntry::Static(b)) => b.set_value(offset, value),
        Some(ObjectEntry::Removed) => Err(ActorError::Range(format!(
            "removal: object {object} is already unlinked"
        ))),
        None => Err(ActorError::Range(format!("removal: object {object}"))),
    }
}

fn object_link(world: &World, a: usize, offset: u32) -> Result<Option<usize>, ActorError> {
    let value = world.actor(a)?.obj.value(offset)?;
    if value == Value::ZERO {
        return Ok(None);
    }
    match world.as_ptr(value, "object-list link")? {
        Ptr::Object(object) => Ok(Some(object)),
        p => unsupported(format!(
            "removal: list link +{offset:#x} is {p:?}, not an object (0x0003A22C)"
        )),
    }
}

fn link_value(object: Option<usize>) -> Value {
    object.map_or(Value::ZERO, |o| Value::Ptr(Ptr::Object(o)))
}

/// `fn_00039D44` at `0x0003A10C`: clear references in `+0xDC`, `+0xD8`, `+0xE0` order in every
/// listed object, including static objects and the departing object itself.
fn clear_references(world: &mut World, departing: usize) -> Result<usize, ActorError> {
    let mut cleared = 0usize;
    let mut current = world.first_object();
    while let Some(object) = current {
        for offset in [0xDC, 0xD8, 0xE0] {
            let value = object_value(world, object, offset)?;
            let is_departing = value != Value::ZERO
                && matches!(world.as_ptr(value, "object reference"), Ok(Ptr::Object(o)) if o == departing);
            if is_departing {
                set_object_value(world, object, offset, Value::ZERO)?;
                cleared = cleared
                    .checked_add(1)
                    .ok_or_else(|| ActorError::Range("removal reference count".into()))?;
            }
        }
        current = world.next_object(object);
    }
    Ok(cleared)
}

/// One call of `fn_0003A0C0` for a ported actor.
///
/// `voice_mask` is the current sound-service result corresponding to `[obj+0xB8]`; it is deliberately
/// an input because this component neither owns nor derives voice completion. A non-zero value waits
/// after the one-time first stage. Zero executes the final path immediately. The function never reads
/// a trace, clock or tick counter.
///
/// The primary active-list links and scalar object stores follow the original order. The returned
/// [`Removal::allocator_calls`] and [`Removal::recycle`] describe guest lifetime operations that are
/// not executed. The secondary-list branch is outside this component and returns `Unsupported`.
pub fn remove(world: &mut World, a: usize, voice_mask: u32) -> Result<Removal, ActorError> {
    let object = world.actor(a)?.object;
    if world.objects.get(object) != Some(&ObjectEntry::Ported(a)) {
        return Err(ActorError::Range(format!(
            "removal: actor {a} is not linked as object {object}"
        )));
    }

    let mut references_cleared = 0usize;
    let mut f9c = world.actor(a)?.obj.u32(0x9C)?;
    let first_stage = f9c & REMOVE_STARTED == 0;
    if first_stage {
        if f9c & crate::pairs::PAIR_MEMBER != 0 {
            f9c &= !crate::pairs::PAIR_MEMBER;
            world.engine.pair_request = 1;
            world.actor_mut(a)?.obj.set_u32(0x9C, f9c)?;
        }
        references_cleared = clear_references(world, object)?;
        crate::effects::remove_owner(world, a)?;
        world
            .actor_mut(a)?
            .obj
            .set_u32(0x9C, f9c | REMOVE_STARTED)?;
    }

    if voice_mask != 0 {
        return Ok(Removal::waiting(first_stage, references_cleared));
    }

    let ac = world.actor(a)?;
    let a0 = ac.obj.u32(0xA0)?;
    if a0 & SECOND_LIST != 0 {
        return unsupported(
            "removal into the second object/free-list pair ([obj+0xA0] & 0x20000, 0x0003A1B4)",
        );
    }
    let frame = ac.frame;
    let secondary = world.secondary(a)?;
    let release_handle = ac.obj.u32(0xBC)?;
    let release_slot = if release_handle != 0 {
        Some(ac.obj.u8(0xAF)?)
    } else {
        None
    };
    let previous = object_link(world, a, 0x10)?;
    let next = object_link(world, a, 0x0C)?;

    let mut allocator_calls = vec![AllocatorCall::ScriptFrame { heap_offset: frame }];
    if let Some(heap_offset) = secondary {
        allocator_calls.push(AllocatorCall::SecondaryAnimation { heap_offset });
    }
    if let Some(slot) = release_slot {
        world.sound.push(SoundRequest::Release {
            actor: a,
            slot,
            handle: release_handle,
        });
    }
    let ac = world.actor_mut(a)?;
    ac.obj.set_u32(0xBC, 0)?;
    ac.obj.set_u32(0xB8, 0)?;
    ac.obj.set_u32(0xA0, 0)?;
    ac.obj.set_u32(0x9C, 0)?;

    if let Some(next) = next {
        set_object_value(world, next, 0x10, link_value(previous))?;
    }
    if let Some(previous) = previous {
        set_object_value(world, previous, 0x0C, link_value(next))?;
    }
    world.actor_mut(a)?.obj.set_value(0x10, Value::ZERO)?;
    let entry = world
        .objects
        .get_mut(object)
        .ok_or_else(|| ActorError::Range(format!("removal: object {object}")))?;
    *entry = ObjectEntry::Removed;

    Ok(Removal {
        status: RemovalStatus::Unlinked,
        first_stage,
        references_cleared,
        release_slot,
        allocator_calls,
        previous,
        next,
        recycle: Some(FreeList::Primary),
    })
}
