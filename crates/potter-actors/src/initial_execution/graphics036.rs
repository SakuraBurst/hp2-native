//! Source-backed graphics and secondary-template handlers reached after op `0x1D4`.

use super::{NativeContext, effect_template, write_template};
use crate::effect_nodes::Store;
use crate::world::World;
use crate::{ActorError, Site, vm};

/// Completed diagnostics for the bounded graphics handlers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum GraphicsReport {
    /// Op1A5/5545C: explicit node, owner-relative position and signed velocity.
    Op1A5 {
        /// Descriptor node popped after Z/Y/X velocity.
        node: u32,
        /// Resolved source coordinates.
        position: [i32; 3],
        /// Signed low-halfword velocity, x/y/z.
        velocity: [i16; 3],
        /// Allocated graphics record.
        record: Option<u16>,
    },
    /// Op `0x1AA`: normalized shared template with explicit position and signed velocity.
    Op1AA {
        /// Three unmodified signed position words.
        position: [i32; 3],
        /// Signed low-halfword velocity, x/y/z.
        velocity: [i16; 3],
        /// Record allocated by the shared pool.
        record: Option<u16>,
    },
    /// Op `0x1A9`: normalized shared template, owner-relative position, explicit velocity.
    Op1A9 {
        /// Owner position plus signed descriptor offsets and optional unsigned remainders.
        position: [i32; 3],
        /// Signed low-halfword velocity, x/y/z.
        velocity: [i16; 3],
        /// Record allocated by the shared pool.
        record: Option<u16>,
    },
    /// Op `0x1A6`: explicit position and signed velocity passed directly to `53B4C`.
    Op1A6 {
        /// Descriptor node address consumed from the deepest operand.
        node: u32,
        /// Signed position words, x/y/z.
        position: [i32; 3],
        /// Signed low-halfword velocity, x/y/z.
        velocity: [i16; 3],
        /// Record allocated by the shared pool.
        record: Option<u16>,
    },
    /// Op `0x19A`: hold byte `+0x34` and cleared random range `+0x35`.
    Op19A {
        /// Logical-shifted and truncated operand.
        value: u8,
    },
    /// Op `0x197`: base `+0x2E` and zero range `+0x30`.
    Op197 {
        /// Low halfword written at `0x549A4`.
        value: u16,
    },
    /// Op `0x198`: base/range update with an unsigned halfword difference.
    Op198 {
        /// New input halfword.
        value: u16,
        /// Previous base before any store.
        previous: u16,
        /// Written range.
        range: u16,
        /// Whether the below-base path also replaced the base.
        base_written: bool,
    },
    /// Op `0x193`: three channel bytes and the aggregate flag.
    Op193 {
        /// Channel bytes in original operand order.
        channels: [u8; 3],
        /// Complete flags after the aggregate update.
        flags: u32,
    },
    /// Op `0x1A1`: life base/range update.
    Op1A1 {
        /// New life byte.
        value: u8,
        /// Previous life byte.
        previous: u8,
        /// Written life range.
        range: u8,
        /// Whether the below-base path also replaced the base.
        base_written: bool,
    },
    /// Op `0x1A2`: raw operand ORed into template flags.
    Op1A2 {
        /// Complete raw operand.
        operand: u32,
        /// Complete flags after the OR.
        flags: u32,
    },
    /// Op `0x1BD`: three base halfwords, zero ranges and cleared sign flag.
    Op1BD {
        /// Base values in original operand order.
        values: [u16; 3],
        /// Complete flags after clearing bit `0x80000000`.
        flags: u32,
    },
    /// Op `0x1BE`: signed base/range updates and aggregate sign flag.
    Op1BE {
        /// Signed input values in original operand order.
        values: [i16; 3],
        /// Written unsigned ranges.
        ranges: [u16; 3],
        /// Which channels also replaced their base.
        base_written: [bool; 3],
        /// Complete flags after the aggregate update.
        flags: u32,
    },
}

fn object_address(world: &World, actor: usize) -> Result<u32, ActorError> {
    let object = world.actor(actor)?.object;
    world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("graphics object {object} has no guest compatibility address"),
            site: None,
        })
}

