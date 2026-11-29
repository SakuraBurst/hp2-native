//! Source447BC/4491C: typed light selection and persistent world color-set updates.
use super::*;

fn bad(what: &str) -> ActorError {
    ActorError::Range(format!("native light: {what}"))
}
fn sp_store(
    world: &World,
    actor: usize,
    site: Site,
    pc: u32,
    observe: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    observe.store(
        actor,
        site,
        Store {
            pc,
            address: world.guest_address(Ptr::Field { actor, offset: 4 })?,
            width: 4,
            value: world.guest_address(world.local_ptr(actor, world.actor(actor)?.sp as i32)?)?,
        },
    );
    Ok(())
}
fn pop(
    world: &mut World,
    actor: usize,
    site: Site,
    pc: u32,
    observe: &mut dyn vm::Observer,
) -> Result<Value, ActorError> {
    let sp = world.actor(actor)?.sp.wrapping_sub(1);
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    sp_store(world, actor, site, pc, observe)?;
    world.local(actor, sp as i32)
}
fn write(
    world: &mut World,
    actor: usize,
    site: Site,
    store: (u32, u32, u8, u32),
    observe: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let (pc, at, width, value) = store;
    if width == 1 {
        let aligned = at & !3;
        let old = world.dpsx_u32(aligned)?;
        let shift = (at & 3) * 8;
        world.store(
            Ptr::Dpsx(aligned),
            Value::Int(((old & !(255 << shift)) | ((value & 255) << shift)) as i32),
        )?;
    } else {
        world.store(Ptr::Dpsx(at), Value::Int(value as i32))?;
    }
    observe.store(
        actor,
        site,
        Store {
            pc,
            address: world.guest_address(Ptr::Dpsx(at))?,
            width,
            value,
        },
    );
    Ok(())
}

pub(super) fn nearest(
    world: &mut World,
    actor: usize,
    site: Site,
    observe: &mut dyn vm::Observer,
) -> Result<Value, ActorError> {
    let z = pop(world, actor, site, 0x447E4, observe)?.int("light z")?;
    let y = pop(world, actor, site, 0x44800, observe)?.int("light y")?;
    let x = pop(world, actor, site, 0x44820, observe)?.int("light x")?;
    let grid = world
        .engine
        .word(0x7DFDC)?
        .wrapping_sub(world.guest.dpsx_base);
    let table = world
        .engine
        .word(0x802B8)?
        .wrapping_sub(world.guest.dpsx_base);
    let cell = (z >> 12)
        .wrapping_mul(world.lights.width as i32)
        .wrapping_add(x >> 12) as u32;
    let at = grid.wrapping_add(cell.wrapping_mul(2));
    let first = table.wrapping_add(u32::from(world.dpsx_u8(at)?) * 32);
    let second = table.wrapping_add(u32::from(world.dpsx_u8(at.wrapping_add(1))?) * 32);
    let position = |at: u32| -> Result<[i32; 3], ActorError> {
        Ok([
            world.dpsx_u32(at)? as i32,
            world.dpsx_u32(at.wrapping_add(4))? as i32,
            world.dpsx_u32(at.wrapping_add(8))? as i32,
        ])
    };
    let result = if world.dpsx_u8(first.wrapping_add(0x13))? == 2
        && crate::natives::distance_squared_4ae7c(position(first)?, [x, y, z])
            < crate::natives::distance_squared_4ae7c(position(second)?, [x, y, z])
    {
        Value::Ptr(Ptr::Light(first))
    } else if world.dpsx_u8(second.wrapping_add(0x13))? == 2 {
        Value::Ptr(Ptr::Light(second))
    } else {
        Value::ZERO
    };
    let sp = world.actor(actor)?.sp;
    let pointer = world.local_ptr(actor, sp as i32)?;
    world.store(pointer, result)?;
    let pc = if result == Value::Ptr(Ptr::Light(first)) {
        0x448C4
    } else if !result.is_zero() {
        0x448E0
    } else {
        0x448F4
    };
    observe.store(
        actor,
        site,
        Store {
            pc,
            address: world.guest_address(pointer)?,
            width: 4,
            value: world.guest_word(result)?,
        },
    );
    world
        .actor_mut(actor)?
        .set_stack_pointer(sp.wrapping_add(1))?;
    sp_store(world, actor, site, 0x448FC, observe)?;
    Ok(result)
}

