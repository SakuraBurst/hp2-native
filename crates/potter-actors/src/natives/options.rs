//! Source 2FEB4 option table at7AE3C, including the byte/halfword and high-bit tails.
use crate::{ActorError, Site, effect_nodes::Store, vm, world::World};

pub(crate) fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let value = (vm::pop_wrapping_observed(world, actor, site, 0x2FECC, observer)?
        .int("option value")? as u32)
        >> 12;
    let option = ((vm::pop_wrapping_observed(world, actor, site, 0x2FED8, observer)?
        .int("option selector")? as u32)
        >> 12)
        .wrapping_sub(1);
    let mut store = |world: &mut World, pc, address, width, value| -> Result<(), ActorError> {
        world.engine.words.write(pc, address, width, value)?;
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
        Ok(())
    };
    if option < 4 {
        // SLTIU/branch 2FF18: values 0 and 1 take the delay-slot constant 0x40.
        let entry = 0x2FF18 + option * 0x24;
        return store(
            world,
            entry + if value < 2 { 0x18 } else { 0x0C },
            0x7D474 + option * 2,
            2,
            if value < 2 { 0x40 } else { value },
        );
    }
    match option {
        7 => return store(world, 0x2FFA8, 0x7D47F, 1, value & 0xFF),
        25 => return store(world, 0x302A8, 0x7D47C, 1, 0x80),
        26 => {
            return store(
                world,
                if value != 0 { 0x302BC } else { 0x302C8 },
                0x7D47D,
                1,
                u32::from(value != 0),
            );
        }
        27 => return store(world, 0x302D8, 0x7D47E, 1, 0x80),
        _ => {}
    }
    let (mask, set_read, clear_read, set_pc, clear_pc) = match option {
        12 => (0x1000, 0x302F0, 0x30310, 0x30300, 0x30484),
        14 => (1, 0x2FFF8, 0x30018, 0x30008, 0x30484),
        15 => (2, 0x30030, 0x30050, 0x30040, 0x30484),
        16 => (4, 0x300D8, 0x300F8, 0x300E8, 0x30484),
        17 => (8, 0x30110, 0x30130, 0x30120, 0x30484),
        18 => (0x10, 0x30168, 0x30188, 0x30178, 0x30484),
        19 => (0x21, 0x301A0, 0x301C0, 0x301B0, 0x30484),
        20 => (0x40, 0x30208, 0x30228, 0x30218, 0x30484),
        21 => (0x80, 0x30240, 0x30260, 0x30250, 0x30484),
        22 => (0x100, 0x30278, 0x30298, 0x30288, 0x30484),
        23 => (0x200, 0x2FFC0, 0x2FFE0, 0x2FFD0, 0x30484),
        24 => (0x400, 0x30068, 0x30088, 0x30078, 0x30484),
        28 => (0x800, 0x300A0, 0x300C0, 0x300B0, 0x30484),
        29 => (0x2000, 0x30328, 0x30348, 0x30338, 0x30484),
        30 => (0x10000, 0x303D0, 0x30474, 0x30460, 0x30484),
        31 => (0x4000, 0x30360, 0x30380, 0x30370, 0x30484),
        32 => (0x8000, 0x30398, 0x303B8, 0x303A8, 0x30484),
        34 => (0x20000, 0x303F0, 0x30404, 0x30414, 0x30414),
        35 => (0x40000, 0x30430, 0x30474, 0x30460, 0x30484),
        36 => (0x80000, 0x30148, 0x30474, 0x30460, 0x30484),
        37 => (0x100001, 0x301DC, 0x301F0, 0x30460, 0x30484),
        38 => (0x200000, 0x30450, 0x30474, 0x30460, 0x30484),
        // 30490/60D9C: unsupported parameters only print to the SDK TTY. Both
        // operands have already been consumed; this format has no game-state writes.
        _ => return Ok(()),
    };
    let word =
        world
            .engine
            .words
            .read(if value != 0 { set_read } else { clear_read }, 0x7DC6C, 4)?;
    store(
        world,
        if value != 0 { set_pc } else { clear_pc },
        0x7DC6C,
        4,
        if value != 0 {
            word | mask
        } else {
            word & !mask
        },
    )?;
    if option == 34 {
        store(world, 0x30418, 0x7D41C, 4, 0)?;
    }
    Ok(())
}