fn stack_offset(world: &World, actor: usize, sp: u32) -> Result<u32, ActorError> {
    let actor = world.actor(actor)?;
    Ok(actor.frame.wrapping_add(sp.wrapping_mul(4)))
}

fn observe(
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
) {
    observer.store(
        actor,
        site,
        Store {
            pc,
            address,
            width,
            value,
        },
    );
}

fn store_sp(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    new_sp: u32,
) -> Result<(), ActorError> {
    let address = object_address(world, actor)?;
    let guest_sp = world
        .guest
        .heap_base
        .wrapping_add(stack_offset(world, actor, new_sp)?);
    world.actor_mut(actor)?.set_stack_pointer(new_sp)?;
    observe(
        actor,
        site,
        observer,
        pc,
        address.wrapping_add(4),
        4,
        guest_sp,
    );
    Ok(())
}

fn pop_sp(world: &World, actor: usize) -> Result<u32, ActorError> {
    world
        .actor(actor)?
        .sp
        .checked_sub(1)
        .ok_or_else(|| ActorError::Range("value stack underflow".into()))
}

fn pop_word(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
) -> Result<u32, ActorError> {
    let new_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, pc, new_sp)?;
    world.heap.u32(stack_offset(world, actor, new_sp)?)
}

fn pop_half(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
) -> Result<u16, ActorError> {
    let new_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, pc, new_sp)?;
    world.heap.u16(stack_offset(world, actor, new_sp)?)
}

fn pop_byte(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
) -> Result<u8, ActorError> {
    let new_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, pc, new_sp)?;
    world.heap.u8(stack_offset(world, actor, new_sp)?)
}

fn execute_197(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let value = pop_half(world, actor, site, observer, 0x0005_50AC)?;
    let (template, journal) = effect_template(world, site, "op0x197")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    write_template(
        template,
        journal,
        &mut context,
        0x0005_49A4,
        0x2E,
        2,
        u32::from(value),
    )?;
    write_template(template, journal, &mut context, 0x0005_49A8, 0x30, 2, 0)?;
    Ok(GraphicsReport::Op197 { value })
}

fn execute_19a(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let value = (pop_word(world, actor, site, observer, 0x55140)? >> 12) as u8;
    let (template, journal) = effect_template(world, site, "op0x19a")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    // 55148 is before the shift and base store: range is cleared first.
    write_template(template, journal, &mut context, 0x55148, 0x35, 1, 0)?;
    write_template(
        template,
        journal,
        &mut context,
        0x55150,
        0x34,
        1,
        u32::from(value),
    )?;
    Ok(GraphicsReport::Op19A { value })
}

fn execute_1a6(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let vz = pop_half(world, actor, site, observer, 0x554E4)? as i16;
    let vy = pop_half(world, actor, site, observer, 0x554F0)? as i16;
    let vx = pop_half(world, actor, site, observer, 0x554FC)? as i16;
    let z = pop_word(world, actor, site, observer, 0x55508)? as i32;
    let y = pop_word(world, actor, site, observer, 0x55524)? as i32;
    let x = pop_word(world, actor, site, observer, 0x55540)? as i32;
    let node = pop_word(world, actor, site, observer, 0x5555C)?;
    let position = [x, y, z];
    let velocity = [vx, vy, vz];
    crate::natives::take_rng_input(world)?;
    let owner = world.actor(actor)?.object;
    let World {
        effects,
        rand,
        rng_log,
        rng_actor,
        ..
    } = world;
    let effects = effects.as_mut().ok_or_else(|| ActorError::Unsupported {
        what: "op0x1a6 without graphics record owner".into(),
        site: Some(site),
    })?;
    let mut rand = crate::math::Logged {
        rand,
        log: rng_log.as_mut(),
        actor: *rng_actor,
    };
    let record = effects.create_from_node(&mut rand, Some(owner), node, position, velocity)?;
    Ok(GraphicsReport::Op1A6 {
        node,
        position,
        velocity,
        record,
    })
}

