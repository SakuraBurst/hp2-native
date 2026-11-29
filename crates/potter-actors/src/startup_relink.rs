//! Original before/after/head/tail relink operations over the actual World list at `7DCB8`.

use crate::effect_nodes::Store;
use crate::value::{Ptr, Value};
use crate::vm;
use crate::world::{ObjectEntry, World};
use crate::{ActorError, Site};

const LIST_HEAD: u32 = 0x0007_DCB8;

/// Completed relink or rewind result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// Final source head, when the list is nonempty.
    pub head: Option<usize>,
    /// Order reconstructed from actual next links after the source stores.
    pub object_order: Vec<usize>,
    /// New DPSX position after a null-target rewind.
    pub rewind_pc: Option<u32>,
    /// Whether the original yield flag `obj+0x9C bit 1` was set.
    pub yielded: bool,
}

fn range(what: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("startup relink: {what}"))
}

fn read_object(
    world: &mut World,
    object: usize,
    offset: u32,
    pc: u32,
) -> Result<Value, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.value(offset),
        Some(ObjectEntry::Static(block)) => block.value(offset),
        _ => Err(range(format!("read object {object} at {pc:#010x}"))),
    }
}

fn read_link(
    world: &mut World,
    object: usize,
    offset: u32,
    pc: u32,
) -> Result<Option<usize>, ActorError> {
    match read_object(world, object, offset, pc)? {
        Value::Int(0) => Ok(None),
        Value::Ptr(Ptr::Object(next)) => Ok(Some(next)),
        other => Err(range(format!("object link at {pc:#010x} is {other:?}"))),
    }
}

fn guest_address(world: &World, object: usize, pc: u32) -> Result<u32, ActorError> {
    world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| range(format!("guest address of {object} at {pc:#010x}")))
}

fn write_link(
    world: &mut World,
    site: Site,
    object: usize,
    offset: u32,
    next: Option<usize>,
    pc: u32,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let address = guest_address(world, object, pc)?.wrapping_add(offset);
    let guest_value = match next {
        Some(next) => guest_address(world, next, pc)?,
        None => 0,
    };
    let value = next.map_or(Value::ZERO, |next| Value::Ptr(Ptr::Object(next)));
    match world.objects.get_mut(object) {
        Some(ObjectEntry::Ported(actor)) => {
            let actor = *actor;
            world.actor_mut(actor)?.obj.set_value(offset, value)?;
        }
        Some(ObjectEntry::Static(block)) => block.set_value(offset, value)?,
        _ => return Err(range(format!("write object {object} at {pc:#010x}"))),
    }
    observer.store(
        site.actor,
        site,
        Store {
            pc,
            address,
            width: 4,
            value: guest_value,
        },
    );
    Ok(())
}

