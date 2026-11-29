//! Startup-only self-modifying literal relocation from `fn_00043B88` (opcode `0xB1`).

use crate::effect_nodes::Store;
use crate::value::{Ptr, Value};
use crate::vm;
use crate::world::World;
use crate::{ActorError, Site};

/// Completed literal relocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Report {
    /// Original DPSX offset held in the literal operand.
    pub original_offset: u32,
    /// Relocated 32-bit guest word.
    pub absolute: u32,
    /// DPSX offset whose opcode word was replaced by `0x45`.
    pub opcode_offset: u32,
    /// DPSX offset whose operand word was relocated.
    pub operand_offset: u32,
    /// Object script position after the operand.
    pub next_pc: u32,
    /// Actor stack word index after the delay-slot increment.
    pub pushed_sp: u32,
}

fn object_pc(world: &World, actor: usize, source: u32) -> Result<u32, ActorError> {
    match world.actor(actor)?.obj.value(0)? {
        Value::Ptr(Ptr::Dpsx(offset)) => Ok(offset),
        other => Err(ActorError::Kind(format!(
            "startup literal object PC at {source:#010x} is {other:?}"
        ))),
    }
}

fn object_address(world: &World, actor: usize) -> Result<u32, ActorError> {
    let object = world.actor(actor)?.object;
    world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| {
            ActorError::Range(format!("startup literal guest address of object {object}"))
        })
}

fn patch_word(world: &mut World, offset: u32, value: u32) -> Result<(), ActorError> {
    let start =
        usize::try_from(offset).map_err(|_| ActorError::Range("startup literal offset".into()))?;
    let end = start
        .checked_add(4)
        .ok_or_else(|| ActorError::Range("startup literal range".into()))?;
    if offset & 3 != 0 || world.dpsx.get(start..end).is_none() {
        return Err(ActorError::Range(format!(
            "startup literal write outside aligned DPSX word at {offset:#x}"
        )));
    }
    world.dpsx_state.insert(offset, value);
    Ok(())
}

fn emit(observer: &mut dyn vm::Observer, actor: usize, site: Site, store: Store) {
    observer.store(actor, site, store);
}

/// Executes the five source stores of opcode `0xB1`, entered with object PC already advanced.
///
/// This entry point is for the full-startup lifecycle. The legacy continuation VM deliberately
/// keeps its non-patching `0xB1` behavior and does not call this operation.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<Report, ActorError> {
    let operand_pc = object_pc(world, actor, 0x0004_3B88)?;
    let opcode_offset = operand_pc.wrapping_sub(4);
    patch_word(world, opcode_offset, 0x45)?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc: 0x0004_3B90,
            address: world.guest.dpsx_base.wrapping_add(opcode_offset),
            width: 4,
            value: 0x45,
        },
    );

    let operand_offset = object_pc(world, actor, 0x0004_3B94)?;
    let original_offset = world.dpsx_u32(operand_offset)?;
    let absolute = original_offset.wrapping_add(world.guest.dpsx_base);
    patch_word(world, operand_offset, absolute)?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc: 0x0004_3BAC,
            address: world.guest.dpsx_base.wrapping_add(operand_offset),
            width: 4,
            value: absolute,
        },
    );

    let push_pc = object_pc(world, actor, 0x0004_3BB0)?;
    let old_sp = world.actor(actor)?.sp;
    let relocated = world.dpsx_u32(push_pc)?;
    let literal = Value::Ptr(Ptr::Dpsx(relocated.wrapping_sub(world.guest.dpsx_base)));
    let frame = world.actor(actor)?.frame;
    let stack_address = world
        .guest
        .heap_base
        .wrapping_add(frame.wrapping_add(old_sp.wrapping_mul(4)));
    world.set_local(actor, old_sp as i32, literal)?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc: 0x0004_3BC0,
            address: stack_address,
            width: 4,
            value: relocated,
        },
    );

    let next_pc = push_pc.wrapping_add(4);
    let object_address = object_address(world, actor)?;
    world
        .actor_mut(actor)?
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(next_pc)))?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc: 0x0004_3BC8,
            address: object_address,
            width: 4,
            value: world.guest.dpsx_base.wrapping_add(next_pc),
        },
    );

    let pushed_sp = old_sp.wrapping_add(1);
    world.actor_mut(actor)?.set_stack_pointer(pushed_sp)?;
    let pushed_stack_address = world
        .guest
        .heap_base
        .wrapping_add(frame.wrapping_add(pushed_sp.wrapping_mul(4)));
    emit(
        observer,
        actor,
        site,
        Store {
            pc: 0x0004_3BD0,
            address: object_address.wrapping_add(4),
            width: 4,
            value: pushed_stack_address,
        },
    );

    Ok(Report {
        original_offset,
        absolute,
        opcode_offset,
        operand_offset,
        next_pc,
        pushed_sp,
    })
}