fn execute_1a9(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let from_node = site.word & 0xFFFF == 0x1A5;
    let pcs = if from_node {
        [0x55470, 0x5547C, 0x55488]
    } else {
        [0x55698, 0x556A4, 0x556B0]
    };
    let vz = pop_half(world, actor, site, observer, pcs[0])? as i16;
    let vy = pop_half(world, actor, site, observer, pcs[1])? as i16;
    let vx = pop_half(world, actor, site, observer, pcs[2])? as i16;
    let node = if from_node {
        Some(pop_word(world, actor, site, observer, 0x55494)?)
    } else {
        None
    };
    let descriptor = if let Some(node) = node {
        let index = crate::effect_nodes::node_index(node, 0x1A5)?;
        world
            .effects
            .as_ref()
            .ok_or_else(|| ActorError::Range("op1A5 graphics owner missing".into()))?
            .descriptor(index)?
    } else {
        let (template, journal) = effect_template(world, site, "op0x1a9")?;
        let mut context = NativeContext {
            actor,
            site,
            observer,
        };
        for store in crate::effect_relative::default_flag_stores(template.flags()) {
            write_template(
                template,
                journal,
                &mut context,
                store.pc,
                0x40,
                4,
                store.value,
            )?;
        }
        *template
    };
    // 54200..5420C reads all four words before offset randomization. The fourth is
    // copied to temporary stack storage, then overwritten by 53BFC in the record.
    let object = world.actor(actor)?;
    let owner = object.object;
    let mut position = [
        object.obj.i32(0x34)?,
        object.obj.i32(0x38)?,
        object.obj.i32(0x3C)?,
    ];
    object.obj.value(0x40)?;
    crate::natives::take_rng_input(world)?;
    for (axis, (coordinate, ra)) in position
        .iter_mut()
        .zip([0x5424C, 0x5429C, 0x542EC])
        .enumerate()
    {
        let base = i32::from(descriptor.u16(0x08 + axis * 2) as i16);
        let range = u32::from(descriptor.u16(0x0E + axis * 2));
        let extra = if descriptor.flags() & 0x8000_0000 != 0 && range != 0 {
            world.rand_at(ra) % range // DIVU, not signed remainder.
        } else {
            0
        };
        *coordinate = coordinate.wrapping_add(base).wrapping_add(extra as i32);
    }
    let velocity = [vx, vy, vz];
    let World {
        effects,
        rand,
        rng_log,
        rng_actor,
        ..
    } = world;
    let effects = effects.as_mut().ok_or_else(|| ActorError::Unsupported {
        what: "op0x1a9 without graphics record owner".into(),
        site: Some(site),
    })?;
    let mut rand = crate::math::Logged {
        rand,
        log: rng_log.as_mut(),
        actor: *rng_actor,
    };
    let record = effects.create(&mut rand, Some(owner), &descriptor, position, velocity)?;
    Ok(if let Some(node) = node {
        GraphicsReport::Op1A5 {
            node,
            position,
            velocity,
            record,
        }
    } else {
        GraphicsReport::Op1A9 {
            position,
            velocity,
            record,
        }
    })
}

fn execute_1aa(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let vz = pop_half(world, actor, site, observer, 0x55734)? as i16;
    let vy = pop_half(world, actor, site, observer, 0x55740)? as i16;
    let vx = pop_half(world, actor, site, observer, 0x5574C)? as i16;
    let z = pop_word(world, actor, site, observer, 0x55758)? as i32;
    let y = pop_word(world, actor, site, observer, 0x55774)? as i32;
    let x = pop_word(world, actor, site, observer, 0x55794)? as i32;
    let (template, journal) = effect_template(world, site, "op0x1aa")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    for store in crate::effect_relative::default_flag_stores(template.flags()) {
        write_template(
            template,
            journal,
            &mut context,
            store.pc,
            0x40,
            4,
            store.value,
        )?;
    }
    let descriptor = *template;
    let position = [x, y, z];
    let velocity = [vx, vy, vz];
    let owner = world.actor(actor)?.object;
    crate::natives::take_rng_input(world)?;
    let World {
        effects,
        rand,
        rng_log,
        rng_actor,
        ..
    } = world;
    let effects = effects.as_mut().ok_or_else(|| ActorError::Unsupported {
        what: "op0x1aa without graphics record owner".into(),
        site: Some(site),
    })?;
    let mut rand = crate::math::Logged {
        rand,
        log: rng_log.as_mut(),
        actor: *rng_actor,
    };
    let record = effects.create(&mut rand, Some(owner), &descriptor, position, velocity)?;
    Ok(GraphicsReport::Op1AA {
        position,
        velocity,
        record,
    })
}

