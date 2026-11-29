//! The post phase of a tick (`fn_0003B44C`) for the ported actors.

use crate::ActorError;
use crate::natives;
use crate::world::{ObjectEntry, World};

/// One pass of `fn_0003B44C` over the ported actors, in object-list order (`0x0003B484..0x0003B784`):
/// actors already unlinked by removal and hidden actors (`[obj+0xA0]` with `0x18000` or `0x880` fully
/// set) are skipped; otherwise the matrix `[obj+0x64]` is rebuilt from the angles (`fn_00013ED4`) and
/// scaled by `[obj+0xD0..0xD4]` ([`natives::scale_matrix`], `0x0003B4D8..0x0003B5C4`); for an actor with
/// a model (`[obj+0xCC]`) that moved since the last tick, `[obj+0x78..0x80]` = position, and inside the
/// world grid the actor's light choice `fn_0003C29C` runs ([`crate::lights::choose`], task 015: it writes
/// the light indices `[obj+0x156]`, `[obj+0x157]`, which only that function and the actor draw read);
/// finally the previous angles `[obj+0x44..0x50]` and position `[obj+0x54..0x60]` are copied from the
/// current ones.
pub fn post_phase(world: &mut World) -> Result<(), ActorError> {
    post_phase_with_tail(world, None)
}

/// Native post phase with the live 1EC18 residual bytes available to light selection.
pub fn post_phase_with_tail(
    world: &mut World,
    tail: Option<&crate::effect_draw::NativeMarkTail>,
) -> Result<(), ActorError> {
    let order: Vec<usize> = world
        .object_order
        .iter()
        .filter_map(|&object| world.actor_of(object))
        .collect();
    let header = world_header(world)?;
    for a in order {
        if !matches!(
            world.objects.get(world.actor(a)?.object),
            Some(ObjectEntry::Ported(_))
        ) {
            continue;
        }
        let a0 = world.actor(a)?.obj.u32(0xA0)?;
        if a0 & 0x1_8000 == 0x1_8000 || a0 & 0x880 == 0x880 {
            continue;
        }
        natives::update_matrix(world, a)?;
        // 0x0003B4D8..0x0003B5C4: the matrix scaled by [obj+0xD0..0xD4] unless they OR to 0x1000
        // (task 020: the hen 0x001A100C has 0xC00)
        natives::scale_matrix(world, a)?;
        let ac = world.actor(a)?;
        if !ac.obj.value(0xCC)?.is_zero() {
            let pos = [ac.obj.i32(0x34)?, ac.obj.i32(0x38)?, ac.obj.i32(0x3C)?];
            let prev = [ac.obj.i32(0x54)?, ac.obj.i32(0x58)?, ac.obj.i32(0x5C)?];
            if pos != prev {
                let ac = world.actor_mut(a)?;
                for k in 0..3u32 {
                    let v = ac.obj.value(0x34 + 4 * k)?;
                    ac.obj.set_value(0x78 + 4 * k, v)?;
                }
                let lights = world.engine.word(0x0007_DFDC)?;
                let (cx, cz) = (pos[0] >> 12, pos[2] >> 12);
                let (w, h) = (
                    world.dpsx_u32(header + 0x10)?,
                    world.dpsx_u32(header + 0x14)?,
                );
                let inside = cx >= 0 && (cx as u32) <= w && cz >= 0 && (cz as u32) <= h;
                if lights == 0 || !inside {
                    crate::lights::retain_or_search(world, a)?;
                } else {
                    crate::lights::choose_with_tail(world, a, tail)?;
                }
            }
        }
        let ac = world.actor_mut(a)?;
        for k in 0..4u32 {
            let v = ac.obj.value(0x24 + 4 * k)?;
            ac.obj.set_value(0x44 + 4 * k, v)?;
            let p = ac.obj.value(0x34 + 4 * k)?;
            ac.obj.set_value(0x54 + 4 * k, p)?;
        }
    }
    Ok(())
}

/// The world header the grid bounds come from (`[0x0007E51C]`, the `DPSX` world header).
fn world_header(world: &World) -> Result<u32, ActorError> {
    world
        .world_header
        .ok_or_else(|| ActorError::Range("no DPSX world header".into()))
}
