//! Signed record-cursor stepping, opcode160 / source3F9B4..3FA4C.
use crate::{
    ActorError, Site,
    effect_nodes::Store,
    value::{Ptr, Value},
    vm,
    world::World,
};
fn field_store(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    value: Value,
) -> Result<(), ActorError> {
    let address = world.guest_address(Ptr::Field {
        actor,
        offset: 0x1C,
    })?;
    let bits = world.guest_word(value)?;
    world.actor_mut(actor)?.obj.set_value(0x1C, value)?;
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
/// Pop signed20.12 count, walk next for positive and previous for negative counts.
/// A null link is stored before the corresponding first/last fallback is read.
/// Failed reads preserve the SP pop and every completed cursor store.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let ac = world.actor(actor)?;
    let sp = ac.sp.wrapping_sub(1);
    let frame = ac.frame;
    let address = world.guest_address(Ptr::Field { actor, offset: 4 })?;
    let stack_address = world
        .guest
        .heap_base
        .wrapping_add(frame.wrapping_add(sp.wrapping_mul(4)));
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x3F9C0,
            address,
            width: 4,
            value: stack_address,
        },
    );
    let count =
        world.guest_word(world.heap.value(frame.wrapping_add(sp.wrapping_mul(4)))?)? as i32 >> 12;
    let (link, fallback, store, wrap) = if count > 0 {
        (0, 0x14, 0x3F9EC, 0x3F9F8)
    } else {
        (4, 0x18, 0x3FA2C, 0x3FA38)
    };
    for _ in 0..count.unsigned_abs() {
        let cursor = world.as_ptr(world.actor(actor)?.obj.value(0x1C)?, "path step cursor")?;
        let p = match cursor {
            Ptr::Dpsx(o) => Ptr::Dpsx(o.wrapping_add(link)),
            Ptr::Heap(o) => Ptr::Heap(o.wrapping_add(link)),
            Ptr::Field { actor, offset } => Ptr::Field {
                actor,
                offset: offset.wrapping_add(link as u16),
            },
            p => return Err(ActorError::Kind(format!("path step record {p:?}"))),
        };
        let next = world.load(p)?;
        field_store(world, actor, site, observer, store, next)?;
        if next.is_zero() {
            let first = world.actor(actor)?.obj.value(fallback)?;
            field_store(world, actor, site, observer, wrap, first)?;
        }
    }
    Ok(())
}
