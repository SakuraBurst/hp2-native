//! Source-ordered self RGB background operations11D/40F7C and11E/40FD4.
use crate::{ActorError, Site, effect_nodes::Store, value::Ptr, vm::Observer, world::World};
/// Three unsigned fixed-point operands. The blue and green bytes commit before later pops;
/// the enabled flag commits after reading red, before its byte store in the return delay slot.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn Observer,
) -> Result<(), ActorError> {
    let object = world.guest_address(Ptr::Object(world.actor(actor)?.object))?;
    for (pop_pc, color_pc, offset) in [
        (0x40F88, 0x40F98, 0x15A),
        (0x40FA0, 0x40FB0, 0x159),
        (0x40FB8, 0x40FD0, 0x158),
    ] {
        let a = world.actor(actor)?;
        let sp = a.sp.wrapping_sub(1);
        let frame = a.frame;
        world.actor_mut(actor)?.set_stack_pointer(sp)?;
        observer.store(
            actor,
            site,
            Store {
                pc: pop_pc,
                address: object.wrapping_add(4),
                width: 4,
                value: world
                    .guest
                    .heap_base
                    .wrapping_add(frame.wrapping_add(sp.wrapping_mul(4))),
            },
        );
        let value =
            world.guest_word(world.heap.value(frame.wrapping_add(sp.wrapping_mul(4)))?)? >> 12;
        if offset == 0x158 {
            world.actor_mut(actor)?.obj.set_u8(0x15B, 1)?;
            observer.store(
                actor,
                site,
                Store {
                    pc: 0x40FC4,
                    address: object.wrapping_add(0x15B),
                    width: 1,
                    value: 1,
                },
            );
        }
        world.actor_mut(actor)?.obj.set_u8(offset, value as u8)?;
        observer.store(
            actor,
            site,
            Store {
                pc: color_pc,
                address: object.wrapping_add(offset),
                width: 1,
                value: value & 255,
            },
        );
    }
    Ok(())
}
