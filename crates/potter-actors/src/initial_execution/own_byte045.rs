//! Own progress-byte handlers 1B7/3D2C8 and 1B8/3D200, sharing the nullable ID allocator.
use super::*;
fn allocate(
    world: &mut World,
    level: &mut LevelState,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    id_store_pc: u32,
) -> Result<(u16, Option<crate::progress_history::HistoryBinding>), ActorError> {
    world.check_history_owner(Some(level))?;
    let binding = world.actual_history_binding(actor)?;
    let mut id = world.actor(actor)?.obj.u16(0x152)?;
    if id == 0 {
        id = if let Some(binding) = binding {
            world
                .progress_history
                .as_mut()
                .ok_or_else(|| ActorError::Range("own-byte history missing".into()))?
                .allocate_actual_byte(
                    binding,
                    crate::progress_history::ActualSite {
                        script_pc: site.pc,
                        script_word: site.word,
                        native_pc: 0x16C50,
                    },
                    level,
                )
                .map_err(|e| ActorError::Range(e.to_string()))?
        } else {
            level.allocate_owned_byte_id().0
        };
        observer.store(
            actor,
            site,
            Store {
                pc: 0x16C5C,
                address: 0x7CCB4,
                width: 2,
                value: u32::from(level.next_owned_byte_id()),
            },
        );
        world.actor_mut(actor)?.obj.set_u16(0x152, id)?;
        observer.store(
            actor,
            site,
            Store {
                pc: id_store_pc,
                address: world.guest_address(Ptr::Field {
                    actor,
                    offset: 0x152,
                })?,
                width: 2,
                value: u32::from(id),
            },
        );
    }
    Ok((id, binding))
}

pub(super) fn execute(
    world: &mut World,
    level: &mut LevelState,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(u16, i32), ActorError> {
    let (id, binding) = allocate(world, level, actor, site, observer, 0x3D2F0)?;
    let value = if let Some(binding) = binding {
        world
            .progress_history
            .as_mut()
            .ok_or_else(|| ActorError::Range("own-byte history missing".into()))?
            .read_actual_byte(
                crate::progress_history::ByteRead {
                    binding,
                    script_pc: site.pc,
                    script_word: site.word,
                    index: i32::from(id),
                },
                level,
            )
            .map_err(|e| ActorError::Range(e.to_string()))?
    } else {
        level
            .read_interaction_fixed(i32::from(id) << 12)
            .map_err(|e| ActorError::Range(e.to_string()))?
    };
    let sp = world.actor(actor)?.sp;
    let pointer = world.local_ptr(actor, sp as i32)?;
    let address = world.guest_address(pointer)?;
    world.store(pointer, Value::Int(value))?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x3D308,
            address,
            width: 4,
            value: value as u32,
        },
    );
    world
        .actor_mut(actor)?
        .set_stack_pointer(sp.wrapping_add(1))?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x3D310,
            address: world.guest_address(Ptr::Field { actor, offset: 4 })?,
            width: 4,
            value: world.guest_address(world.local_ptr(actor, sp.wrapping_add(1) as i32)?)?,
        },
    );
    Ok((id, value))
}

pub(super) fn write(
    world: &mut World,
    level: &mut LevelState,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(u16, u8), ActorError> {
    // 3D214..3D220 updates SP before loading the argument or allocating an ID.
    let sp = world.actor(actor)?.sp.wrapping_sub(1);
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x3D220,
            address: world.guest_address(Ptr::Field { actor, offset: 4 })?,
            width: 4,
            value: world.guest_address(world.local_ptr(actor, sp as i32)?)?,
        },
    );
    let value = (world.local(actor, sp as i32)?.int("own-byte value")? >> 12) as u8;
    let (id, binding) = allocate(world, level, actor, site, observer, 0x3D23C)?;
    if let Some(binding) = binding {
        world
            .progress_history
            .as_mut()
            .ok_or_else(|| ActorError::Range("own-byte history missing".into()))?
            .write_actual_byte(
                crate::progress_history::ByteWrite {
                    binding,
                    script_pc: site.pc,
                    script_word: site.word,
                    index: i32::from(id),
                    value,
                    writer_condition: true,
                },
                level,
            )
            .map_err(|e| ActorError::Range(e.to_string()))?;
    } else {
        level
            .write_interaction_fixed(i32::from(id) << 12, i32::from(value) << 12)
            .map_err(|e| ActorError::Range(e.to_string()))?;
    }
    observer.store(
        actor,
        site,
        Store {
            pc: 0x16C90,
            address: 0x844DD + u32::from(id),
            width: 1,
            value: u32::from(value),
        },
    );
    Ok((id, value))
}
