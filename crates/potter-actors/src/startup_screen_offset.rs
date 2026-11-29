//! Opcode `1B4` / `45F6C`, screen-center offsets in the actual engine globals.
use crate::effect_nodes::Store;
use crate::world::World;
use crate::{ActorError, Site, vm};

/// Pops fixed-point Y then X; keeps the raw Y write before the second operand load.
/// Both arithmetic shifts are signed. All completed SP/global stores remain visible on error.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let a = world.actor(actor)?;
    let old_sp = a.sp;
    let frame = a.frame;
    let object = world
        .guest
        .objects
        .get(a.object)
        .copied()
        .ok_or_else(|| ActorError::Range("screen offset actor address".into()))?;
    let heap = world.guest.heap_base;
    let stack = |sp: u32| heap.wrapping_add(frame.wrapping_add(sp.wrapping_mul(4)));
    let first = old_sp.wrapping_sub(1);
    world.actor_mut(actor)?.set_stack_pointer(first)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x45F78,
            address: object.wrapping_add(4),
            width: 4,
            value: stack(first),
        },
    );
    let y = world.guest_word(
        world
            .heap
            .value(frame.wrapping_add(first.wrapping_mul(4)))?,
    )?;
    let second = first.wrapping_sub(1);
    world.actor_mut(actor)?.set_stack_pointer(second)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x45F88,
            address: object.wrapping_add(4),
            width: 4,
            value: stack(second),
        },
    );
    world.engine.text_parameters.store(0x45F8C, 0x7D70C, 4, y)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x45F8C,
            address: 0x7D70C,
            width: 4,
            value: y,
        },
    );
    let x = world.guest_word(
        world
            .heap
            .value(frame.wrapping_add(second.wrapping_mul(4)))?,
    )?;
    for (pc, address, value) in [
        (
            0x45F9C,
            0x7D70C,
            ((y as i32 >> 12).wrapping_add(0x78)) as u32,
        ),
        (
            0x45FA8,
            0x7D708,
            ((x as i32 >> 12).wrapping_add(0x100)) as u32,
        ),
    ] {
        world.engine.text_parameters.store(pc, address, 4, value)?;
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
    }
    Ok(())
}