fn execute_198(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let value = pop_half(world, actor, site, observer, 0x0005_50E0)?;
    let (template, journal) = effect_template(world, site, "op0x198")?;
    let previous = template.u16(0x2E);
    let range = previous.abs_diff(value);
    let base_written = value < previous;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    write_template(
        template,
        journal,
        &mut context,
        if base_written {
            0x0005_49CC
        } else {
            0x0005_49DC
        },
        0x30,
        2,
        u32::from(range),
    )?;
    if base_written {
        write_template(
            template,
            journal,
            &mut context,
            0x0005_49D0,
            0x2E,
            2,
            u32::from(value),
        )?;
    }
    Ok(GraphicsReport::Op198 {
        value,
        previous,
        range,
        base_written,
    })
}

fn execute_193(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let first = pop_word(world, actor, site, observer, 0x0005_4F34)?;
    let second = pop_word(world, actor, site, observer, 0x0005_4F40)?;
    let third = pop_byte(world, actor, site, observer, 0x0005_4F4C)?;
    let channels = [third, second as u8, first as u8];
    let (template, journal) = effect_template(world, site, "op0x193")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    for (pc, offset, value) in [
        (0x0005_47F8, 0x20, third),
        (0x0005_47FC, 0x21, second as u8),
        (0x0005_4800, 0x22, first as u8),
    ] {
        write_template(
            template,
            journal,
            &mut context,
            pc,
            offset,
            1,
            u32::from(value),
        )?;
    }
    let flags_before = template.u32(0x40);
    let any = template.u32(0x20) & 0x00FF_FFFF != 0;
    let flags = if any {
        flags_before | 0x0800_0000
    } else {
        flags_before & !0x0800_0000
    };
    write_template(
        template,
        journal,
        &mut context,
        if any { 0x0005_4824 } else { 0x0005_483C },
        0x40,
        4,
        flags,
    )?;
    Ok(GraphicsReport::Op193 { channels, flags })
}

fn execute_1a1(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let value = ((pop_word(world, actor, site, observer, 0x0005_52E8)? >> 12) & 0xFF) as u8;
    let (template, journal) = effect_template(world, site, "op0x1a1")?;
    let previous = template.u8(0x2C);
    let range = previous.abs_diff(value);
    let base_written = value < previous;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    write_template(
        template,
        journal,
        &mut context,
        if base_written {
            0x0005_4AAC
        } else {
            0x0005_4ABC
        },
        0x2D,
        1,
        u32::from(range),
    )?;
    if base_written {
        write_template(
            template,
            journal,
            &mut context,
            0x0005_4AB0,
            0x2C,
            1,
            u32::from(value),
        )?;
    }
    Ok(GraphicsReport::Op1A1 {
        value,
        previous,
        range,
        base_written,
    })
}

fn execute_1a2(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let operand = pop_word(world, actor, site, observer, 0x0005_5348)?;
    let (template, journal) = effect_template(world, site, "op0x1a2")?;
    let flags = template.u32(0x40) | operand;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    write_template(template, journal, &mut context, 0x0005_4AD4, 0x40, 4, flags)?;
    Ok(GraphicsReport::Op1A2 { operand, flags })
}

