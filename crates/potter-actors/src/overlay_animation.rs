//! Reached first secondary animation channel: op1CE/46BFC and tick3A510..3A644.
use crate::{
    ActorError, Site,
    effect_nodes::Store,
    value::{Ptr, Value},
    vm,
    world::World,
};

/// Starts the overlay after the original operand pop. Null retains only the completed SP write.
pub fn start(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let ac = world.actor(actor)?;
    let sp = ac.sp.wrapping_sub(1);
    let offset = ac.frame.wrapping_add(sp.wrapping_mul(4));
    let object = world.guest_address(Ptr::Object(ac.object))?;
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x46C1C,
            address: object.wrapping_add(4),
            width: 4,
            value: world.guest.heap_base.wrapping_add(offset),
        },
    );
    let operand = world.heap.value(offset)?;
    if operand.is_zero() {
        return Ok(());
    }
    crate::initial_secondary::ensure(world, actor, site, observer)?;
    // Reload +144 before each group, as the source does. No mirror secondary block is allocated.
    let sec = required(world, actor)?;
    world.heap.set_value(sec, operand)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x46C40,
            address: world.guest.heap_base.wrapping_add(sec),
            width: 4,
            value: world.guest_word(operand)?,
        },
    );
    let sec = required(world, actor)?;
    for (pc, at, width, value) in [(0x46C4C, sec + 4, 4, 0), (0x46C50, sec + 10, 2, 0)] {
        store_heap(world, actor, site, observer, (pc, at, width, value))?;
    }
    let sec = required(world, actor)?;
    store_heap(world, actor, site, observer, (0x46C5C, sec + 8, 2, 0x1000))?;
    let flags = world.actor(actor)?.obj.u32(0x9C)? | 0x4000;
    let sec = required(world, actor)?;
    world.actor_mut(actor)?.obj.set_u32(0x9C, flags)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x46C6C,
            address: object.wrapping_add(0x9C),
            width: 4,
            value: flags,
        },
    );
    let rec = record(world, world.heap.value(sec)?)?;
    if world.dpsx_u32(rec + 0x10)? != 0 {
        // The model read precedes the actual, currently unreached callback call.
        world.actor(actor)?.obj.value(0xCC)?;
        return crate::unsupported("overlay animation callback235F8 at46C8C");
    }
    Ok(())
}

fn store_heap(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    (pc, at, width, value): (u32, u32, u8, u32),
) -> Result<(), ActorError> {
    match width {
        2 => world.heap.set_u16(at, value as u16)?,
        4 => world.heap.set_u32(at, value)?,
        _ => return Err(ActorError::Range("overlay store width".into())),
    }
    observer.store(
        actor,
        site,
        Store {
            pc,
            address: world.guest.heap_base.wrapping_add(at),
            width,
            value,
        },
    );
    Ok(())
}

fn required(world: &World, actor: usize) -> Result<u32, ActorError> {
    world
        .secondary(actor)?
        .ok_or_else(|| ActorError::Range("overlay animation without secondary block".into()))
}
fn record(world: &World, value: Value) -> Result<u32, ActorError> {
    match world.as_ptr(value, "overlay animation record")? {
        Ptr::Dpsx(offset) => Ok(offset),
        pointer => Err(ActorError::Kind(format!(
            "overlay animation record {pointer:?}"
        ))),
    }
}

/// Op1D2/46E08: ensure the secondary block before the pop, then copy only the operand's low half.
pub fn speed(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    crate::initial_secondary::ensure(world, actor, site, observer)?;
    let ac = world.actor(actor)?;
    let sp = ac.sp.wrapping_sub(1);
    let offset = ac.frame.wrapping_add(sp.wrapping_mul(4));
    let object = world.guest_address(Ptr::Object(ac.object))?;
    let sec = required(world, actor)?;
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x46E28,
            address: object.wrapping_add(4),
            width: 4,
            value: world.guest.heap_base.wrapping_add(offset),
        },
    );
    let value = world.heap.u16(offset)?;
    store_heap(
        world,
        actor,
        site,
        observer,
        (0x46E34, sec.wrapping_add(8), 2, u32::from(value)),
    )
}

/// Advances the overlay channel when object+9C bit4000 is set. Event frames compare the full word;
/// the fractional halfword wraps, and the last-frame branch clears only bit4000 without increment.
pub fn advance(world: &mut World, actor: usize) -> Result<(), ActorError> {
    let sec = required(world, actor)?;
    let fraction = world
        .heap
        .u16(sec + 10)?
        .wrapping_add(world.heap.u16(sec + 8)?);
    world.heap.set_u16(sec + 10, fraction)?;
    while world.heap.u16(required(world, actor)? + 10)? >= 0x1000 {
        let sec = required(world, actor)?;
        world
            .heap
            .set_u16(sec + 10, world.heap.u16(sec + 10)? - 0x1000)?;
        let sec = required(world, actor)?;
        let rec = record(world, world.heap.value(sec)?)?;
        let mut count = world.dpsx_u32(rec)?;
        let mut index = 0u32;
        while index < count {
            let sec = required(world, actor)?;
            let rec = record(world, world.heap.value(sec)?)?;
            let Some(Ptr::Dpsx(events)) = world.dpsx_ptr(rec.wrapping_add(4))? else {
                return Err(ActorError::Range(
                    "overlay events without DPSX array".into(),
                ));
            };
            let at = events.wrapping_add(index.wrapping_mul(4));
            let event_frame = world.dpsx_i16(at)? as u16;
            if u32::from(event_frame) == world.heap.u32(sec + 4)? {
                // Commit each matching event before attempting the next read (3A598).
                let flags = world.actor(actor)?.obj.u16(0x114)?;
                let bits = world.dpsx_i16(at.wrapping_add(2))? as u16;
                world.actor_mut(actor)?.obj.set_u16(0x114, flags | bits)?;
            }
            let sec = required(world, actor)?;
            let rec = record(world, world.heap.value(sec)?)?;
            count = world.dpsx_u32(rec)?;
            index = index.wrapping_add(1);
        }
        let sec = required(world, actor)?;
        let rec = record(world, world.heap.value(sec)?)?;
        let frames = world.dpsx_u32(rec + 8)?;
        let frame = world.heap.u32(sec + 4)?;
        if frame == frames.wrapping_sub(1) {
            let flags = world.actor(actor)?.obj.u32(0x9C)? & !0x4000;
            world.actor_mut(actor)?.obj.set_u32(0x9C, flags)?;
            break;
        }
        world.heap.set_u32(sec + 4, frame.wrapping_add(1))?;
        let sec = required(world, actor)?;
        let rec = record(world, world.heap.value(sec)?)?;
        if world.dpsx_u32(rec + 0x10)? != 0 {
            world.actor(actor)?.obj.value(0xCC)?;
            world.heap.u32(sec + 4)?;
            return crate::unsupported("overlay animation callback235F8 at3A624");
        }
    }
    Ok(())
}
