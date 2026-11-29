//! Track-piece replacement/restoration (`0x10E`/`0x10F`, `444A4..447A8`).

use std::rc::Rc;

use crate::{
    ActorError, Site,
    effect_nodes::Store,
    value::{Ptr, Value},
    vm::Observer,
    world::World,
};

fn pointer(world: &World, offset: u32) -> Result<Option<u32>, ActorError> {
    match world.dpsx_ptr(offset)? {
        Some(Ptr::Dpsx(value)) => Ok(Some(value)),
        None => Ok(None),
        other => Err(ActorError::Kind(format!(
            "track-piece DPSX pointer at {offset:#x}: {other:?}"
        ))),
    }
}

fn required(world: &World, offset: u32) -> Result<u32, ActorError> {
    pointer(world, offset)?
        .ok_or_else(|| ActorError::Range(format!("null track-piece table at {offset:#x}")))
}

fn store(
    world: &mut World,
    actor: usize,
    site: Site,
    pc: u32,
    offset: u32,
    value: Value,
    observer: &mut dyn Observer,
) -> Result<(), ActorError> {
    let bits = world.guest_word(value)?;
    let address = world.guest_address(Ptr::Dpsx(offset))?;
    world.store(Ptr::Dpsx(offset), value)?;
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

/// Executes the original cell/Y-selected color swaps followed by the mesh-table store.
/// Decoded renderer, visibility and collision views follow these same completed writes.
pub fn replace(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn Observer,
) -> Result<(), ActorError> {
    replace_with(
        world,
        actor,
        site,
        observer,
        0x10,
        [0x445C0, 0x445D8, 0x445F8],
    )
}

/// Executes `44628`: select the original mesh from `rec+0xC`, with symmetric color exchanges.
/// A null destination is a typed error at the source's final store, rather than a skipped record.
pub fn restore(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn Observer,
) -> Result<(), ActorError> {
    replace_with(
        world,
        actor,
        site,
        observer,
        0xC,
        [0x44744, 0x4475C, 0x4477C],
    )
}

fn replace_with(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn Observer,
    field: u32,
    [color_pc, extra_pc, mesh_pc]: [u32; 3],
) -> Result<(), ActorError> {
    let x = world.actor(actor)?.obj.i32(0x34)? >> 12;
    let z = world.actor(actor)?.obj.i32(0x3C)? >> 12;
    let header = world
        .world_header
        .ok_or_else(|| ActorError::Range("track-piece world header missing".into()))?;
    let table = pointer(world, header.wrapping_add(0x50))?;
    let count = u32::from(world.dpsx_i16(header.wrapping_add(0x1A))? as u16);
    // 444C0/44644 load the count after the pointer; the zero-count branch never
    // dereferences that pointer. M002 has no extra track pieces and a null table.
    if count == 0 {
        return Ok(());
    }
    let table = table.ok_or_else(|| {
        ActorError::Range(format!(
            "null track-piece table at {:#x}",
            header.wrapping_add(0x50)
        ))
    })?;
    for index in 0..count {
        let record = table.wrapping_add(index.wrapping_mul(24));
        if world.dpsx_u32(record)? as i32 != x
            || world.dpsx_u32(record.wrapping_add(8))? as i32 != z
        {
            continue;
        }
        let Some(destination) = pointer(world, record.wrapping_add(0x14))? else {
            if field == 0xC {
                return Err(ActorError::Range(format!(
                    "null restore track-piece destination at record {record:#x} (store 4477C)"
                )));
            }
            continue;
        };
        let replacement = world.dpsx_u32(record.wrapping_add(field))?;
        if world.dpsx_u32(destination)? == replacement {
            continue;
        }
        if world.engine.word(0x7DFC4)? & 0x1000_0000 != 0 {
            let width = world.dpsx_u32(header.wrapping_add(0x10))?;
            let cells = required(world, header.wrapping_add(0x40))?;
            let cell = width.wrapping_mul(z as u32).wrapping_add(x as u32);
            let mut node = pointer(world, cells.wrapping_add(cell.wrapping_mul(4)))?;
            let mut visited = std::collections::BTreeSet::new();
            while let Some(at) = node {
                if !visited.insert(at) {
                    return Err(ActorError::Range(format!(
                        "cyclic track-piece cell chain at {at:#x}"
                    )));
                }
                let element = world.dpsx_u32(at)?;
                let elements = required(world, header.wrapping_add(0x3C))?;
                let y = world.dpsx_u32(
                    elements
                        .wrapping_add(element.wrapping_mul(24))
                        .wrapping_add(0xC),
                )? as i32
                    >> 12;
                if y == world.dpsx_u32(record.wrapping_add(4))? as i32
                    && let Some(colors) = pointer(world, header.wrapping_add(0x54))?
                {
                    let entry = colors.wrapping_add(element.wrapping_mul(4));
                    let extra = colors
                        .wrapping_add(world.dpsx_u32(header)?.wrapping_add(index).wrapping_mul(4));
                    let new = world.load(Ptr::Dpsx(extra))?;
                    let old = world.load(Ptr::Dpsx(entry))?;
                    store(world, actor, site, color_pc, entry, new, observer)?;
                    // This is the same pointer exchange in the decoded color view, not a reparse
                    // of the immutable file (which still contains the pre-swap mesh/color counts).
                    let decoded = Rc::make_mut(&mut world.static_world);
                    let new_colors = decoded
                        .extra_colors
                        .get(index as usize)
                        .ok_or_else(|| ActorError::Range("track-piece extra color index".into()))?
                        .clone();
                    let element_colors = &mut decoded
                        .elements
                        .get_mut(element as usize)
                        .ok_or_else(|| ActorError::Range("track-piece color element index".into()))?
                        .colors;
                    let old_colors = std::mem::replace(element_colors, new_colors);
                    store(world, actor, site, extra_pc, extra, old, observer)?;
                    *Rc::make_mut(&mut world.static_world)
                        .extra_colors
                        .get_mut(index as usize)
                        .ok_or_else(|| {
                            ActorError::Range("track-piece extra color index".into())
                        })? = old_colors;
                }
                node = pointer(world, at.wrapping_add(4))?;
            }
        }
        store(
            world,
            actor,
            site,
            mesh_pc,
            destination,
            Value::Int(replacement as i32),
            observer,
        )?;
        let meshes = required(world, header.wrapping_add(0x4C))?;
        let byte_index = destination
            .checked_sub(meshes)
            .filter(|v| v & 3 == 0)
            .ok_or_else(|| {
                ActorError::Range("track-piece mesh destination outside table".into())
            })?;
        let element = (byte_index / 4) as usize;
        Rc::make_mut(&mut world.static_world)
            .elements
            .get_mut(element)
            .ok_or_else(|| ActorError::Range("track-piece mesh element index".into()))?
            .mesh = replacement;
        Rc::make_mut(&mut world.visibility)
            .elements
            .get_mut(element)
            .ok_or_else(|| ActorError::Range("track-piece visibility element index".into()))?
            .mesh = replacement;
        world.geometry = None;
    }
    Ok(())
}
