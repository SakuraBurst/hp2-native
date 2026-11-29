//! Secondary animation-block initialization of `fn_00039410` on the shared World heap.

use crate::effect_nodes::Store;
use crate::initial_objects::{FrameBlocks, FrameError};
use crate::value::{Ptr, Value};
use crate::world::World;
use crate::{ActorError, Site, vm};

fn failure(site: Site, what: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("{what} at {:#010x}", site.pc))
}

fn object_address(world: &World, actor: usize, pc: u32) -> Result<u32, ActorError> {
    let object = world.actor(actor)?.object;
    world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Range(format!("secondary object address at {pc:#010x}")))
}

fn existing_offset(world: &World, actor: usize, pc: u32) -> Result<Option<u32>, ActorError> {
    match world.actor(actor)?.obj.value(0x144)? {
        Value::Int(0) => Ok(None),
        Value::Ptr(Ptr::Heap(offset)) => Ok(Some(offset)),
        other => Err(ActorError::Kind(format!(
            "secondary pointer at {pc:#010x}: expected heap or null, got {other:?}"
        ))),
    }
}

fn required_offset(world: &World, actor: usize, pc: u32) -> Result<u32, ActorError> {
    existing_offset(world, actor, pc)?.ok_or_else(|| {
        ActorError::Kind(format!(
            "secondary pointer at {pc:#010x}: null after allocation"
        ))
    })
}

fn object_store(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u32,
    value: Value,
) -> Result<(), ActorError> {
    let address = object_address(world, actor, pc)?.wrapping_add(offset);
    let bits = world.guest_word(value)?;
    world.actor_mut(actor)?.obj.set_value(offset, value)?;
    observer.store(
        site.actor,
        site,
        Store {
            pc,
            address,
            width: 4,
            value: bits,
        },
    );
    Ok(())
}

struct StoreContext<'a> {
    world: &'a mut World,
    actor: usize,
    site: Site,
    observer: &'a mut dyn vm::Observer,
}

impl StoreContext<'_> {
    fn heap_store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<(), ActorError> {
        match width {
            2 => self.world.store_heap_half(offset, value as u16)?,
            4 => self.world.heap.set_u32(offset, value)?,
            _ => {
                return Err(ActorError::Range(format!(
                    "secondary store width {width} at {pc:#010x}"
                )));
            }
        }
        self.observer.store(
            self.site.actor,
            self.site,
            Store {
                pc,
                address: self.world.guest.heap_base.wrapping_add(offset),
                width,
                value,
            },
        );
        Ok(())
    }
}

fn byte_store(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u32,
    value: u8,
) -> Result<(), ActorError> {
    let address = object_address(world, actor, pc)?.wrapping_add(offset);
    world.actor_mut(actor)?.obj.set_u8(offset, value)?;
    observer.store(
        site.actor,
        site,
        Store {
            pc,
            address,
            width: 1,
            value: u32::from(value),
        },
    );
    Ok(())
}

/// Ensures the actor's secondary animation block exists and performs the raw `39410` initialization.
///
/// An existing typed heap pointer is returned without any further reads or writes. A null pointer
/// allocates exactly eight words through raw `483DC`, without the `48584` wrapper or payload zeroing.
pub fn ensure(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<u32, ActorError> {
    if site.actor != actor {
        return Err(ActorError::Range(format!(
            "secondary site actor {} differs from {actor}",
            site.actor
        )));
    }
    ensure_subject(world, actor, site, observer)
}

// Property getters/address operations can initialize another object on the caller's script site.
pub(crate) fn ensure_subject(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<u32, ActorError> {
    if let Some(offset) = existing_offset(world, actor, 0x0003_9420)? {
        return Ok(offset);
    }
    let frame_base = world
        .heap
        .frame_blocks()
        .and_then(FrameBlocks::guest_base_address)
        .ok_or_else(|| failure(site, "secondary frame owner/base missing"))?;
    if world.guest.heap_base != frame_base {
        return Err(failure(site, "secondary World/frame guest base mismatch"));
    }
    let allocation = {
        let frames = world
            .heap
            .frame_blocks_mut()
            .ok_or_else(|| failure(site, "secondary frame owner missing"))?;
        frames.allocate_uninitialized_observed(8, |store| observer.store(site.actor, site, store))
    };
    let mut context = StoreContext {
        world,
        actor,
        site,
        observer,
    };
    let allocation = match allocation {
        Ok(allocation) => allocation,
        Err(FrameError::Exhausted { .. }) => {
            object_store(
                context.world,
                context.actor,
                site,
                context.observer,
                0x0003_9438,
                0x144,
                Value::ZERO,
            )?;
            return Err(ActorError::Unsupported {
                what: "secondary null allocation store 0x0003943c".into(),
                site: Some(site),
            });
        }
        Err(error) => return Err(failure(site, error)),
    };
    let offset = allocation
        .payload_word
        .checked_mul(4)
        .ok_or_else(|| failure(site, "secondary heap offset overflow"))?;
    object_store(
        context.world,
        actor,
        site,
        context.observer,
        0x0003_9438,
        0x144,
        Value::Ptr(Ptr::Heap(offset)),
    )?;
    context.heap_store(0x0003_943C, offset, 4, 0)?;
    let offset = required_offset(context.world, actor, 0x0003_9440)?;
    context.heap_store(0x0003_9448, offset + 8, 2, 0x1000)?;
    let offset = required_offset(context.world, actor, 0x0003_944C)?;
    context.heap_store(0x0003_9454, offset + 0x0C, 4, 0)?;
    let offset = required_offset(context.world, actor, 0x0003_9458)?;
    context.heap_store(0x0003_9460, offset + 0x10, 4, 0)?;
    let offset = required_offset(context.world, actor, 0x0003_9464)?;
    context.heap_store(0x0003_946C, offset + 0x18, 2, 0x1000)?;
    let offset = required_offset(context.world, actor, 0x0003_9470)?;
    context.heap_store(0x0003_9478, offset + 0x1C, 4, 0)?;
    byte_store(
        context.world,
        actor,
        site,
        context.observer,
        0x0003_947C,
        0x155,
        0,
    )?;
    Ok(offset)
}

/// Source46F64 (opcode1F2): select the repeated animation bit and retain it for later calls.
pub fn mark_repeat(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let value = vm::pop_wrapping_observed(world, actor, site, 0x46F84, observer)?;
    let n = world.guest_word(value)? >> 12;
    ensure(world, actor, site, observer)?;
    let mask = 1u32.wrapping_shl(n & 31);
    let offset = required_offset(world, actor, 0x46F94)?;
    if world.heap.u32(offset + 0xC)? & mask != 0 {
        //46FB0 reloads the pointer before the object byte store.
        let offset = required_offset(world, actor, 0x46FB0)?;
        byte_store(world, actor, site, observer, 0x46FB4, 0x155, n as u8)?;
        let value = world.heap.u32(offset + 0xC)? & !mask;
        StoreContext {
            world,
            actor,
            site,
            observer,
        }
        .heap_store(0x46FC4, offset + 0xC, 4, value)?;
    }
    let offset = required_offset(world, actor, 0x46FC8)?;
    let value = world.heap.u32(offset + 0xC)? | mask;
    StoreContext {
        world,
        actor,
        site,
        observer,
    }
    .heap_store(0x46FDC, offset + 0xC, 4, value)
}