fn write_head(
    world: &mut World,
    site: Site,
    head: Option<usize>,
    pc: u32,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let guest_value = match head {
        Some(head) => guest_address(world, head, pc)?,
        None => 0,
    };
    match head {
        Some(head) => {
            world.object_order.retain(|object| *object != head);
            world.object_order.insert(0, head);
        }
        None => world.object_order.clear(),
    }
    observer.store(
        site.actor,
        site,
        Store {
            pc,
            address: LIST_HEAD,
            width: 4,
            value: guest_value,
        },
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn rewind(
    world: &mut World,
    actor: usize,
    site: Site,
    read_pc: u32,
    script_store_pc: u32,
    flags_store_pc: u32,
    observer: &mut dyn vm::Observer,
) -> Result<Report, ActorError> {
    let object = world.actor(actor)?.object;

    let original_pc = read_object(world, object, 0, read_pc)?;
    let flags = match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.u32(0x9C)?,
        Some(ObjectEntry::Static(block)) => block.u32(0x9C)?,
        _ => return Err(range(format!("rewind flags read at {read_pc:#010x}"))),
    } | 2;
    let (pc, guest_pc) = match original_pc {
        Value::Ptr(Ptr::Dpsx(pc)) => {
            let pc = pc.wrapping_sub(4);
            (
                Value::Ptr(Ptr::Dpsx(pc)),
                world.guest.dpsx_base.wrapping_add(pc),
            )
        }
        Value::Int(pc) => {
            let pc = pc.wrapping_sub(4);
            (Value::Int(pc), pc as u32)
        }
        other => {
            return Err(range(format!(
                "script position at {read_pc:#010x} is {other:?}"
            )));
        }
    };
    let flags_address = guest_address(world, object, read_pc)?;
    let script_address = flags_address;
    let pc = pc_value_for_write(original_pc, pc)?;
    match world.objects.get_mut(object) {
        Some(ObjectEntry::Ported(actor)) => {
            let actor = *actor;
            world.actor_mut(actor)?.obj.set_value(0, pc)?;
        }
        Some(ObjectEntry::Static(block)) => block.set_value(0, pc)?,
        _ => return Err(range("rewind script store")),
    }
    observer.store(
        site.actor,
        site,
        Store {
            pc: script_store_pc,
            address: script_address,
            width: 4,
            value: guest_pc,
        },
    );
    match world.objects.get_mut(object) {
        Some(ObjectEntry::Ported(actor)) => {
            let actor = *actor;
            world.actor_mut(actor)?.obj.set_u32(0x9C, flags)?;
        }
        Some(ObjectEntry::Static(block)) => block.set_u32(0x9C, flags)?,
        _ => return Err(range("rewind flags store")),
    }
    observer.store(
        site.actor,
        site,
        Store {
            pc: flags_store_pc,
            address: flags_address.wrapping_add(0x9C),
            width: 4,
            value: flags,
        },
    );
    let rewind_pc = match pc {
        Value::Ptr(Ptr::Dpsx(offset)) => offset,
        Value::Int(raw) => raw as u32,
        _ => return Err(range("rewind result type")),
    };
    Ok(Report {
        head: world.first_object(),
        object_order: world.object_order.clone(),
        rewind_pc: Some(rewind_pc),
        yielded: true,
    })
}

fn pc_value_for_write(original: Value, updated: Value) -> Result<Value, ActorError> {
    match (original, updated) {
        (Value::Ptr(Ptr::Dpsx(_)), Value::Ptr(Ptr::Dpsx(_))) => Ok(updated),
        (Value::Int(_), Value::Int(_)) => Ok(updated),
        (original, updated) => Err(range(format!(
            "script position type changed from {original:?} to {updated:?}"
        ))),
    }
}

fn reconstruct_order(
    world: &mut World,
    head: Option<usize>,
    pc: u32,
) -> Result<Vec<usize>, ActorError> {
    let mut order = Vec::new();
    let mut current = head;
    while let Some(object) = current {
        if order.contains(&object) {
            return Err(range(format!(
                "cycle in final object list at {object} after {pc:#010x}"
            )));
        }
        order.push(object);
        current = read_link(world, object, 0x0C, pc)?;
    }
    Ok(order)
}

/// Executes `fn_00043844` before a nullable target, preserving original read/store order.
pub fn before(
    world: &mut World,
    actor: usize,
    target: Option<usize>,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<Report, ActorError> {
    let object = world.actor(actor)?.object;

    if target.is_none() {
        return rewind(
            world,
            actor,
            site,
            0x0004_38B4,
            0x0004_38C4,
            0x0004_38CC,
            observer,
        );
    }
    let target = target.unwrap_or_default();

    let previous = read_link(world, object, 0x10, 0x0004_384C)?;
    let next = read_link(world, object, 0x0C, 0x0004_3850)?;
    let mut head = world.first_object();
    if let Some(previous) = previous {
        write_link(world, site, previous, 0x0C, next, 0x0004_3860, observer)?;
    } else {
        head = next;
        write_head(world, site, next, 0x0004_3868, observer)?;
    }
    if next.is_some() {
        let previous = read_link(world, object, 0x10, 0x0004_3874)?;
        write_link(
            world,
            site,
            next.unwrap_or_default(),
            0x10,
            previous,
            0x0004_387C,
            observer,
        )?;
    }

    let target_previous = read_link(world, target, 0x10, 0x0004_3880)?;
    if let Some(target_previous) = target_previous {
        write_link(
            world,
            site,
            target_previous,
            0x0C,
            Some(object),
            0x0004_3894,
            observer,
        )?;
    } else {
        head = Some(object);
        write_head(world, site, Some(object), 0x0004_389C, observer)?;
    }
    let target_previous = read_link(world, target, 0x10, 0x0004_38A0)?;
    write_link(
        world,
        site,
        object,
        0x0C,
        Some(target),
        0x0004_38A4,
        observer,
    )?;
    write_link(
        world,
        site,
        object,
        0x10,
        target_previous,
        0x0004_38A8,
        observer,
    )?;
    write_link(
        world,
        site,
        target,
        0x10,
        Some(object),
        0x0004_38B0,
        observer,
    )?;

    let object_order = reconstruct_order(world, head, 0x0004_38B0)?;
    world.object_order = object_order.clone();
    Ok(Report {
        head,
        object_order,
        rewind_pc: None,
        yielded: false,
    })
}

/// Executes `fn_000437D0` after a nullable target, preserving original read/store order.
pub fn after(
    world: &mut World,
    actor: usize,
    target: Option<usize>,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<Report, ActorError> {
    let object = world.actor(actor)?.object;

    if target.is_none() {
        return rewind(
            world,
            actor,
            site,
            0x0004_3828,
            0x0004_3838,
            0x0004_3840,
            observer,
        );
    }
    let target = target.unwrap_or_default();

    let previous = read_link(world, object, 0x10, 0x0004_37D8)?;
    let next = read_link(world, object, 0x0C, 0x0004_37DC)?;
    let mut head = world.first_object();
    if let Some(previous) = previous {
        write_link(world, site, previous, 0x0C, next, 0x0004_37EC, observer)?;
    } else {
        head = next;
        write_head(world, site, next, 0x0004_37F4, observer)?;
    }
    if next.is_some() {
        let previous = read_link(world, object, 0x10, 0x0004_3800)?;
        write_link(
            world,
            site,
            next.unwrap_or_default(),
            0x10,
            previous,
            0x0004_3808,
            observer,
        )?;
    }

    let target_next = read_link(world, target, 0x0C, 0x0004_380C)?;
    write_link(
        world,
        site,
        object,
        0x0C,
        target_next,
        0x0004_3814,
        observer,
    )?;
    if let Some(target_next) = target_next {
        write_link(
            world,
            site,
            target_next,
            0x10,
            Some(object),
            0x0004_3818,
            observer,
        )?;
    } else {
        // 43818 is unconditional: with a null successor the original SW defines the
        // physical RAM word at 0x10. Preserve that exact scalar write, without a fake
        // object or a prior value for any low-memory byte.
        let value = guest_address(world, object, 0x43818)?;
        world.engine.words.write(0x43818, 0x10, 4, value)?;
        observer.store(
            actor,
            site,
            Store {
                pc: 0x43818,
                address: 0x10,
                width: 4,
                value,
            },
        );
    }
    write_link(
        world,
        site,
        object,
        0x10,
        Some(target),
        0x0004_381C,
        observer,
    )?;
    write_link(
        world,
        site,
        target,
        0x0C,
        Some(object),
        0x0004_3824,
        observer,
    )?;

    let object_order = reconstruct_order(world, head, 0x0004_3824)?;
    world.object_order = object_order.clone();
    Ok(Report {
        head,
        object_order,
        rewind_pc: None,
        yielded: false,
    })
}

/// Executes `fn_00045230`, moving the current object to the actual World head.
pub fn to_head(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<Report, ActorError> {
    let object = world.actor(actor)?.object;

    let previous = read_link(world, object, 0x10, 0x0004_5230)?;
    let next = read_link(world, object, 0x0C, 0x0004_5234)?;
    let Some(previous) = previous else {
        let head = world.first_object();
        let object_order = reconstruct_order(world, head, 0x0004_5270)?;
        return Ok(Report {
            head,
            object_order,
            rewind_pc: None,
            yielded: false,
        });
    };

    write_link(world, site, previous, 0x0C, next, 0x0004_5244, observer)?;
    if next.is_some() {
        let previous = read_link(world, object, 0x10, 0x0004_5248)?;
        write_link(
            world,
            site,
            next.unwrap_or_default(),
            0x10,
            previous,
            0x0004_5250,
            observer,
        )?;
    }

    let old_head = world.first_object();
    write_link(world, site, object, 0x10, None, 0x0004_525C, observer)?;
    write_head(world, site, Some(object), 0x0004_5264, observer)?;
    write_link(world, site, object, 0x0C, old_head, 0x0004_5268, observer)?;
    let old_head = old_head
        .ok_or_else(|| range("unrepresented null-relative previous-link store at 0x0004526C"))?;
    write_link(
        world,
        site,
        old_head,
        0x10,
        Some(object),
        0x0004_526C,
        observer,
    )?;

    let object_order = reconstruct_order(world, Some(object), 0x0004_526C)?;
    world.object_order = object_order.clone();
    Ok(Report {
        head: Some(object),
        object_order,
        rewind_pc: None,
        yielded: false,
    })
}

/// Executes `1E7/45278`: moves the current primary to its actual next-chain tail.
/// The scheduler's saved-next is not written by this function. Earlier link stores survive errors.
pub fn to_tail(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<Report, ActorError> {
    let object = world.actor(actor)?.object;

    let mut head = world.first_object();
    if read_link(world, object, 0x0C, 0x45278)?.is_some() {
        let mut tail = object;
        let mut visited = Vec::new();
        loop {
            visited.push(tail);
            tail = read_link(world, tail, 0x0C, 0x45288)?
                .ok_or_else(|| range("tail changed to null at45288"))?;

            if visited.contains(&tail) {
                return Err(range("cycle while finding tail at45290"));
            }
            if read_link(world, tail, 0x0C, 0x45290)?.is_none() {
                break;
            }
        }
        let next = read_link(world, object, 0x0C, 0x452A0)?
            .ok_or_else(|| range("next disappeared at452A0"))?;
        let previous = read_link(world, object, 0x10, 0x452A4)?;
        write_link(world, site, next, 0x10, previous, 0x452AC, observer)?;
        if let Some(previous) = read_link(world, object, 0x10, 0x452B0)? {
            let next = read_link(world, object, 0x0C, 0x452C0)?;
            write_link(world, site, previous, 0x0C, next, 0x452C8, observer)?;
        } else {
            head = read_link(world, object, 0x0C, 0x452CC)?;
            write_head(world, site, head, 0x452D4, observer)?;
        }
        write_link(world, site, tail, 0x0C, Some(object), 0x452D8, observer)?;
        write_link(world, site, object, 0x10, Some(tail), 0x452DC, observer)?;
        write_link(world, site, object, 0x0C, None, 0x452E0, observer)?;
    }
    let object_order = reconstruct_order(world, head, 0x452E4)?;
    world.object_order = object_order.clone();
    Ok(Report {
        head,
        object_order,
        rewind_pc: None,
        yielded: false,
    })
}
