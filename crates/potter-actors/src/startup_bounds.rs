//! Signed inclusive two-coordinate bounds test, opcode `15F` / native `44EEC`.
use crate::effect_nodes::Store;
use crate::value::Value;
use crate::{ActorError, Site, vm, world::World};

/// Pops `(x, y, min_x, min_y, max_x, max_y)` and writes a raw Boolean, preserving source SP stores.
/// A failed operand read leaves its preceding pop committed. Result SP is restored before the
/// final result store, which is the original return delay slot at `44F68`.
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
        .ok_or_else(|| ActorError::Range("bounds actor address".into()))?;
    let heap = world.guest.heap_base;
    let stack = |sp: u32| heap.wrapping_add(frame.wrapping_add(sp.wrapping_mul(4)));
    let mut operands = [0i32; 6];
    for ((value, amount), pc) in operands
        .iter_mut()
        .zip(1..=6u32)
        .zip([0x44EF8, 0x44F04, 0x44F10, 0x44F1C, 0x44F28, 0x44F34])
    {
        let sp = old_sp.wrapping_sub(amount);
        world.actor_mut(actor)?.set_stack_pointer(sp)?;
        observer.store(
            actor,
            site,
            Store {
                pc,
                address: object.wrapping_add(4),
                width: 4,
                value: stack(sp),
            },
        );
        *value =
            world.guest_word(world.heap.value(frame.wrapping_add(sp.wrapping_mul(4)))?)? as i32;
    }
    let [max_y, max_x, min_y, min_x, y, x] = operands;
    let result = u32::from(x >= min_x && x <= max_x && y >= min_y && y <= max_y);
    let final_sp = old_sp.wrapping_sub(5);
    world.actor_mut(actor)?.set_stack_pointer(final_sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x44F48,
            address: object.wrapping_add(4),
            width: 4,
            value: stack(final_sp),
        },
    );
    let offset = frame.wrapping_add(old_sp.wrapping_sub(6).wrapping_mul(4));
    world.heap.set_value(offset, Value::Int(result as i32))?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x44F68,
            address: heap.wrapping_add(offset),
            width: 4,
            value: result,
        },
    );
    Ok(())
}