fn execute_1bd(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let first = pop_half(world, actor, site, observer, 0x0005_4CF4)?;
    {
        let (template, journal) = effect_template(world, site, "op0x1bd")?;
        let mut context = NativeContext {
            actor,
            site,
            observer,
        };
        write_template(
            template,
            journal,
            &mut context,
            0x0005_4D00,
            0x0C,
            2,
            u32::from(first),
        )?;
    }
    let second = pop_half(world, actor, site, observer, 0x0005_4D10)?;
    {
        let (template, journal) = effect_template(world, site, "op0x1bd")?;
        let mut context = NativeContext {
            actor,
            site,
            observer,
        };
        write_template(
            template,
            journal,
            &mut context,
            0x0005_4D1C,
            0x0A,
            2,
            u32::from(second),
        )?;
    }
    let third = pop_half(world, actor, site, observer, 0x0005_4D2C)?;
    let (template, journal) = effect_template(world, site, "op0x1bd")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    for (pc, offset, width, value) in [
        (0x0005_4D3C, 0x0E, 2, 0),
        (0x0005_4D40, 0x10, 2, 0),
        (0x0005_4D44, 0x12, 2, 0),
        (0x0005_4D4C, 0x08, 2, u32::from(third)),
    ] {
        write_template(template, journal, &mut context, pc, offset, width, value)?;
    }
    let flags = template.u32(0x40) & 0x7FFF_FFFF;
    write_template(template, journal, &mut context, 0x0005_4D50, 0x40, 4, flags)?;
    Ok(GraphicsReport::Op1BD {
        values: [third, second, first],
        flags,
    })
}

fn execute_1be(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    let first = pop_half(world, actor, site, observer, 0x0005_4D68)? as i16;
    let second = pop_half(world, actor, site, observer, 0x0005_4D74)? as i16;
    let third_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, 0x0005_4D80, third_sp)?;
    //54D84 reads the template before54D88/54D8C read the deepest operand.
    let first_base = effect_template(world, site, "op0x1be")?.0.u16(0x08) as i16;
    let third = world.heap.u16(stack_offset(world, actor, third_sp)?)? as i16;
    let (template, journal) = effect_template(world, site, "op0x1be")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    let previous = [
        first_base,
        template.u16(0x0A) as i16,
        template.u16(0x0C) as i16,
    ];
    let values = [third, second, first];
    let mut ranges = [0u16; 3];
    let mut base_written = [false; 3];
    for ((((range, written), value), base), (range_pc, base_pc, range_offset, base_offset)) in
        ranges
            .iter_mut()
            .zip(base_written.iter_mut())
            .zip(values)
            .zip(previous)
            .zip([
                (0x0005_4DA0, 0x0005_4DA4, 0x0E, 0x08),
                (0x0005_4DD4, 0x0005_4DD8, 0x10, 0x0A),
                (0x0005_4E08, 0x0005_4E0C, 0x12, 0x0C),
            ])
    {
        *range = base.abs_diff(value);
        *written = value < base;
        write_template(
            template,
            journal,
            &mut context,
            if *written { range_pc } else { range_pc + 0x14 },
            range_offset,
            2,
            u32::from(*range),
        )?;
        if *written {
            write_template(
                template,
                journal,
                &mut context,
                base_pc,
                base_offset,
                2,
                u32::from(value as u16),
            )?;
        }
    }
    let flags_before = template.u32(0x40);
    let any = ranges.iter().any(|range| *range != 0);
    let flags = if any {
        flags_before | 0x8000_0000
    } else {
        flags_before & 0x7FFF_FFFF
    };
    write_template(
        template,
        journal,
        &mut context,
        if any { 0x0005_4E4C } else { 0x0005_4E64 },
        0x40,
        4,
        flags,
    )?;
    Ok(GraphicsReport::Op1BE {
        values,
        ranges,
        base_written,
        flags,
    })
}

pub(super) fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<GraphicsReport, ActorError> {
    match site.word & 0xFFFF {
        0x197 => execute_197(world, actor, site, observer),
        0x19A => execute_19a(world, actor, site, observer),
        0x1A6 => execute_1a6(world, actor, site, observer),
        0x1A5 | 0x1A9 => execute_1a9(world, actor, site, observer),
        0x1AA => execute_1aa(world, actor, site, observer),
        0x198 => execute_198(world, actor, site, observer),
        0x193 => execute_193(world, actor, site, observer),
        0x1A1 => execute_1a1(world, actor, site, observer),
        0x1A2 => execute_1a2(world, actor, site, observer),
        0x1BD => execute_1bd(world, actor, site, observer),
        0x1BE => execute_1be(world, actor, site, observer),
        op => Err(ActorError::Range(format!(
            "graphics handler {op:#x} is outside the proven prefix"
        ))),
    }
}