pub(super) fn factor(
    world: &mut World,
    actor: usize,
    site: Site,
    observe: &mut dyn vm::Observer,
) -> Result<(u32, i32), ActorError> {
    let value = pop(world, actor, site, 0x44950, observe)?.int("light brightness")?;
    let pointer = pop(world, actor, site, 0x4495C, observe)?;
    let Value::Ptr(Ptr::Light(at)) = pointer else {
        return Err(ActorError::Kind(format!(
            "4491C requires a light handle, got {pointer:?}"
        )));
    };
    let index = world
        .lights
        .records
        .iter()
        .enumerate()
        .find_map(|(i, _)| {
            (world
                .lights
                .table
                .checked_add(u32::try_from(i).ok()?.checked_mul(32)?)?
                == at)
                .then_some(i)
        })
        .ok_or_else(|| bad("foreign light handle"))?;
    let range = world.dpsx_u32(at.wrapping_add(0x18))? as i32;
    let inner = world.dpsx_u32(at.wrapping_add(0x14))? as i32;
    write(
        world,
        actor,
        site,
        (0x44970, at.wrapping_add(0x1C), 4, value as u32),
        observe,
    )?;
    std::rc::Rc::make_mut(&mut world.lights)
        .records
        .get_mut(index)
        .ok_or_else(|| bad("light record"))?
        .factor = value;
    let r = (2 + (range & 1))
        .wrapping_shl(((range >> 1).wrapping_add(8) as u32) & 31)
        .wrapping_add(inner)
        .wrapping_add(0x800);
    let r = (r >> 12).wrapping_add(1);
    let cx = (world.dpsx_u32(at)? as i32) >> 12;
    let cz = (world.dpsx_u32(at.wrapping_add(8))? as i32) >> 12;
    let mut dz = r.wrapping_neg();
    while dz <= r {
        let z = cz.wrapping_add(dz);
        if z as u32 >= world.lights.height {
            break;
        }
        let mut dx = r.wrapping_neg();
        while dx <= r {
            let x = cx.wrapping_add(dx);
            if x as u32 >= world.lights.width {
                break;
            }
            if x >= 0 && z >= 0 {
                let cell = (z as u32)
                    .checked_mul(world.lights.width)
                    .and_then(|n| n.checked_add(x as u32))
                    .ok_or_else(|| bad("cell index overflow"))?;
                let elements = world
                    .static_world
                    .grid
                    .cells
                    .get(cell as usize)
                    .ok_or_else(|| bad("cell outside grid"))?
                    .clone();
                for element in elements {
                    let e = world
                        .static_world
                        .elements
                        .get(element as usize)
                        .ok_or_else(|| bad("element index"))?;
                    let Some(colors) = &e.colors else { continue };
                    let colors =
                        u32::try_from(colors.range.start).map_err(|_| bad("color offset"))?;
                    let mesh = e.mesh;
                    let flags = world.dpsx_u8(colors.wrapping_add(7))? & 0x3F;
                    write(
                        world,
                        actor,
                        site,
                        (0x44A6C, colors.wrapping_add(7), 1, u32::from(flags)),
                        observe,
                    )?;
                    if value == 0 {
                        write(
                            world,
                            actor,
                            site,
                            (0x44A78, colors.wrapping_add(7), 1, u32::from(flags | 0x40)),
                            observe,
                        )?;
                    } else if value != 0x1000 && world.dpsx_u8(colors.wrapping_add(3))? == 3 {
                        write(
                            world,
                            actor,
                            site,
                            (0x44A98, colors.wrapping_add(7), 1, u32::from(flags | 0x80)),
                            observe,
                        )?;
                        let count = world
                            .static_world
                            .meshes
                            .get(mesh as usize)
                            .ok_or_else(|| bad("mesh index"))?
                            .vertices
                            .len();
                        recolor(world, actor, site, colors, count, value, observe)?;
                    }
                }
            }
            dx = dx
                .checked_add(1)
                .ok_or_else(|| bad("nonterminating x range"))?;
        }
        dz = dz
            .checked_add(1)
            .ok_or_else(|| bad("nonterminating z range"))?;
    }
    Ok((at, value))
}
fn recolor(
    world: &mut World,
    actor: usize,
    site: Site,
    colors: u32,
    count: usize,
    factor: i32,
    observe: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let bytes = u32::try_from(count)
        .map_err(|_| bad("vertex count"))?
        .checked_mul(4)
        .ok_or_else(|| bad("vertex bytes"))?;
    let second = colors.checked_add(bytes).ok_or_else(|| bad("second set"))?;
    let third = second.checked_add(bytes).ok_or_else(|| bad("third set"))?;
    for i in 0..count {
        let offset = u32::try_from(i)
            .map_err(|_| bad("vertex index"))?
            .checked_mul(4)
            .ok_or_else(|| bad("vertex offset"))?;
        let base = world.dpsx_u32(
            colors
                .checked_add(offset)
                .ok_or_else(|| bad("base color"))?,
        )?;
        let mut gte = hp2_potter_static_world::gte::Gte {
            fc: [
                (base as u8 as i32) << 4,
                ((base >> 8) as u8 as i32) << 4,
                ((base >> 16) as u8 as i32) << 4,
            ],
            ir0: factor as i16,
            rgbc: world.dpsx_u32(
                second
                    .checked_add(offset)
                    .ok_or_else(|| bad("second color"))?,
            )?,
            ..Default::default()
        };
        gte.dpcs(true, false);
        let value = gte
            .rgb
            .get(2)
            .copied()
            .ok_or_else(|| bad("GTE color FIFO"))?;
        write(
            world,
            actor,
            site,
            (
                0x5B7F0,
                third
                    .checked_add(offset)
                    .ok_or_else(|| bad("third color"))?,
                4,
                value,
            ),
            observe,
        )?;
    }
    Ok(())
}
