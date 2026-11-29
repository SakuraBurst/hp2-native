//! Source-ordered object-phase prologue on the live World.
//!
//! The entry list head is captured before these writes, as at `0x0003AC40`. This helper
//! does not run callbacks, advance the lists or imply that the physics/tail phases completed.

use crate::ActorError;
use crate::effect_nodes::Store;
use crate::world::World;

/// Executes `0x0003AC40..0x0003ACAC`, including material undo `fn_00039DC8`.
/// Reaching words `7DB38` and `803E8` must exist in the shared engine owner. A failed
/// read preserves completed stores in source order; callers must not retry a failed sweep.
pub fn begin(
    world: &mut World,
    mut observer: impl FnMut(Store),
) -> Result<Option<usize>, ActorError> {
    let head = world.first_object();
    write_engine(world, &mut observer, 0x0003_AC4C, 0x0007_F42C, 0x30);
    // The load at3AC5C precedes the counter store at3AC74.
    let debug_mode = world.engine.word(0x0007_DB38)?;
    world.engine.tick_counter = world.engine.tick_counter.wrapping_add(1);
    observer(Store {
        pc: 0x0003_AC74,
        address: 0x0007_FBF8,
        width: 4,
        value: world.engine.tick_counter,
    });
    if debug_mode != 0 {
        write_engine(world, &mut observer, 0x0003_AC84, 0x0007_F42C, 0x58);
    }
    crate::material::undo_observed(world, &mut observer)?;
    let group = world.engine.word(0x0008_03E8)?;
    world.property_98.reset_cached_subject();
    observer(Store {
        pc: 0x0003_AC9C,
        address: 0x0007_DB24,
        width: 4,
        value: 0,
    });
    world.engine.pair_request = 0;
    observer(Store {
        pc: 0x0003_ACA4,
        address: 0x0007_E530,
        width: 4,
        value: 0,
    });
    write_engine(world, &mut observer, 0x0003_ACAC, 0x0008_03E4, group);
    Ok(head)
}

fn write_engine(
    world: &mut World,
    observer: &mut dyn FnMut(Store),
    pc: u32,
    address: u32,
    value: u32,
) {
    world.engine.words.insert(address, value);
    observer(Store {
        pc,
        address,
        width: 4,
        value,
    });
}
