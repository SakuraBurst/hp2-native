//! Moving-platform carry, original second physics loop `3B160..3B400`.
//! Parameter storage must be the actor's actual inline block. Target indices resolve through
//! this World's source primary-table base; guest coordinates are never treated as host indices.
use crate::{
    ActorError,
    effect_nodes::Store,
    value::{Ptr, Value},
    world::{ObjectEntry, World},
};

fn read(world: &World, object: usize, offset: u32) -> Result<u32, ActorError> {
    crate::props::object_word(world, object, offset)?
        .int("platform word")
        .map(|v| v as u32)
}
fn write(
    world: &mut World,
    object: usize,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut impl FnMut(Store),
) -> Result<(), ActorError> {
    let address = world
        .guest_address(Ptr::Object(object))?
        .wrapping_add(offset);
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(a)) => {
            let a = *a;
            world.actor_mut(a)?.obj.set_u32(offset, value)?;
        }
        Some(ObjectEntry::Static(_)) => {
            let Some(ObjectEntry::Static(block)) = world.objects.get_mut(object) else {
                return Err(ActorError::Range("platform static owner".into()));
            };
            block.set_u32(offset, value)?;
        }
        _ => return Err(ActorError::Range("platform target is removed".into())),
    }
    observe(Store {
        pc,
        address,
        width: 4,
        value,
    });
    Ok(())
}
fn angle(raw: u32) -> i32 {
    (raw.wrapping_shl(4) as i32) >> 16
}

/// Executes the reached standing-contact branch. Each source store commits before a later read
/// or trigonometric failure. Inspection/rendering must not invoke this simulation operation.
pub fn execute(
    world: &mut World,
    actor: usize,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    let rider = world.actor(actor)?.object;
    if world.actor(actor)?.obj.value(0xE4)?
        != Value::Ptr(Ptr::Field {
            actor,
            offset: 0xE8,
        })
    {
        return Err(ActorError::Range(
            "platform requires actual inline parameter block".into(),
        ));
    }
    let index = u32::from(world.actor(actor)?.obj.u16(0xF0)?);
    let base = world.engine.word(0x7E0AC)?;
    let Ptr::Object(platform) = world.resolve(base.wrapping_add(index.wrapping_mul(0x16C)))? else {
        return Err(ActorError::Range("platform primary object pointer".into()));
    };
    let flags = read(world, platform, 0xA0)? | 0x0100_0000;
    write(world, platform, 0x3B19C, 0xA0, flags, &mut observe)?;
    if read(world, rider, 0x9C)? & 0x800 != 0 {
        write(
            world,
            platform,
            0x3B1B8,
            0xA0,
            flags | 0x0200_0000,
            &mut observe,
        )?;
    }
    if read(world, rider, 0xA0)? & 2 == 0 {
        return Ok(());
    }
    let flags = read(world, platform, 0x9C)? | 0x0040_0000;
    write(world, platform, 0x3B1DC, 0x9C, flags, &mut observe)?;
    if read(world, rider, 0x9C)? & 0x800 != 0 {
        write(
            world,
            platform,
            0x3B1F8,
            0x9C,
            flags | 0x0080_0000,
            &mut observe,
        )?;
    }
    if read(world, rider, 0x9C)? & 0x40000 != 0 {
        let flags = read(world, platform, 0xA0)? | 0x40;
        write(world, platform, 0x3B21C, 0xA0, flags, &mut observe)?;
    }
    if read(world, rider, 0xA0)? & 2 == 0 {
        return Ok(());
    }
    for (current, previous, pc) in [
        (0x34, 0x54, 0x3B248),
        (0x38, 0x58, 0x3B260),
        (0x3C, 0x5C, 0x3B278),
    ] {
        let now = read(world, platform, current)?;
        let old = read(world, platform, previous)?;
        let rider_position = read(world, rider, current)?;
        write(
            world,
            rider,
            pc,
            current,
            rider_position.wrapping_add(now.wrapping_sub(old)),
            &mut observe,
        )?;
    }
    let now = read(world, platform, 0x28)?;
    let old = read(world, platform, 0x48)?;
    if now == old {
        return Ok(());
    }
    let previous_angle = angle(old.wrapping_neg());
    let rider_x = read(world, rider, 0x34)?;
    let platform_x = read(world, platform, 0x34)?;
    let platform_z = read(world, platform, 0x3C)?;
    let dx = rider_x.wrapping_sub(platform_x) as i32;
    let dz = read(world, rider, 0x3C)?.wrapping_sub(platform_z) as i32;
    let sine = world.tables.sin_6588c(previous_angle)?;
    let cosine = world.tables.cos_657ec(previous_angle)?;
    let local_x = dz.wrapping_mul(sine).wrapping_add(dx.wrapping_mul(cosine)) >> 12;
    let cosine = world.tables.cos_657ec(previous_angle)?;
    let sine = world.tables.sin_6588c(previous_angle)?;
    let local_z = dz.wrapping_mul(cosine).wrapping_sub(dx.wrapping_mul(sine)) >> 12;
    let current_angle = angle(read(world, platform, 0x28)?);
    let sine = world.tables.sin_6588c(current_angle)?;
    let cosine = world.tables.cos_657ec(current_angle)?;
    let x = local_z
        .wrapping_mul(sine)
        .wrapping_add(local_x.wrapping_mul(cosine))
        >> 12;
    let cosine = world.tables.cos_657ec(current_angle)?;
    let sine = world.tables.sin_6588c(current_angle)?;
    let z = local_z
        .wrapping_mul(cosine)
        .wrapping_sub(local_x.wrapping_mul(sine))
        >> 12;
    let x = read(world, platform, 0x34)?.wrapping_add(x as u32);
    write(world, rider, 0x3B390, 0x34, x, &mut observe)?;
    let rider_x = read(world, rider, 0x34)?;
    let z = read(world, platform, 0x3C)?.wrapping_add(z as u32);
    let average_x = (read(world, rider, 0x54)?.wrapping_add(rider_x) as i32) >> 1;
    write(world, rider, 0x3B3B4, 0x3C, z, &mut observe)?;
    let heading = read(world, platform, 0x28)?;
    let previous_heading = read(world, platform, 0x48)?;
    let previous_y = read(world, rider, 0x58)?;
    let current_y = read(world, rider, 0x38)?;
    write(world, rider, 0x3B3CC, 0x54, average_x as u32, &mut observe)?;
    let previous_z = read(world, rider, 0x5C)?;
    let average_y = (previous_y.wrapping_add(current_y) as i32) >> 1;
    write(world, rider, 0x3B3E0, 0x58, average_y as u32, &mut observe)?;
    let heading = read(world, rider, 0x28)?.wrapping_add(heading.wrapping_sub(previous_heading))
        & 0x00FF_FFFF;
    let current_z = read(world, rider, 0x3C)?;
    let average_z = (previous_z.wrapping_add(current_z) as i32) >> 1;
    write(world, rider, 0x3B3FC, 0x28, heading, &mut observe)?;
    write(world, rider, 0x3B400, 0x5C, average_z as u32, &mut observe)
}
