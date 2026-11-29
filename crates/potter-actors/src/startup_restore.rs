//! Startup-only creation-descriptor restore from `fn_0003D870` (opcode `0xF6`).

use crate::actor::Block;
use crate::effect_nodes::Store;
use crate::value::{Ptr, Value};
use crate::vm;
use crate::world::{ObjectEntry, World};
use crate::{ActorError, Site};

/// The seven words stored by one completed descriptor restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Report {
    /// Signed halfwords from descriptor `+0x08/+0x0A/+0x0C`, shifted left by 12.
    pub position: [u32; 3],
    /// Words pre-read from descriptor `+0x10/+0x14/+0x18/+0x1C`.
    pub descriptor_words: [u32; 4],
}

fn object_block(world: &World, object: usize, pc: u32) -> Result<&Block, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => Ok(&world.actor(*actor)?.obj),
        Some(ObjectEntry::Static(block)) => Ok(block),
        _ => Err(ActorError::Range(format!(
            "startup restore descriptor object {object} at {pc:#010x}"
        ))),
    }
}

fn field_offset(base: u16, relative: u32, pc: u32) -> Result<u16, ActorError> {
    let relative = u16::try_from(relative)
        .map_err(|_| ActorError::Range(format!("startup restore field offset at {pc:#010x}")))?;
    base.checked_add(relative)
        .ok_or_else(|| ActorError::Range(format!("startup restore field overflow at {pc:#010x}")))
}

fn read_word(world: &World, descriptor: Ptr, offset: u32, pc: u32) -> Result<Value, ActorError> {
    match descriptor {
        Ptr::Dpsx(base) => world.load(Ptr::Dpsx(base.wrapping_add(offset))),
        Ptr::Heap(base) => world.load(Ptr::Heap(base.wrapping_add(offset))),
        Ptr::Field {
            actor,
            offset: base,
        } => world.load(Ptr::Field {
            actor,
            offset: field_offset(base, offset, pc)?,
        }),
        Ptr::Object(object) => object_block(world, object, pc)?.value(offset),
        other => Err(ActorError::Unsupported {
            what: format!("startup restore descriptor {other:?} at {pc:#010x}"),
            site: None,
        }),
    }
}

fn block_half(world: &World, block: &Block, offset: u32) -> Result<i16, ActorError> {
    match block.i16(offset) {
        Ok(value) => Ok(value),
        Err(ActorError::Kind(_)) => {
            let value = block.value(offset & !3)?;
            let word = world.guest_word(value)?;
            Ok((word >> ((offset & 2) * 8)) as u16 as i16)
        }
        Err(error) => Err(error),
    }
}

fn read_half(world: &World, descriptor: Ptr, offset: u32, pc: u32) -> Result<i16, ActorError> {
    match descriptor {
        Ptr::Heap(base) => block_half(world, &world.heap, base.wrapping_add(offset)),
        Ptr::Field {
            actor,
            offset: base,
        } => {
            let offset = u32::from(field_offset(base, offset, pc)?);
            block_half(world, &world.actor(actor)?.obj, offset)
        }
        Ptr::Object(object) => block_half(world, object_block(world, object, pc)?, offset),
        Ptr::Dpsx(base) => {
            let effective = base.wrapping_add(offset);
            if effective & 1 != 0 {
                return Err(ActorError::Range(format!(
                    "startup restore unaligned DPSX halfword at {effective:#x}"
                )));
            }
            let aligned = effective & !3;
            if world.dpsx_state.contains_key(&aligned) || !world.relocations.contains_key(&aligned)
            {
                return world.dpsx_i16(effective);
            }
            let value = world.load(Ptr::Dpsx(aligned))?;
            let word = world.guest_word(value)?;
            Ok((word >> ((effective & 2) * 8)) as u16 as i16)
        }
        other => Err(ActorError::Unsupported {
            what: format!("startup restore descriptor {other:?} at {pc:#010x}"),
            site: None,
        }),
    }
}

fn descriptor(world: &World, actor: usize, pc: u32) -> Result<Ptr, ActorError> {
    world.as_ptr(
        world.actor(actor)?.obj.value(0x1C)?,
        &format!("startup restore descriptor at {pc:#010x}"),
    )
}

fn shifted(value: i16) -> u32 {
    (i32::from(value)).wrapping_shl(12) as u32
}

fn store_object(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u32,
    value: Value,
) -> Result<(), ActorError> {
    let object = world.actor(actor)?.object;
    let address = world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| {
            ActorError::Range(format!(
                "startup restore object compatibility address at {pc:#010x}"
            ))
        })?
        .wrapping_add(offset);
    let bits = world.guest_word(value)?;
    world.actor_mut(actor)?.obj.set_value(offset, value)?;
    observer.store(
        actor,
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

fn store_word(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u32,
    value: u32,
) -> Result<(), ActorError> {
    store_object(
        world,
        actor,
        site,
        observer,
        pc,
        offset,
        Value::Int(value as i32),
    )
}

/// Executes opcode `0xF6`, dispatched through table entry `0x00070340`.
///
/// The object PC and stack pointer are not operands of this helper. The descriptor pointer is
/// re-read before the first store, and all four final source words are read before their stores.
/// Earlier stores remain committed when a later typed read or store fails.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<Report, ActorError> {
    let first_descriptor = descriptor(world, actor, 0x0003_D870)?;
    let x = read_half(world, first_descriptor, 0x08, 0x0003_D878)?;
    let saved_descriptor = descriptor(world, actor, 0x0003_D87C)?;
    let x = shifted(x);
    store_word(world, actor, site, observer, 0x0003_D884, 0x24, x)?;

    let y = read_half(world, saved_descriptor, 0x0A, 0x0003_D888)?;
    let y = shifted(y);
    store_word(world, actor, site, observer, 0x0003_D894, 0x28, y)?;

    let z = read_half(world, saved_descriptor, 0x0C, 0x0003_D898)?;
    let z = shifted(z);
    store_word(world, actor, site, observer, 0x0003_D8A4, 0x2C, z)?;

    let first = read_word(world, saved_descriptor, 0x10, 0x0003_D8A8)?;
    let second = read_word(world, saved_descriptor, 0x14, 0x0003_D8AC)?;
    let third = read_word(world, saved_descriptor, 0x18, 0x0003_D8B0)?;
    let fourth = read_word(world, saved_descriptor, 0x1C, 0x0003_D8B4)?;
    let values = [first, second, third, fourth];
    let descriptor_words = [
        world.guest_word(first)?,
        world.guest_word(second)?,
        world.guest_word(third)?,
        world.guest_word(fourth)?,
    ];
    for (index, value) in values.into_iter().enumerate() {
        let index = u32::try_from(index)
            .map_err(|_| ActorError::Range("startup restore store index".into()))?;
        store_object(
            world,
            actor,
            site,
            observer,
            0x0003_D8B8u32.wrapping_add(index.wrapping_mul(4)),
            0x34u32.wrapping_add(index.wrapping_mul(4)),
            value,
        )?;
    }

    Ok(Report {
        position: [x, y, z],
        descriptor_words,
    })
}
