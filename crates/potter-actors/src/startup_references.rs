//! The original primary-list reference walk `fn_00039D44` used during removal.

use crate::ActorError;
use crate::effect_nodes::Store;
use crate::value::{Ptr, Value};
use crate::world::{ObjectEntry, World};

fn read(world: &World, object: usize, offset: u32) -> Result<Value, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.value(offset),
        Some(ObjectEntry::Static(block)) => block.value(offset),
        _ => Err(ActorError::Range(format!("reference walk object {object}"))),
    }
}

fn clear_field(world: &mut World, object: usize, offset: u32) -> Result<(), ActorError> {
    match world.objects.get_mut(object) {
        Some(ObjectEntry::Ported(actor)) => {
            let actor = *actor;
            world.actor_mut(actor)?.obj.set_value(offset, Value::ZERO)
        }
        Some(ObjectEntry::Static(block)) => block.set_value(offset, Value::ZERO),
        _ => Err(ActorError::Range(format!(
            "reference clear object {object}"
        ))),
    }
}

/// Clears matching `+DC`, `+D8`, `+E0` references in the actual primary chain.
///
/// The global comparison at `39DB0` uses the exhausted iterator (null), not the removed object.
/// It therefore emits the original redundant null store only when `object_7dcb0` is already null.
/// Earlier completed stores remain visible if a subsequent read fails.
pub fn clear(
    world: &mut World,
    removed: usize,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    let target = world.guest_word(Value::Ptr(Ptr::Object(removed)))?;
    let mut next = world.first_object();
    let mut visited = Vec::new();
    while let Some(object) = next {
        if visited.contains(&object) {
            return Err(ActorError::Range("cycle in removal reference walk".into()));
        }
        visited.push(object);
        for (offset, pc) in [(0xDC, 0x39D68), (0xD8, 0x39D7C), (0xE0, 0x39D90)] {
            if world.guest_word(read(world, object, offset)?)? == target {
                let address = world
                    .guest_word(Value::Ptr(Ptr::Object(object)))?
                    .wrapping_add(offset);
                clear_field(world, object, offset)?;
                observe(Store {
                    pc,
                    address,
                    width: 4,
                    value: 0,
                });
            }
        }
        next = match read(world, object, 0x0C)? {
            Value::Int(0) => None,
            value => match world.as_ptr(value, "removal reference successor")? {
                Ptr::Object(next) => Some(next),
                pointer => {
                    return Err(ActorError::Kind(format!("reference successor {pointer:?}")));
                }
            },
        };
    }
    if world.engine.object_7dcb0.is_none() {
        world.engine.object_7dcb0 = None;
        observe(Store {
            pc: 0x39DBC,
            address: 0x7DCB0,
            width: 4,
            value: 0,
        });
    }
    Ok(())
}
